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

mod codec;
pub(crate) use codec::unpack as unpack_ffmpeg;

#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub enum Rate {
    Low = 15,
    Film = 24,
    #[default]
    Standard = 30,
    Smooth = 60,
}
impl Rate {
    pub const ALL: [Self; 4] = [Self::Low, Self::Film, Self::Standard, Self::Smooth];
    pub fn fps(self) -> u32 {
        self as u32
    }
    pub fn audio_offset(self, frame: u32) -> u64 {
        u64::from(frame) * u64::from(crate::mic::RATE) / u64::from(self.fps()) * 2
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    #[default]
    Mp4,
    Mkv,
    Mov,
}
impl Format {
    pub const ALL: [Self; 3] = [Self::Mp4, Self::Mkv, Self::Mov];
    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4 => "mp4",
            Self::Mkv => "mkv",
            Self::Mov => "mov",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4 => "MP4",
            Self::Mkv => "MKV",
            Self::Mov => "MOV",
        }
    }
}

pub struct Recording {
    _dir: TempDir,
    pub path: PathBuf,
    pub frames: u32,
    pub rate: Rate,
    pub codec: &'static str,
    pub audio: bool,
    pub report: String,
    pub poster: Option<Bitmap>,
    pub size: (u32, u32),
    pcm: Option<NamedTempFile>,
    pub warning: Option<&'static str>,
}
impl Recording {
    pub fn ffmpeg(&self) -> PathBuf {
        self._dir.path().join("ffmpeg.exe")
    }
    pub fn attach(&mut self, pcm: NamedTempFile) -> Result<()> {
        let out = self._dir.path().join("sound.mp4");
        let status = Command::new(self.ffmpeg())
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
        let _ = std::fs::remove_file(&self.path);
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
        let format = Format::ALL
            .into_iter()
            .find(|f| {
                target
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case(f.extension()))
            })
            .context("请选择 MP4、MKV 或 MOV 格式")?;
        if format == Format::Mp4 {
            std::io::copy(&mut File::open(&self.path)?, &mut copy)?;
        } else {
            // Remux into the temporary sibling. A failed export must never replace the destination.
            let mut command = Command::new(self.ffmpeg());
            command
                .args(["-nostdin", "-v", "error", "-y", "-i"])
                .arg(&self.path)
                .args(["-map", "0:v:0", "-map", "0:a:0?", "-c", "copy"]);
            if format == Format::Mov {
                command.args(["-movflags", "+faststart", "-f", "mov"]);
            } else {
                command.args(["-f", "matroska"]);
            }
            let status = command
                .arg(copy.path())
                .creation_flags(0x08000000)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()?;
            ensure!(
                status.success() && copy.as_file().metadata()?.len() > 0,
                "封装失败，请检查磁盘空间，原录屏仍可保存"
            );
        }
        copy.persist(target)
            .context("保存失败，请检查磁盘及文件权限")?;
        Ok(())
    }
}

pub struct Encoder {
    child: Child,
    recording: Option<Recording>,
    size: (u32, u32),
}
impl Encoder {
    pub fn start(w: u32, h: u32, rate: Rate) -> Result<Self> {
        ensure!(
            w >= 16 && h >= 16 && w <= 4096 && h <= 4096 && w * h <= 9_000_000,
            "录屏区域须在 16 至 4096 像素之间且不超过 900 万像素"
        );
        let dir = tempfile::Builder::new().prefix("DeskTwill-").tempdir()?;
        let path = dir.path().join("recording.mp4");
        let tool =
            codec::unpack(dir.path()).context("无法解压内置 FFmpeg，请检查临时目录和磁盘空间")?;
        let codec = codec::choose(&tool, w, h, rate);
        let child = Command::new(tool)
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
                &rate.fps().to_string(),
                "-i",
                "pipe:0",
                "-an",
                "-sn",
                "-dn",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2",
            ])
            .args(codec)
            .args(["-movflags", "+faststart"])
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
                rate,
                codec: codec[1],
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
            .context("录屏失败，请检查磁盘空间及显卡驱动")?;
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
    let dir = tempfile::tempdir().unwrap();
    let tool = codec::unpack(dir.path()).unwrap();
    let decode = |args: &[&str]| {
        let run = Command::new(&tool)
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
    let skew = (pcm.len() / 2).abs_diff(frames * (48000 / Rate::Smooth.fps() as usize));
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
            "点击环与快捷键均可见，视频仅合成一次。",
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
    fn audio_and_video_clocks_agree_for_every_rate() {
        for rate in Rate::ALL {
            let frames = rate.fps();
            assert_eq!(rate.audio_offset(frames), 96_000);
            assert_eq!(rate.audio_offset(frames * 1800), 172_800_000);
            assert_eq!(rate.audio_offset(1) % 2, 0);
        }
    }

    #[test]
    #[ignore = "synthetic video, embedded encoder and all container combinations"]
    fn rates_and_containers() {
        for rate in Rate::ALL {
            let mut encoder = Encoder::start(161, 91, rate).unwrap();
            let mut image = Bitmap {
                width: 161,
                height: 91,
                bytes: [10, 20, 30, 255].repeat(161 * 91),
            };
            for n in 0..rate.fps() {
                if n == rate.fps() / 2 {
                    image.bytes.fill(240);
                }
                encoder.push(&image).unwrap();
            }
            let mut rec = encoder.finish().unwrap();
            let dir = tempfile::tempdir().unwrap();
            let pcm = NamedTempFile::new().unwrap();
            pcm.as_file()
                .set_len(rate.audio_offset(rate.fps()))
                .unwrap();
            rec.attach(pcm).unwrap();
            let path = dir.path().join("原文件.txt");
            std::fs::write(&path, b"original").unwrap();
            assert!(rec.save(&path).is_err());
            assert_eq!(std::fs::read(path).unwrap(), b"original");
            for format in Format::ALL {
                let out = dir.path().join(format!("演示.{}", format.extension()));
                rec.save(&out).unwrap();
                let decode = Command::new(rec.ffmpeg())
                    .args(["-nostdin", "-hide_banner", "-i"])
                    .arg(&out)
                    .args([
                        "-map", "0:v", "-f", "rawvideo", "-pix_fmt", "gray", "pipe:1", "-map",
                        "0:a", "-f", "null", "-",
                    ])
                    .creation_flags(0x08000000)
                    .output()
                    .unwrap();
                let meta = String::from_utf8_lossy(&decode.stderr);
                assert!(
                    decode.status.success()
                        && meta.contains("Audio: aac")
                        && meta.contains("48000 Hz"),
                    "{meta}"
                );
                assert!(meta.contains(&format!("{} fps", rate.fps())), "{meta}");
                assert_eq!(
                    decode.stdout.len(),
                    162 * 92 * rate.fps() as usize,
                    "{meta}"
                );
                assert!(
                    decode.stdout[0] < 50 && decode.stdout[decode.stdout.len() - 162 * 92] > 220
                );
                let signature = std::fs::read(&out).unwrap();
                match format {
                    Format::Mp4 => assert_eq!(&signature[4..12], b"ftypisom"),
                    Format::Mov => assert_eq!(&signature[4..12], b"ftypqt  "),
                    Format::Mkv => assert_eq!(&signature[..4], &[0x1a, 0x45, 0xdf, 0xa3]),
                }
                println!("{} fps {} decoded with AAC", rate.fps(), format.label());
            }
            let seek = rec.decode(rate.fps() - 1, false, false).unwrap();
            assert!(seek.frames.recv_blocking().unwrap().1.bytes[0] > 220);
        }
    }

    #[test]
    #[ignore = "synthetic HD frame and hardware encoder probe"]
    fn hd_encoder() {
        let start = std::time::Instant::now();
        let mut enc = Encoder::start(1281, 721, Rate::Smooth).unwrap();
        let ready = start.elapsed();
        let image = Bitmap {
            width: 1281,
            height: 721,
            bytes: [38, 130, 190, 255].repeat(1281 * 721),
        };
        for _ in 0..60 {
            enc.push(&image).unwrap();
        }
        let rec = enc.finish().unwrap();
        println!(
            "HD {} startup {:?}, 60 frames {:?}",
            rec.codec,
            ready,
            start.elapsed() - ready
        );
        let (_, frame) = rec
            .decode(59, false, false)
            .unwrap()
            .frames
            .recv_blocking()
            .unwrap();
        assert_eq!((frame.width, frame.height), (1282, 722));
        assert!(
            frame.bytes[..3]
                .iter()
                .zip(&image.bytes)
                .all(|(a, b)| a.abs_diff(*b) < 12)
        );
    }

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
            let t = n as u64 * 1000 / Rate::default().fps() as u64;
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
        let mut enc = Encoder::start(800, 460, Rate::default()).unwrap();
        for n in 0..240 {
            enc.push(&compose(&mut fx, n)).unwrap()
        }
        let rec = enc.finish().unwrap();
        if cfg!(feature = "visual-tests") {
            rec.save(Path::new(".local/previews/effects.mp4")).unwrap()
        }
        let mut child = Command::new(rec.ffmpeg())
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
    #[ignore = "embedded FFmpeg playback"]
    fn mp4_decodes_and_changes() {
        let mut encoder = Encoder::start(321, 181, Rate::default()).unwrap();
        for i in 0..30 {
            encoder
                .push(&crate::ui::sample::viewport(321, 181, i * 14).unwrap())
                .unwrap();
        }
        let rec = encoder.finish().unwrap();
        let temp = tempfile::tempdir().unwrap();
        let out = temp.path().join("合成录屏.mp4");
        rec.save(&out).unwrap();
        let decoded = Command::new(rec.ffmpeg())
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
