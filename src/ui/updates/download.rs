//! Only the executable may use a download accelerator. Its identity and digest
//! always come separately from the GitHub API through the configured transport.
use super::{API, Network, Release, digest, request};
use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{io::Write, os::windows::ffi::OsStrExt, path::Path, time::Instant};
use url::Url;
use windows_sys::Win32::Storage::FileSystem::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub(in crate::ui) enum Source {
    #[default]
    Auto,
    GitHub,
    Accelerator,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub(in crate::ui) enum Accelerator {
    #[default]
    Com,
    Org,
    Custom,
}
#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(default)]
pub(in crate::ui) struct Download {
    pub source: Source,
    pub accelerator: Accelerator,
    pub prefix: String,
}

const COM: &str = "https://gh-proxy.com/";
const ORG: &str = "https://gh-proxy.org/";

impl Download {
    pub fn normalized(mut self) -> Result<Self> {
        let raw = self.prefix.trim();
        if raw.is_empty() && self.accelerator != Accelerator::Custom {
            self.prefix.clear();
            return Ok(self);
        }
        ensure!(raw.len() <= 1024, "加速地址不能超过 1024 字节，未保存设置");
        let mut url = Url::parse(raw).context("请填写完整的 HTTPS 加速地址")?;
        ensure!(
            raw.starts_with("https://")
                && !raw.contains(['\\', '@'])
                && !raw.chars().any(char::is_whitespace)
                && url.scheme() == "https"
                && url.has_host()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none(),
            "仅支持 HTTPS 前缀，不含账号、密码、查询参数或片段"
        );
        if !url.path().ends_with('/') {
            url.path_segments_mut().unwrap().push("");
        }
        self.prefix = url.into();
        Ok(self)
    }

    fn plan(&self, release: &Release) -> Result<Vec<Endpoint>> {
        let mut plan = Vec::new();
        let github = format!(
            "https://github.com/aarbbs/DeskTwill/releases/download/{}/DeskTwill.exe",
            release.tag
        );
        if self.source != Source::Accelerator {
            plan.push(Endpoint::new(
                format!("{API}/assets/{}", release.id),
                "GitHub API",
            )?);
            plan.push(Endpoint::new(github.clone(), "GitHub Releases")?);
        }
        if self.source != Source::GitHub {
            let config = self.clone().normalized()?;
            let preferred = match self.accelerator {
                Accelerator::Com => COM,
                Accelerator::Org => ORG,
                Accelerator::Custom => &config.prefix,
            };
            let mut prefixes = vec![preferred];
            if self.source == Source::Auto {
                prefixes.extend([COM, ORG].into_iter().filter(|&p| p != preferred));
            }
            for prefix in prefixes {
                plan.push(Endpoint::new(format!("{prefix}{github}"), "加速代理")?);
            }
        }
        Ok(plan)
    }
}

struct Endpoint {
    url: String,
    host: String,
    label: &'static str,
}

impl Endpoint {
    fn new(url: String, label: &'static str) -> Result<Self> {
        let host = Url::parse(&url)?
            .host_str()
            .context("无效的下载地址")?
            .to_owned();
        Ok(Self { url, host, label })
    }
}

pub(in crate::ui) struct Package {
    pub path: tempfile::TempPath,
    pub source: String,
}

fn verify(bytes: &[u8], release: &Release) -> Result<()> {
    ensure!(
        bytes.len() as u64 == release.size
            && bytes.starts_with(b"MZ")
            && digest(bytes)?.eq_ignore_ascii_case(&release.digest),
        "安装包大小或 SHA-256 校验失败"
    );
    Ok(())
}

// Read the PE version resource as data, without loading code from the package.
fn version_matches(path: &Path, expected: &semver::Version) -> Result<bool> {
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let len = GetFileVersionInfoSizeW(path.as_ptr(), std::ptr::null_mut());
        ensure!(len > 0 && len <= 4 * 1024 * 1024);
        let mut data = vec![0u8; len as usize];
        ensure!(GetFileVersionInfoW(path.as_ptr(), 0, len, data.as_mut_ptr().cast()) != 0);
        let (mut info, mut size) = (std::ptr::null_mut(), 0);
        ensure!(
            VerQueryValueW(
                data.as_ptr().cast(),
                [92u16, 0].as_ptr(),
                &mut info,
                &mut size
            ) != 0
                && !info.is_null()
                && size as usize >= size_of::<VS_FIXEDFILEINFO>()
        );
        let v = info.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        Ok(v.dwSignature == 0xfeef04bd
            && [
                v.dwFileVersionMS >> 16,
                v.dwFileVersionMS & 0xffff,
                v.dwFileVersionLS >> 16,
            ]
            .map(u64::from)
                == [expected.major, expected.minor, expected.patch])
    }
}

fn retrieve(
    config: &Download,
    release: &Release,
    mut fetch: impl FnMut(&Endpoint, u128) -> Result<Vec<u8>>,
) -> Result<(Vec<u8>, String)> {
    let plan = config.plan(release)?;
    let started = Instant::now();
    let mut failure = anyhow::anyhow!("没有可用的下载线路");
    for (index, endpoint) in plan.iter().enumerate() {
        let remaining = 120_000u128.saturating_sub(started.elapsed().as_millis());
        let budget = remaining / (plan.len() - index) as u128;
        if budget < 10 {
            break;
        }
        match fetch(endpoint, budget).and_then(|bytes| {
            verify(&bytes, release)?;
            Ok(bytes)
        }) {
            Ok(bytes) => {
                let label = if endpoint.label == "加速代理" {
                    endpoint.host.clone()
                } else {
                    endpoint.label.into()
                };
                return Ok((bytes, label));
            }
            Err(e) => failure = e,
        }
    }
    Err(failure)
}

pub(in crate::ui) fn download(
    net: &Network,
    config: &Download,
    release: &Release,
) -> Result<Package> {
    let (bytes, source) = retrieve(config, release, |endpoint, budget| {
        request(
            net,
            &endpoint.url,
            release.size,
            "Accept: application/octet-stream",
            Some(&endpoint.host),
            budget,
        )
    })?;
    let exe = std::env::current_exe()?;
    stage(exe.parent().context("程序目录")?, &bytes, source, release)
}

fn stage(dir: &Path, bytes: &[u8], source: String, release: &Release) -> Result<Package> {
    let mut file = tempfile::NamedTempFile::new_in(dir).context("无法写入程序目录")?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    let path = file.into_temp_path();
    ensure!(
        version_matches(&path, &release.version).unwrap_or(false),
        "安装包版本与发布标签不一致"
    );
    Ok(Package { path, source })
}

pub(super) fn recheck(path: &Path, release: &Release) -> Result<()> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    let mut data = Vec::new();
    file.take(release.size + 1).read_to_end(&mut data)?;
    verify(&data, release)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Release, Vec<u8>) {
        let bytes = b"MZ-test".to_vec();
        let release = Release {
            id: 42,
            tag: "v1.2.3".into(),
            version: "1.2.3".parse().unwrap(),
            notes: String::new(),
            size: bytes.len() as u64,
            digest: digest(&bytes).unwrap(),
        };
        (release, bytes)
    }

    #[test]
    fn selection_controls_real_urls_and_fallback() -> Result<()> {
        let (r, bytes) = fixture();
        let mut c = Download {
            source: Source::Auto,
            accelerator: Accelerator::Custom,
            prefix: "https://cdn.example/path".into(),
        };
        let mut seen = vec![];
        let (_, source) = retrieve(&c, &r, |ep, ms| {
            seen.push(ep.host.clone());
            assert!(ms > 0 && ms <= 120_000);
            if seen.len() < 3 {
                anyhow::bail!("timeout")
            }
            if seen.len() == 3 {
                assert_eq!(
                    ep.url,
                    "https://cdn.example/path/https://github.com/aarbbs/DeskTwill/releases/download/v1.2.3/DeskTwill.exe"
                );
                return Ok(b"MZ-fake".to_vec());
            }
            Ok(bytes.clone())
        })?;
        assert_eq!(source, "gh-proxy.com");
        assert_eq!(
            seen,
            [
                "api.github.com",
                "github.com",
                "cdn.example",
                "gh-proxy.com"
            ]
        );
        c.source = Source::Accelerator;
        assert_eq!(c.plan(&r)?.len(), 1);
        assert_eq!(c.plan(&r)?[0].host, "cdn.example");
        assert!(retrieve(&c, &r, |_, _| Ok(b"MZ-fake".to_vec())).is_err());
        c.source = Source::GitHub;
        assert_eq!(c.plan(&r)?.len(), 2);
        assert!(c.plan(&r)?.iter().all(|e| e.host.ends_with("github.com")));
        c.source = Source::Auto;
        c.accelerator = Accelerator::Org;
        let plan = c.plan(&r)?;
        assert_eq!(plan[2].host, "gh-proxy.org");
        assert_eq!(plan[3].host, "gh-proxy.com");
        assert_eq!(plan.len(), 4);
        Ok(())
    }

    #[test]
    fn custom_prefix_is_https_only() {
        for raw in [
            "",
            "http://cdn.example",
            "https://a:b@host/",
            "https://host/?key=abc",
            "https://host/#x",
            "https://host/ bad",
        ] {
            assert!(
                Download {
                    accelerator: Accelerator::Custom,
                    prefix: raw.into(),
                    ..Default::default()
                }
                .normalized()
                .is_err()
            );
        }
    }

    #[test]
    fn staging_waits_for_confirmation_and_cancel_leaves_the_program_intact() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let exe = dir.path().join("DeskTwill.exe");
        std::fs::write(&exe, b"installed")?;
        let bytes = std::fs::read(std::env::current_exe()?)?;
        let mut r = fixture().0;
        r.size = bytes.len() as u64;
        r.digest = digest(&bytes)?;
        r.version = env!("CARGO_PKG_VERSION").parse()?;
        let package = stage(dir.path(), &bytes, "local".into(), &r)?;
        recheck(&package.path, &r)?;
        let staged = package.path.to_path_buf();
        let state = super::super::State::Staged(r, package);
        assert!(state.release().is_some());
        assert_eq!(std::fs::read(&exe)?, b"installed");
        drop(state);
        assert!(!staged.exists());
        assert_eq!(std::fs::read(exe)?, b"installed");
        Ok(())
    }

    #[test]
    fn resource_version_and_staged_digest_must_match() -> Result<()> {
        let exe = std::env::current_exe()?;
        assert!(version_matches(&exe, &env!("CARGO_PKG_VERSION").parse()?)?);
        assert!(!version_matches(&exe, &"999.0.0".parse()?)?);
        let (r, data) = fixture();
        let file = tempfile::NamedTempFile::new()?;
        std::fs::write(file.path(), data)?;
        recheck(file.path(), &r)?;
        std::fs::write(file.path(), b"MZ-fake")?;
        assert!(recheck(file.path(), &r).is_err());
        Ok(())
    }
}
