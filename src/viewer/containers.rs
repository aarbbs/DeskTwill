//! Decode just the primary still, using the bundled, verified FFmpeg build.
//! Fixed demuxers and protocols only. No shell, playlists or external tracks.
use super::*;
use std::{
    os::windows::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

impl Decoder {
    pub(super) fn container(&self, path: &Path, format: &str) -> Result<Vec<Frame>> {
        ensure!(path.is_absolute(), "请使用图片的完整路径。");
        if self.tool.get().is_none() {
            let dir = tempfile::tempdir()?;
            crate::video::unpack_ffmpeg(dir.path())?;
            let _ = self.tool.set(dir);
        }
        let tool = self.tool.get().unwrap();
        let mut child = Command::new(tool.path().join("ffmpeg.exe"))
            .args([
                "-nostdin",
                "-v",
                "error",
                "-max_alloc",
                "536870912",
                "-protocol_whitelist",
                "file",
                "-f",
                format,
                "-max_pixels",
                "64000000",
                "-threads",
                "2",
                "-i",
            ])
            .arg(path)
            .args([
                "-map",
                "0:v:0",
                "-frames:v",
                "1",
                "-c:v",
                "pam",
                "-pix_fmt",
                "rgba",
                "-f",
                "image2pipe",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(0x08000000)
            .spawn()
            .context("无法启动内置图片解码器。")?;
        let stdout = child.stdout.take().unwrap();
        let max = PIXELS * 4 + 1024;
        let bytes = std::thread::scope(|scope| -> Result<_> {
            let read = scope.spawn(move || {
                let mut bytes = Vec::new();
                stdout.take(max + 1).read_to_end(&mut bytes)?;
                std::io::Result::Ok(bytes)
            });
            let start = Instant::now();
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        ensure!(
                            status.success(),
                            "无法解码此图片，请检查格式、尺寸和文件完整性。"
                        );
                        break;
                    }
                    Ok(None) if start.elapsed() < Duration::from_secs(20) => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    _ => {
                        let _ = child.kill();
                        let _ = child.wait();
                        bail!("解码超时或进程异常，请尝试其他图片。");
                    }
                }
            }
            Ok(read
                .join()
                .map_err(|_| anyhow::anyhow!("读取图片失败。"))??)
        })?;
        ensure!(bytes.len() as u64 <= max, "解码结果超过 6400 万像素。");
        raster(&bytes, "pam")
    }
}
