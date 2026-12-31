use super::*;
use image::{RgbImage, Rgba, RgbaImage};
use std::{os::windows::process::CommandExt, process::Command, time::Instant};

#[test]
fn opens_common_formats_and_preserves_alpha_and_files() -> Result<()> {
    let root = tempfile::tempdir()?;
    let decoder = Decoder::default();
    let sample = RgbImage::from_pixel(16, 8, image::Rgb([245, 40, 13]));
    for ext in ["jpg", "png", "bmp", "tiff", "webp", "tga", "qoi", "ppm"] {
        let path = root.path().join(format!("图 片.{ext}"));
        sample.save(&path)?;
        let original = fs::read(&path)?;
        let pic = decoder.open(&path).with_context(|| ext)?;
        assert_eq!((pic.width, pic.height, pic.image.frame_count()), (16, 8, 1));
        assert_eq!(fs::read(&path)?, original);
    }
    let path = root.path().join("透明.PNG");
    RgbaImage::from_pixel(3, 4, Rgba([52, 80, 230, 97])).save(&path)?;
    let pic = decoder.open(&path)?;
    assert_eq!(&pic.image.as_bytes(0).unwrap()[..4], &[230, 80, 52, 97]);
    let ico = root.path().join("mark.ico");
    fs::write(&ico, include_bytes!("../../assets/desktwill.ico"))?;
    assert_eq!(decoder.open(&ico)?.width, 256);
    assert!(decoder.tool.get().is_none());
    Ok(())
}

#[test]
fn animation_frames_and_delays_are_preserved_and_limits_are_explicit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("动画.GIF");
    for n in [2, MAX_FRAMES + 1] {
        let mut enc = image::codecs::gif::GifEncoder::new(fs::File::create(&path)?);
        for i in 0..n {
            enc.encode_frame(Frame::from_parts(
                RgbaImage::from_pixel(3, 2, Rgba([i as u8, 50, 105, 255])),
                0,
                0,
                image::Delay::from_numer_denom_ms(120, 1),
            ))?;
        }
        drop(enc);
        let pic = Decoder::default().open(&path);
        if n == 2 {
            let pic = pic?;
            assert_eq!(pic.image.frame_count(), 2);
            let turned = pic.clockwise();
            assert_eq!(
                (turned.width, turned.height, turned.image.frame_count()),
                (2, 3, 2)
            );
            assert_eq!(turned.image.delay(1), pic.image.delay(1));
            assert_eq!(
                std::time::Duration::from(pic.image.delay(1)).as_millis(),
                120
            );
        } else {
            assert!(pic.err().unwrap().to_string().contains("512"));
        }
    }
    Ok(())
}

#[test]
fn svg_and_file_limits_and_folder_filter() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("1.svg");
    let decoder = Decoder::default();
    fs::write(&path, include_bytes!("../../assets/mark.svg"))?;
    assert_eq!(decoder.open(&path)?.width, 128);
    for bad in [
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="9000" height="9000"/>"#,
        r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="file:///missing.png" width="10" height="10"/></svg>"#,
    ] {
        fs::write(&path, bad)?;
        assert!(decoder.open(&path).is_err());
    }
    assert!(dimensions((SIDE + 1, 1)).is_err());
    assert!(dimensions((8000, 8000)).is_ok());
    let other = dir.path().join("2.png");
    fs::File::create(&other)?.set_len(FILE_LIMIT + 1)?;
    assert!(
        decoder
            .open(&other)
            .err()
            .unwrap()
            .to_string()
            .contains("128 MiB")
    );
    fs::write(&other, b"broken")?;
    assert!(decoder.open(&other).is_err());
    fs::create_dir(dir.path().join("subdir.jpg"))?;
    fs::write(dir.path().join("ignore.txt"), b"")?;
    assert_eq!(siblings(&path)?, vec![path, other]);
    Ok(())
}

#[test]
fn bundled_codecs_and_animated_web_formats() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let tool = crate::video::unpack_ffmpeg(dir.path())?;
    let decoder = Decoder::default();
    for (ext, codec, frames) in [
        ("avif", "libaom-av1", 1),
        ("jp2", "jpeg2000", 1),
        ("apng", "apng", 2),
        ("webp", "libwebp_anim", 2),
    ] {
        let path = dir.path().join(format!("测试 文件.{ext}"));
        let status = Command::new(&tool)
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=96x64:rate=2",
                "-frames:v",
                &frames.to_string(),
                "-threads",
                "2",
                "-c:v",
                codec,
            ])
            .arg(&path)
            .creation_flags(0x08000000)
            .status()?;
        ensure!(status.success(), "failed to create {ext}");
        let pic = decoder.open(&path).with_context(|| ext)?;
        assert_eq!(
            (pic.width, pic.height, pic.image.frame_count()),
            (96, 64, frames),
            "{ext}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "run separately in the benchmark script"]
fn benchmark_viewer() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("large.png");
    let decoder = Decoder::default();
    for side in [2048, 8000] {
        RgbaImage::from_pixel(side, side, Rgba([30, 100, 200, 255])).save(&path)?;
        for run in 0..2 {
            let before = Instant::now();
            let pic = decoder.open(&path)?;
            println!(
                "VIEWER {side}x{side} run={run} us={} bytes={}",
                before.elapsed().as_micros(),
                pic.image.as_bytes(0).unwrap().len()
            );
            assert_eq!(pic.width, side);
        }
    }
    // Measure editing separately, after both cold/warm decode pairs.
    let pic = decoder.open(&path)?;
    let mut edits = edit::Edits::new(&pic);
    edits.levels = [5, 12, 30];
    let start = Instant::now();
    let base = edit::Preview::new(&pic);
    std::hint::black_box(base.render(edits));
    let cold = start.elapsed().as_micros();
    let mut samples = vec![];
    for value in -10..10 {
        edits.levels[0] = value;
        let start = Instant::now();
        std::hint::black_box(base.render(edits));
        samples.push(start.elapsed().as_micros());
    }
    samples.sort_unstable();
    edits.rotate();
    let start = Instant::now();
    let copy = dir.path().join("copy.png");
    edits.save_copy(&pic, &copy)?;
    let save = start.elapsed().as_micros();
    assert_eq!(image::image_dimensions(copy)?, (8000, 8000));
    println!(
        "EDIT 8000x8000 first_us={cold} warm_n=20 p50_us={} p95_us={} rotate_save_us={save}",
        samples[9], samples[18]
    );
    Ok(())
}
