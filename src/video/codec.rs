//! The tool and its license live only as long as the recording. Use an absolute
//! path in a fresh directory for every command, including review and export.
use super::*;

pub(super) fn unpack(dir: &Path) -> Result<PathBuf> {
    let exe = dir.join("ffmpeg.exe");
    for (path, compressed) in [
        (
            &exe,
            &include_bytes!(concat!(env!("OUT_DIR"), "/ffmpeg.deflate"))[..],
        ),
        (
            &dir.join("FFmpeg-LICENSE.txt"),
            &include_bytes!(concat!(env!("OUT_DIR"), "/license.deflate"))[..],
        ),
    ] {
        let mut output = File::create_new(path)?;
        let mut decoder = flate2::read::DeflateDecoder::new(compressed);
        std::io::copy(&mut decoder, &mut output)?;
    }
    Ok(exe)
}

const SOFTWARE: &[&str] = &[
    "-c:v",
    "libx264",
    "-preset",
    "ultrafast",
    "-crf",
    "19",
    "-pix_fmt",
    "yuv420p",
];
const HARDWARE: [&[&str]; 3] = [
    &[
        "-c:v",
        "h264_nvenc",
        "-preset",
        "p4",
        "-tune",
        "hq",
        "-rc",
        "vbr",
        "-cq",
        "19",
        "-b:v",
        "0",
        "-pix_fmt",
        "bgra",
    ],
    &[
        "-c:v",
        "h264_qsv",
        "-preset",
        "veryfast",
        "-global_quality",
        "19",
        "-pix_fmt",
        "nv12",
    ],
    &[
        "-c:v", "h264_amf", "-quality", "balanced", "-rc", "cqp", "-qp_i", "18", "-qp_p", "20",
        "-pix_fmt", "nv12",
    ],
];

pub(super) fn choose(tool: &Path, w: u32, h: u32, rate: Rate) -> &'static [&'static str] {
    // Avoid paying for a hardware session on small crops. Test the selected
    // dimensions before the clock or mic starts. Compiled-in support alone
    // says nothing about drivers, resolution limits or free sessions.
    if w * h >= 1280 * 720 {
        let source = format!(
            "color=s={}x{}:r={},format=bgra",
            w.next_multiple_of(2),
            h.next_multiple_of(2),
            rate.fps()
        );
        for codec in HARDWARE {
            let mut cmd = Command::new(tool);
            cmd.args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                &source,
                "-frames:v",
                "1",
            ])
            .args(codec)
            .args(["-f", "null", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000);
            if probe(&mut cmd) {
                return codec;
            }
        }
    }
    SOFTWARE
}

fn probe(cmd: &mut Command) -> bool {
    use std::time::{Duration, Instant};
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(2) {
        match child.try_wait() {
            Ok(Some(status)) => return status.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}
