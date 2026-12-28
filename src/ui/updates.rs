//! Host releases and independent market files use separate endpoints and limits.
//! A release must include DeskTwill.exe and GitHub's SHA-256 asset digest.
use anyhow::{Context as _, Result, ensure};
use semver::Version;
use serde_json::Value;
use std::{os::windows::process::CommandExt, process::Command};
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
mod download;
pub(super) use download::{Accelerator, Download, Package, Source, download};
mod network;
pub(super) use network::{Network, Route};
mod schedule;
pub(super) use schedule::Checks;
const API: &str = "https://api.github.com/repos/aarbbs/DeskTwill/releases";
const MARKET_HOST: &str = "raw.githubusercontent.com";
const MAX: u64 = 200 * 1024 * 1024;
#[derive(Clone, Debug)]
pub(super) struct Release {
    pub version: Version,
    pub notes: String,
    tag: String,
    id: u64,
    size: u64,
    digest: String,
}
impl Release {
    pub fn installation_details(&self) -> String {
        format!(
            "DeskTwill {}（{:.1} MiB）已通过校验。确认后将替换程序文件，重启后生效。便签、剪贴板和设置将保留。",
            self.version,
            self.size as f64 / 1_048_576.
        )
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Channel {
    #[default]
    Stable,
    Beta,
}
impl Channel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stable => "稳定版",
            Self::Beta => "测试版",
        }
    }
}

pub(super) enum State {
    Idle,
    Checking,
    Current,
    Found(Release),
    Downloading(Release),
    DownloadFailed(Release, String),
    Staged(Release, Package),
    Installing,
    Ready,
    Error(String),
}
impl State {
    pub fn busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading(_) | Self::Installing | Self::Ready
        )
    }
    pub fn release(&self) -> Option<&Release> {
        match self {
            Self::Found(r)
            | Self::Downloading(r)
            | Self::DownloadFailed(r, _)
            | Self::Staged(r, _) => Some(r),
            _ => None,
        }
    }
    pub fn label(&self) -> String {
        match self {
            Self::Idle => "检查 DeskTwill 更新".into(),
            Self::Checking => "正在检查更新…".into(),
            Self::Current => "已是最新版本".into(),
            Self::Found(r) => format!("发现新版本 {}", r.version),
            Self::Downloading(r) => format!("正在下载并校验 {}…", r.version),
            Self::Staged(r, _) => format!("{} 已下载，等待确认安装", r.version),
            Self::Installing => "正在安装更新…".into(),
            Self::Ready => "已安装更新，重启后生效".into(),
            Self::Error(e) | Self::DownloadFailed(_, e) => e.clone(),
        }
    }
}

pub(super) fn market_file(net: &Network, file: &str, limit: usize) -> Result<Vec<u8>> {
    request(
        net,
        &format!("https://{MARKET_HOST}/aarbbs/DeskTwill/main/market/{file}"),
        limit as u64,
        "Accept: application/octet-stream",
        None,
        12_000,
    )
}

fn request_failure(code: Option<i32>) -> &'static str {
    match code {
        Some(5) => "无法解析代理地址，请检查代理设置",
        Some(6) => "无法解析服务器域名，请检查 DNS 或代理设置",
        Some(7) => "连接失败，请检查网络或代理设置",
        Some(22) => "服务器未能提供更新文件，请稍后重试",
        Some(28) => "连接超时，请稍后重试",
        Some(35 | 60) => "HTTPS 连接验证失败，请检查网络和系统时间",
        Some(63) => "更新文件超过大小限制",
        _ => "网络请求失败，请检查网络或代理设置",
    }
}

#[cfg(test)]
thread_local! {
    // Only the opt-in integration test thread can contact the public catalog.
    pub(super) static LIVE_MARKET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn request(
    net: &Network,
    url: &str,
    limit: u64,
    accept: &str,
    release_host: Option<&str>,
    total: u128,
) -> Result<Vec<u8>> {
    let release = release_host.is_some();
    let host = release_host.unwrap_or(MARKET_HOST);
    let allowed = !super::desktop::isolated();
    #[cfg(test)]
    let allowed = allowed || (!release && LIVE_MARKET.get());
    ensure!(allowed, "测试环境已禁用联网");
    let bin = std::path::PathBuf::from(std::env::var_os("SystemRoot").context("Windows")?)
        .join("System32")
        .join("curl.exe");
    ensure!(bin.is_absolute());
    let started = std::time::Instant::now();
    net.try_routes(host, |proxy, left| {
        let Some(timeout) = route_timeout(total, started.elapsed().as_millis(), left) else {
            return Ok(Err(anyhow::anyhow!(request_failure(Some(28)))));
        };
        let mut command = Command::new(&bin);
        // Explicitly isolate each attempt from the parent's proxy environment.
        command.env_remove("ALL_PROXY").env_remove("HTTPS_PROXY");
        if let Some(server) = proxy {
            command.env("HTTPS_PROXY", server);
            if net.route == Route::Manual {
                command.env_remove("NO_PROXY");
            }
        } else {
            command.env("NO_PROXY", "*");
        }
        let output = command
            .creation_flags(0x08000000)
            .args([
                "-q",
                "--globoff",
                "--fail",
                "--silent",
                if release {
                    "--location"
                } else {
                    "--no-location"
                },
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "4",
                "--max-time",
                &timeout,
                "--max-filesize",
                &limit.to_string(),
                "-H",
                accept,
                "-A",
                "DeskTwill-Updater",
                url,
            ])
            .output()
            .context("无法启动系统 curl，请检查 Windows 组件")?;
        if !output.status.success() {
            let code = output.status.code();
            let failure = anyhow::anyhow!(request_failure(code));
            if matches!(code, Some(5 | 6 | 7 | 18 | 28 | 35 | 52 | 55 | 56 | 97)) {
                return Err(failure);
            }
            return Ok(Err(failure));
        }
        if output.stdout.len() as u64 > limit {
            return Ok(Err(anyhow::anyhow!("下载文件超过大小限制")));
        }
        Ok(Ok(output.stdout))
    })?
}
fn route_timeout(total: u128, elapsed: u128, left: usize) -> Option<String> {
    let remaining = total.checked_sub(elapsed)?;
    let ms = remaining.checked_div(left as u128)?;
    (ms >= 10).then(|| format!("{}.{:03}", ms / 1000, ms % 1000))
}
#[test]
fn requests_share_one_deadline() {
    assert_eq!(route_timeout(12000, 0, 4).as_deref(), Some("3.000"));
    assert_eq!(route_timeout(12000, 8500, 1).as_deref(), Some("3.500"));
    assert_eq!(route_timeout(12000, 12001, 1), None);
    assert_eq!(route_timeout(120000, 0, 1).as_deref(), Some("120.000"));
}
fn parse(bytes: &[u8], channel: Channel) -> Result<Option<Release>> {
    let releases: Vec<Value> = serde_json::from_slice(bytes)?;
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let best = releases
        .iter()
        .filter(|r| {
            r["draft"] == false
                && (r["prerelease"] == false || channel == Channel::Beta && r["prerelease"] == true)
        })
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
            ((channel == Channel::Beta || version.pre.is_empty())
                && version.cmp_precedence(&current).is_gt())
            .then_some((version, r))
        })
        .max_by(|a, b| a.0.cmp_precedence(&b.0));
    let Some((version, r)) = best else {
        return Ok(None);
    };
    let asset = r["assets"]
        .as_array()
        .context("assets")?
        .iter()
        .find(|a| a["name"] == "DeskTwill.exe")
        .context("找不到 DeskTwill.exe")?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .context("缺少文件摘要")?;
    let id = asset["id"].as_u64().context("资源编号")?;
    let size = asset["size"].as_u64().context("文件大小")?;
    ensure!(
        id > 0
            && (1024..=MAX).contains(&size)
            && digest.len() == 64
            && digest.bytes().all(|b| b.is_ascii_hexdigit())
    );
    Ok(Some(Release {
        version,
        tag: r["tag_name"].as_str().unwrap().to_owned(),
        notes: r["body"].as_str().unwrap_or("").trim().to_owned(),
        id,
        size,
        digest: digest.into(),
    }))
}

pub(super) fn check(net: &Network, channel: Channel) -> Result<Option<Release>> {
    parse(
        &request(
            net,
            &format!("{API}?per_page=30"),
            4 * 1024 * 1024,
            "Accept: application/vnd.github+json",
            Some("api.github.com"),
            12_000,
        )?,
        channel,
    )
}
pub(super) fn digest(bytes: &[u8]) -> Result<String> {
    let mut hash = [0; 32];
    ensure!(
        unsafe {
            BCryptHash(
                BCRYPT_SHA256_ALG_HANDLE,
                std::ptr::null(),
                0,
                bytes.as_ptr(),
                bytes.len().try_into()?,
                hash.as_mut_ptr(),
                32,
            )
        } == 0
    );
    Ok(hash.iter().map(|x| format!("{x:02x}")).collect())
}
// Rename within one directory. Windows keeps the existing image mapped until
// exit. Never run the download as a helper or install into a different profile.
pub(super) fn install(package: Package, release: &Release) -> Result<()> {
    ensure!(!super::desktop::isolated());
    let exe = std::env::current_exe()?;
    download::recheck(&package.path, release)?;
    replace(&exe, package.path)
}
fn replace(exe: &std::path::Path, file: tempfile::TempPath) -> Result<()> {
    let backup = exe.with_extension("exe.previous");
    // A single previous image remains available for manual rollback.
    std::fs::rename(exe, &backup)?;
    if let Err(e) = file.persist_noclobber(exe) {
        std::fs::rename(&backup, exe)?;
        anyhow::bail!("更新失败，原版本已恢复：{e}")
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    #[test]
    fn release_policy_and_digest() -> Result<()> {
        assert!(parse(b"[]", Channel::Stable)?.is_none());
        let hash = digest(b"abc")?;
        assert_eq!(
            hash,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let mut input = serde_json::json!([{"tag_name":"v100.0.1","draft":false,"prerelease":true},
        {"tag_name":"v99.0.0","draft":false,"prerelease":false,"assets":[{"id":42,"size":5000,"name":"DeskTwill.exe","digest":format!("sha256:{hash}")}]}]);
        input[1]["body"] = "本次更新说明".into();
        let release = parse(input.to_string().as_bytes(), Channel::Stable)?.unwrap();
        assert_eq!(release.id, 42);
        assert_eq!(release.notes, "本次更新说明");
        assert!(release.installation_details().contains("99.0.0"));
        input[0]["assets"] = input[1]["assets"].clone();
        input[0]["tag_name"] = "v100.0.1-beta.2".into();
        assert_eq!(
            parse(input.to_string().as_bytes(), Channel::Beta)?
                .unwrap()
                .tag,
            "v100.0.1-beta.2"
        );
        assert_eq!(
            parse(input.to_string().as_bytes(), Channel::Stable)?
                .unwrap()
                .tag,
            "v99.0.0"
        );
        input[1]["assets"][0]["digest"] = Value::Null;
        assert!(parse(input.to_string().as_bytes(), Channel::Stable).is_err());
        Ok(())
    }
    #[test]
    fn replacement_is_local_and_recoverable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let exe = dir.path().join("sample.exe");
        std::fs::write(&exe, b"old")?;
        let mut f = tempfile::NamedTempFile::new_in(dir.path())?;
        f.write_all(b"new")?;
        replace(&exe, f.into_temp_path())?;
        assert_eq!(std::fs::read(&exe)?, b"new");
        assert_eq!(std::fs::read(exe.with_extension("exe.previous"))?, b"old");
        Ok(())
    }
}
