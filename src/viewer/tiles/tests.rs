use super::*;
use image::{Rgba, imageops};

fn sample(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| {
        Rgba([
            (x * 17) as u8,
            (y * 41) as u8,
            (x + y * 79) as u8,
            (x ^ y) as u8,
        ])
    })
}

#[test]
fn exif_and_user_turns_preserve_crop_coordinates() {
    let original = sample(83, 57);
    for tag in 1..=8 {
        let orientation = Orientation::from_exif(tag).unwrap();
        let mut expected = DynamicImage::ImageRgba8(original.clone());
        expected.apply_orientation(orientation);
        let mut transform = Transform::from_exif(orientation);
        for _ in 0..4 {
            assert_eq!(
                transform.apply(original.clone()),
                *expected.as_rgba8().unwrap()
            );
            let r = transform.inverse(
                Region {
                    x: 4,
                    y: 9,
                    w: 21,
                    h: 17,
                },
                original.dimensions(),
            );
            let pixels = imageops::crop_imm(&original, r.x, r.y, r.w, r.h).to_image();
            assert_eq!(
                transform.apply(pixels),
                expected.crop_imm(4, 9, 21, 17).into_rgba8()
            );
            expected = expected.rotate90();
            transform.turns = (transform.turns + 1) % 4;
        }
    }
}

#[test]
fn png_crosses_strip_tile_and_odd_image_edges() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("跨块.png");
    let mut original = sample(8213, 103);
    // Mix identical rows and noisy strips in a single file.
    for y in 32..64 {
        for x in 0..8213 {
            original.put_pixel(x, y, Rgba([x as u8, 90, 192, 133]));
        }
    }
    original.save(&path)?;
    let decoder = Decoder::default();
    let picture = decoder.open(&path)?;
    assert!(picture.tiles.is_some());
    assert_eq!(picture.image.size(0).width.0, 2054);
    let rotated = picture.clockwise();
    assert_eq!((rotated.width, rotated.height), (103, 8213));
    for (rotation, full) in [(0, original.clone()), (1, imageops::rotate90(&original))] {
        for i in [0, 1, 15, 16] {
            let (x, y) = if rotation == 0 { (i, 0) } else { (0, i) };
            let (send, recv) = bounded(1);
            picture
                .tiles
                .as_ref()
                .unwrap()
                .requests
                .send_blocking(Request::Tiles {
                    keys: vec![Key { x, y, step: 1 }],
                    turns: rotation,
                    reply: send,
                })
                .unwrap();
            let tile = recv.recv_blocking()??.pop().unwrap().1;
            let (l, t) = ((x * EDGE).saturating_sub(1), (y * EDGE).saturating_sub(1));
            let (w, h) = (
                full.width().min(x * EDGE + EDGE + 1) - l,
                full.height().min(y * EDGE + EDGE + 1) - t,
            );
            let mut expected = imageops::crop_imm(&full, l, t, w, h).to_image();
            for p in expected.pixels_mut() {
                p.0.swap(0, 2);
            }
            assert_eq!(
                (tile.size(0).width.0, tile.size(0).height.0),
                (w as i32, h as i32)
            );
            assert!(tile.as_bytes(0).unwrap() == expected.as_raw());
        }
    }
    let (tx, rx) = bounded(1);
    drop(rx);
    assert!(decoder.load(&path, Some(tx)).is_err());
    Ok(())
}

#[test]
fn native_formats_use_smaller_preview_and_read_exact_edges() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for ext in ["jpg", "bmp", "tiff"] {
        let path = dir.path().join(format!("照片 大图.{ext}"));
        let sample = image::RgbImage::from_pixel(8201, 97, image::Rgb([190, 132, 41]));
        sample.save(&path)?;
        let pic = Decoder::default().open(&path)?;
        assert!(pic.tiles.is_some(), "{ext}");
        assert_eq!(pic.image.size(0).width.0, 2051);
        for key in [
            Key {
                x: 16,
                y: 0,
                step: 1,
            },
            Key {
                x: 1,
                y: 0,
                step: 2,
            },
            Key {
                x: 0,
                y: 0,
                step: 1,
            },
        ] {
            let (reply, rx) = bounded(1);
            pic.tiles
                .as_ref()
                .unwrap()
                .requests
                .send_blocking(Request::Tiles {
                    keys: vec![key],
                    turns: 0,
                    reply,
                })
                .unwrap();
            let tile = rx.recv_blocking()??.pop().unwrap().1;
            let bytes = tile.as_bytes(0).unwrap();
            assert!(
                bytes[0].abs_diff(41) <= 3 && bytes[2].abs_diff(190) <= 3,
                "{ext}"
            );
            if key.x == 16 {
                assert_eq!(tile.size(0).width.0, 42);
            }
        }
    }
    Ok(())
}

#[test]
fn limits_bound_preview_and_reject_oversized_headers() {
    assert_eq!(overview((4000, 4000)).unwrap(), None);
    assert!(overview((32000, 18000)).unwrap().is_some());
    assert!(overview((65536, 1)).is_err());
    assert!(overview((40000, 20000)).is_err());
    assert!(overview((0, 1)).is_err());
}
