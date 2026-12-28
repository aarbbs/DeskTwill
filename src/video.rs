//! Stream opaque BGRA into a local H.264 encoder. No capture device or audio input
//! is opened by the encoder. A recording stays temporary until explicitly saved.
mod playback;
use crate::frame::Bitmap;
use anyhow::{Context, Result, ensure};
pub use playback::Playback;
use std::{
    fs::File,
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};
use tempfile::{NamedTempFile, TempDir};

pub const FPS: u32 = 30;

pub struct Recording {
    _dir: TempDir,
    pub path: PathBuf,
    pub frames: u32,
    pub audio: bool,
    pub report: String,
    pub poster: Option<Bitmap>,
    pub size: (u32, u32),
    pcm: Option<NamedTempFile>,
    pub warning: Option<&'static str>,
}
impl Recording {
    pub fn attach(&mut self, pcm: NamedTempFile) -> Result<()> {
        let out = self._dir.path().join("sound.mp4");
        let status = Command::new(encoder_path()?)
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(&self.path)
            .args(["-f", "s16le", "-ar", "48000", "-ac", "1", "-i"])
            .arg(pcm.path())
            .args([
                "-map",
                "0:v:0",
                "-map",
                "1:a:0",
                "-c:v",
                "copy",
                "-c:a",
                "aac",
                "-b:a",
                "96k",
                "-movflags",
                "+faststart",
            ])
            .arg(&out)
            .creation_flags(0x08000000)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()?;
        ensure!(status.success(), "音轨编码失败");
        self.path = out;
        self.audio = true;
        self.pcm = Some(pcm);
        Ok(())
    }
    /// Decode just the poster. Keep the original fallback if playback fails.
    pub fn review(&mut self) {
        if let Ok(stream) = self.decode(0, false, false)
            && let Ok((_, frame)) = stream.frames.recv_blocking()
        {
            self.poster = Some(frame);
        }
    }
    pub fn save(&self, target: &Path) -> Result<()> {
        let mut copy = NamedTempFile::new_in(target.parent().context("目标目录不存在")?)?;
        std::io::copy(&mut File::open(&self.path)?, &mut copy)?;
        copy.persist(target)
            .context("保存失败，请检查磁盘及文件权限")?;
        Ok(())
    }
}

pub(crate) fn encoder_path() -> Result<PathBuf> {
    let program_files =
        std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join(r"ffmpeg\bin"));
    let path = std::env::var_os("PATH").unwrap_or_default();
    program_files
        .into_iter()
        .chain(std::env::split_paths(&path))
        .filter(|p| p.is_absolute())
        .map(|p| p.join("ffmpeg.exe"))
        .find(|p| p.is_file())
        .context("录屏需要 FFmpeg，请安装含 libx264 的版本并加入 PATH")
}

pub struct Encoder {
    child: Child,
    recording: Option<Recording>,
    size: (u32, u32),
}
impl Encoder {
    pub fn start(w: u32, h: u32) -> Result<Self> {
        ensure!(
            w >= 16 && h >= 16 && w <= 4096 && h <= 4096 && w * h <= 9_000_000,
            "录屏区域须在 16 至 4096 像素之间且不超过 900 万像素"
        );
        let dir = tempfile::Builder::new().prefix("DeskTwill-").tempdir()?;
        let path = dir.path().join("recording.mp4");
        let child = Command::new(encoder_path()?)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-f",
                "rawvideo",
                "-pixel_format",
                "bgra",
                "-video_size",
                &format!("{w}x{h}"),
                "-framerate",
                &FPS.to_string(),
                "-i",
                "pipe:0",
                "-an",
                "-sn",
                "-dn",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "19",
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ])
            .arg(&path)
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("无法启动本地 FFmpeg 编码器")?;
        Ok(Self {
            child,
            recording: Some(Recording {
                _dir: dir,
                path,
                frames: 0,
                audio: false,
                report: String::new(),
                poster: None,
                size: (w.next_multiple_of(2), h.next_multiple_of(2)),
                pcm: None,
                warning: None,
            }),
            size: (w, h),
        })
    }
    pub fn push(&mut self, b: &Bitmap) -> Result<()> {
        ensure!((b.width, b.height) == self.size, "录制区域尺寸变化");
        self.child
            .stdin
            .as_mut()
            .context("编码器已停止")?
            .write_all(&b.bytes)
            .context("录屏失败，请检查磁盘及 libx264 编码器")?;
        self.recording.as_mut().unwrap().frames += 1;
        Ok(())
    }
    pub fn finish(mut self) -> Result<Recording> {
        drop(self.child.stdin.take());
        ensure!(
            self.child.wait()?.success(),
            "编码失败，请检查 FFmpeg 和磁盘空间"
        );
        let rec = self.recording.take().unwrap();
        ensure!(
            rec.frames > 0 && rec.path.metadata()?.len() > 0,
            "未录到有效画面"
        );
        Ok(rec)
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        if self.recording.is_some() {
            drop(self.child.stdin.take());
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// Decode the demo generated by the live GPUI smoke run. The left pane is a
/// synthetic user's view (same native border geometry and rendered controls).
/// The right pane comes directly from the saved H.264 stream.
#[cfg(all(test, feature = "visual-tests"))]
pub(crate) fn compare_demo() {
    use crate::{
        annotation::sample_text,
        geometry::{Point, Rect},
        output::save_png,
    };
    let decode = |args: &[&str]| {
        let run = Command::new(encoder_path().unwrap())
            .args(["-v", "error", "-i", ".local/previews/demo-mic.mp4"])
            .args(args)
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(run.status.success());
        run.stdout
    };
    let raw = decode(&[
        "-map", "0:v", "-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1",
    ]);
    let pcm = decode(&[
        "-map", "0:a", "-f", "s16le", "-ar", "48000", "-ac", "1", "pipe:1",
    ]);
    let frame = 360 * 200 * 4;
    assert!(raw.len() > frame * 12 && raw.len().is_multiple_of(frame));
    let frames = raw.len() / frame;
    assert!(pcm.iter().all(|v| *v == 0));
    let skew = (pcm.len() / 2).abs_diff(frames * (48000 / FPS as usize));
    assert!(skew <= 1024);
    assert!(raw[..frame] != raw[raw.len() - frame..]);
    let decoded = Bitmap {
        width: 360,
        height: 200,
        bytes: raw[..frame].to_vec(),
    };
    save_png(
        ".local/previews/exported-frame.png".as_ref(),
        decoded.clone(),
    )
    .unwrap();
    // Colour changes around the white pointer, click halo and keyboard badge
    // must survive compression. The top left should remain the page's teal.
    let mut original = crate::ui::sample::viewport(360, 200, 0).unwrap();
    let delta = |r: Rect| {
        (r.y..r.bottom)
            .flat_map(|y| (r.x..r.right).map(move |x| ((y * 360 + x) * 4) as usize))
            .filter(|i| (0..3).any(|k| decoded.bytes[i + k].abs_diff(original.bytes[i + k]) > 42))
            .count()
    };
    assert!(delta(Rect::new(0, 0, 160, 3)) < 8);
    assert!(delta(Rect::new(204, 94, 222, 115)) > 40);
    assert!(delta(Rect::new(187, 79, 204, 106)) > 12);
    assert!(delta(Rect::new(114, 165, 246, 198)) > 200);
    let panel = image::open(".local/previews/recording-panel.png")
        .unwrap()
        .into_rgba8();
    let mut panel = Bitmap {
        width: panel.width(),
        height: panel.height(),
        bytes: panel.into_raw(),
    };
    for p in panel.bytes.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let desk = Rect::new(0, 0, 940, 512);
    let mut proof = Bitmap {
        width: 940,
        height: 512,
        bytes: [245, 247, 246, 255].repeat(940 * 512),
    };
    let mut fx = crate::demo::Effects::default();
    let opts = crate::demo::Options {
        pointer: true,
        clicks: true,
        keys: true,
        ..Default::default()
    };
    fx.mouse(crate::demo::sample(desk, opts), 0);
    let keys = crate::demo::pad::Keys {
        caps: ["Ctrl", "S"]
            .map(|name| crate::demo::pad::Cap {
                name,
                count: 1,
                up: false,
            })
            .to_vec(),
        fade: 1.,
        epoch: 0,
    };
    for layer in fx.layers(360, 200, opts, &keys, 0) {
        layer.blend(&mut original)
    }
    fx.pointer(&mut original);
    for (r, thick, color) in crate::border::edges(Rect::new(0, 0, 360, 200), 1., false) {
        let [blue, g, red, _] = color.to_le_bytes();
        for y in r.y..r.bottom {
            for x in r.x..r.right {
                if x < r.x + thick
                    || x >= r.right - thick
                    || y < r.y + thick
                    || y >= r.bottom - thick
                {
                    let n = (y * 360 + x) as usize * 4;
                    original.bytes[n..n + 4].copy_from_slice(&[blue, g, red, 255]);
                }
            }
        }
    }
    for (x, y, src) in [(58, 124, original), (522, 124, decoded), (43, 348, panel)] {
        for (i, row) in src.bytes.chunks_exact(src.width as usize * 4).enumerate() {
            let start = ((y + i) * 940 + x) * 4;
            proof.bytes[start..start + row.len()].copy_from_slice(row);
        }
    }
    for (x, y, size, c, t) in [
        (45, 23, 25, 0x123839, "DeskTwill    /    录屏范围与导出效果"),
        (
            58,
            78,
            18,
            0x05695f,
            "屏幕示意    ·    相同反馈图层与真实控制条",
        ),
        (522, 78, 18, 0x05695f, "导出视角    ·    MP4 首帧实际解码"),
        (522, 356, 17, 0x123839, "360 × 200 px    /    H.264"),
        (
            522,
            391,
            15,
            0x38575b,
            "点击环与按键台均可见，视频仅合成一次。",
        ),
        (522, 418, 15, 0x38575b, "录屏边框与操作面板仅用于控制。"),
        (
            45,
            473,
            13,
            0x516e72,
            "自建测试页  ·  模拟点击与键帽  ·  静音测试源",
        ),
    ] {
        sample_text(&mut proof, desk, Point::new(x, y), t, size, c).unwrap();
    }
    save_png(".local/previews/recording-comparison.png".as_ref(), proof).unwrap();
    println!("Decoded {frames} frames plus silent mono AAC, decoded audio padding {skew} samples");
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "synthetic effects and frame-accurate MP4 decode"]
    fn silent_effect_film() {
        use crate::{
            demo::{
                Effects, Mouse, Options,
                pad::{Cap, Keys},
            },
            geometry::Point,
            ui::sample,
        };
        use std::io::Read;
        let snap = sample::scene().unwrap();
        let base = snap.bitmap.crop(&snap.scene, sample::CARD).unwrap();
        let compose = |fx: &mut Effects, n: u32| {
            let t = n as u64 * 1000 / FPS as u64;
            let pos = match n {
                0..=48 => Point::new(192, 248),
                49..=84 => Point::new(666, 158),
                85..=130 => Point::new(350 + (n as i32 - 85) * 6, 310),
                131..=150 => Point::new(798, 222),
                _ => Point::new(548, 326),
            };
            let mouse = Mouse {
                cursor: Some(pos),
                buttons: [
                    matches!(n,8..=16|26..=28|33..=35|85..=115|134..=138|198..=206),
                    matches!(n, 53..=67),
                ],
            };
            fx.mouse(mouse, t);
            let (names, up): (&[&str], u32) = match n {
                8..=33 => (&["A"], 21),
                49..=82 => (&["Num 8"], 69),
                85..=128 => (&["Shift", "→"], 116),
                134..=161 => (&["F5"], 149),
                165..=176 => (&["Ctrl"], 207),
                177..=188 => (&["Ctrl", "Shift"], 207),
                189..=222 => (&["Ctrl", "Shift", "S"], 207),
                _ => (&[], 0),
            };
            let keys = Keys {
                caps: names
                    .iter()
                    .map(|name| Cap {
                        name,
                        count: if (142..=161).contains(&n) { 2 } else { 1 },
                        up: n >= up,
                    })
                    .collect(),
                fade: ((up + 15).saturating_sub(n) as f32 / 9.).min(1.),
                epoch: 0,
            };
            let opts = Options {
                pointer: true,
                clicks: true,
                keys: true,
                large: true,
                top: (49..=82).contains(&n),
                ..Default::default()
            };
            let mut frame = base.clone();
            let mut screen = base.clone();
            for layer in fx.layers(800, 460, opts, &keys, t) {
                layer.blend(&mut frame);
                // Independent source-over reference for each pixel sent to the HWND.
                for (i, src) in layer.bitmap.bytes.as_chunks::<4>().0.iter().enumerate() {
                    let w = layer.bitmap.width as usize;
                    let start =
                        ((layer.rect.y as usize + i / w) * 800 + layer.rect.x as usize + i % w) * 4;
                    let dst = &mut screen.bytes[start..start + 4];
                    for c in 0..3 {
                        dst[c] = (src[c] as f32 + dst[c] as f32 * (1. - src[3] as f32 / 255.))
                            .round() as u8
                    }
                }
            }
            assert!(screen.bytes == frame.bytes, "HUD reference mismatch at {n}");
            fx.pointer(&mut frame);
            frame
        };
        let mut fx = Effects::default();
        let mut enc = Encoder::start(800, 460).unwrap();
        for n in 0..240 {
            enc.push(&compose(&mut fx, n)).unwrap()
        }
        let rec = enc.finish().unwrap();
        if cfg!(feature = "visual-tests") {
            rec.save(Path::new(".local/previews/effects.mp4")).unwrap()
        }
        let mut child = Command::new(encoder_path().unwrap())
            .args(["-v", "error", "-i"])
            .arg(&rec.path)
            .args(["-f", "rawvideo", "-pix_fmt", "bgra", "pipe:1"])
            .creation_flags(0x08000000)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = child.stdout.as_mut().unwrap();
        let mut max_mae = 0f64;
        let mut fx = Effects::default();
        let mut decoded = base.clone();
        for n in 0..240 {
            out.read_exact(&mut decoded.bytes).unwrap();
            let original = compose(&mut fx, n);
            let err = decoded
                .bytes
                .iter()
                .zip(&original.bytes)
                .map(|(a, b)| a.abs_diff(*b) as u64)
                .sum::<u64>();
            max_mae = max_mae.max(err as f64 / (800. * 460. * 3.));
            if cfg!(feature = "visual-tests") && matches!(n, 12 | 70 | 107 | 211) {
                crate::output::save_png(
                    Path::new(&format!(".local/previews/effect-{n}.png")),
                    decoded.clone(),
                )
                .unwrap();
            }
        }
        assert_eq!(out.read(&mut [0]).unwrap(), 0);
        assert!(child.wait().unwrap().success());
        println!("240 frames, exact pre-encode HUD reference, max frame RGB MAE {max_mae:.3}");
        assert!(max_mae < 5.);
    }
    #[test]
    #[ignore = "requires local FFmpeg with libx264"]
    fn mp4_decodes_and_changes() {
        let mut encoder = Encoder::start(321, 181).unwrap();
        for i in 0..30 {
            encoder
                .push(&crate::ui::sample::viewport(321, 181, i * 14).unwrap())
                .unwrap();
        }
        let rec = encoder.finish().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("合成录屏.mp4");
        rec.save(&out).unwrap();
        let decoded = Command::new(encoder_path().unwrap())
            .args(["-v", "error", "-i"])
            .arg(&out)
            .args(["-f", "rawvideo", "-pix_fmt", "rgb24", "pipe:1"])
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(decoded.status.success());
        let stride = 322 * 182 * 3;
        assert_eq!(decoded.stdout.len(), 30 * stride);
        assert_ne!(decoded.stdout[..stride], decoded.stdout[29 * stride..]);
        // Verify paused seeking against the independently decoded MP4.
        for target in [0, 14, 29] {
            let seek = rec.decode(target, false, false).unwrap();
            let (index, frame) = seek.frames.recv_blocking().unwrap();
            assert_eq!(index, target);
            assert_eq!((frame.width, frame.height), (322, 182));
            let rgb = &decoded.stdout[target as usize * stride..][..stride];
            let error: usize = frame
                .bytes
                .as_chunks::<4>()
                .0
                .iter()
                .zip(rgb.as_chunks::<3>().0)
                .map(|(b, p)| {
                    (0..3)
                        .map(|i| b[2 - i].abs_diff(p[i]) as usize)
                        .sum::<usize>()
                })
                .sum();
            assert!(error < stride * 2, "seek error {error} at {target}");
        }
        println!("30 changing video frames decoded at 322 × 182");
        if cfg!(feature = "visual-tests") {
            rec.save(Path::new(".local/previews/recording.mp4"))
                .unwrap();
        }
    }
}
