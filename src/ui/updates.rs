//! Host releases and independent market files use separate endpoints and limits.
//! A release must include DeskTwill.exe and GitHub's SHA-256 asset digest.
use anyhow::{Context as _, Result, ensure};
use semver::Version;
use serde_json::Value;
use std::{io::Write, os::windows::process::CommandExt, process::Command};
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
const API: &str = "https://api.github.com/repos/aarbbs/DeskTwill/releases";
const MAX: u64 = 200 * 1024 * 1024;
#[derive(Clone, Debug)]
pub(super) struct Release {
    pub version: Version,
    id: u64,
    size: u64,
    digest: String,
}
pub(super) enum State {
    Idle,
    Checking,
    Current,
    Found(Release),
    Downloading,
    Ready,
    Error(&'static str),
}
impl State {
    pub fn label(&self) -> String {
        match self {
            Self::Idle => "从 GitHub Releases 检查正式版",
            Self::Checking => "正在检查更新…",
            Self::Current => "暂无更新的正式版本",
            Self::Found(r) => return format!("发现新版本 {}", r.version),
            Self::Downloading => "正在下载并验证更新…",
            Self::Ready => "已更新，下次启动时生效",
            Self::Error(e) => e,
        }
        .into()
    }
}

fn fetch(suffix: &str, limit: u64, accept: &str) -> Result<Vec<u8>> {
    request(&format!("{API}{suffix}"), limit, accept, true)
}

pub(super) fn market_file(file: &str, limit: usize) -> Result<Vec<u8>> {
    request(
        &format!("https://raw.githubusercontent.com/aarbbs/DeskTwill/main/market/{file}"),
        limit as u64,
        "Accept: application/octet-stream",
        false,
    )
}

#[cfg(test)]
thread_local! {
    // Only the opt-in integration test thread can contact the public catalog.
    pub(super) static LIVE_MARKET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn request(url: &str, limit: u64, accept: &str, release: bool) -> Result<Vec<u8>> {
    let allowed = !super::desktop::isolated();
    #[cfg(test)]
    let allowed = allowed || (!release && LIVE_MARKET.get());
    ensure!(allowed);
    let bin = std::path::PathBuf::from(std::env::var_os("SystemRoot").context("Windows")?)
        .join("System32")
        .join("curl.exe");
    ensure!(bin.is_absolute());
    let output = Command::new(bin)
        .creation_flags(0x08000000)
        .args([
            "-q",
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
            "10",
            "--max-time",
            if release { "120" } else { "25" },
            "--max-filesize",
            &limit.to_string(),
            "-H",
            accept,
            "-A",
            "DeskTwill-Updater",
            url,
        ])
        .output()?;
    ensure!(
        output.status.success() && output.stdout.len() as u64 <= limit,
        "网络请求失败"
    );
    Ok(output.stdout)
}
fn parse(bytes: &[u8]) -> Result<Option<Release>> {
    let releases: Vec<Value> = serde_json::from_slice(bytes)?;
    let current = Version::parse(env!("CARGO_PKG_VERSION"))?;
    let best = releases
        .iter()
        .filter(|r| r["draft"] == false && r["prerelease"] == false)
        .filter_map(|r| {
            let tag = r["tag_name"].as_str()?;
            let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
            (version.pre.is_empty() && version > current).then_some((version, r))
        })
        .max_by(|a, b| a.0.cmp(&b.0));
    let Some((version, r)) = best else {
        return Ok(None);
    };
    let asset = r["assets"]
        .as_array()
        .context("assets")?
        .iter()
        .find(|a| a["name"] == "DeskTwill.exe")
        .context("找不到正式版安装包")?;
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
        id,
        size,
        digest: digest.into(),
    }))
}

pub(super) fn check() -> Result<Option<Release>> {
    parse(&fetch(
        "?per_page=30",
        4 * 1024 * 1024,
        "Accept: application/vnd.github+json",
    )?)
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
pub(super) fn download(release: Release) -> Result<tempfile::TempPath> {
    let bytes = fetch(
        &format!("/assets/{}", release.id),
        release.size,
        "Accept: application/octet-stream",
    )?;
    ensure!(
        bytes.len() as u64 == release.size
            && bytes.starts_with(b"MZ")
            && digest(&bytes)? == release.digest
    );
    let exe = std::env::current_exe()?;
    let mut file = tempfile::NamedTempFile::new_in(exe.parent().context("程序目录")?)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    Ok(file.into_temp_path())
}
// Rename within one directory. Windows keeps the existing image mapped until
// exit. Never run the download as a helper or install into a different profile.
pub(super) fn install(file: tempfile::TempPath) -> Result<()> {
    ensure!(!super::desktop::isolated());
    let exe = std::env::current_exe()?;
    replace(&exe, file)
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
    #[test]
    fn release_policy_and_digest() -> Result<()> {
        assert!(parse(b"[]")?.is_none());
        let hash = digest(b"abc")?;
        assert_eq!(
            hash,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let mut input = serde_json::json!([{"tag_name":"v100.0.1","draft":false,"prerelease":true},
        {"tag_name":"v99.0.0","draft":false,"prerelease":false,"assets":[{"id":42,"size":5000,"name":"DeskTwill.exe","digest":format!("sha256:{hash}")}]}]);
        assert_eq!(parse(input.to_string().as_bytes())?.unwrap().id, 42);
        input[1]["assets"][0]["digest"] = Value::Null;
        assert!(parse(input.to_string().as_bytes()).is_err());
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
