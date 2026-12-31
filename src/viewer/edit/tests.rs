use super::*;
use crate::viewer::Decoder;

fn sample(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| {
        image::Rgba([x as u8, y as u8, (x + y) as u8, (x * 7 + y * 23) as u8])
    })
}

#[test]
fn cropped_pixels_follow_all_rotations_and_reflections() -> Result<()> {
    let dir = tempfile::tempdir()?;
    for width in [57, 8211] {
        let path = dir.path().join("原图.png");
        let image = sample(width, 35);
        image.save(&path)?;
        let pic = Decoder::default().open(&path)?;
        assert_eq!(pic.tiles.is_some(), width > 8192);
        let pic = pic.clockwise();
        let mut edits = Edits::new(&pic);
        edits.crop = Region {
            x: 5,
            y: 9,
            w: 23,
            h: width - 11,
        };
        let mut expected =
            imageops::crop_imm(&imageops::rotate90(&image), 5, 9, 23, width - 11).to_image();
        for _ in 0..4 {
            assert_eq!(edits.export(&pic)?, expected);
            for vertical in [false, true] {
                edits.flip(vertical);
                let flipped = if vertical {
                    imageops::flip_vertical(&expected)
                } else {
                    imageops::flip_horizontal(&expected)
                };
                assert_eq!(edits.export(&pic)?, flipped);
                edits.flip(vertical);
            }
            edits.rotate();
            expected = imageops::rotate90(&expected);
        }
    }
    Ok(())
}

#[test]
fn copy_preserves_alpha_refuses_overwrites_and_matches_preview() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("图 片.png");
    let out = dir.path().join("副本.PNG");
    let image = sample(29, 18);
    image.save(&path)?;
    let pic = Decoder::default().open(&path)?;
    let mut edits = Edits::new(&pic);
    edits.levels = [10, 15, -100];
    assert!(edits.save_copy(&pic, &path).is_err());
    assert!(edits.save_copy(&pic, &out.with_extension("jpg")).is_err());
    edits.save_copy(&pic, &out)?;
    let saved = image::open(&out)?.to_rgba8();
    assert_eq!(saved, edits.export(&pic)?);
    assert_eq!(
        saved.as_raw().as_slice(),
        Preview::new(&pic).render(edits).as_bytes(0).unwrap()
    );
    for (p, q) in saved.pixels().zip(image.pixels()) {
        assert_eq!(p[0], p[1]);
        assert_eq!(p[1], p[2]);
        assert_eq!(p[3], q[3]);
    }
    edits.levels = [100, 0, 0];
    assert!(edits.save_copy(&pic, &out).is_err());
    assert_eq!(image::open(&out)?.to_rgba8(), saved);
    assert_eq!(image::open(&path)?.to_rgba8(), image);
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 2);
    Ok(())
}

#[test]
fn limits_are_for_the_output_selection() -> Result<()> {
    let mut edits = Edits {
        size: (50000, 10000),
        transform: Default::default(),
        crop: Region {
            x: 0,
            y: 0,
            w: 50000,
            h: 10000,
        },
        levels: [0; 3],
    };
    assert!(edits.within_limits());
    edits.crop = edits.centered(Some((1, 1)));
    assert_eq!(edits.crop.x, 20000);
    assert!(edits.within_limits());
    edits.crop.w = 65536;
    assert!(!edits.within_limits());
    edits.crop.w = 32000;
    edits.crop.h = 24000;
    assert!(edits.within_limits());
    edits.crop.h += 1;
    assert!(!edits.within_limits());
    Ok(())
}

#[test]
fn conversions_encode_real_files_and_composite_jpeg_on_white() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let src = dir.path().join("源.png");
    let mut image = RgbaImage::from_pixel(40, 16, image::Rgba([255, 0, 0, 0]));
    for y in 0..16 {
        for x in 20..40 {
            image.put_pixel(x, y, image::Rgba([0, 0, 255, 128]));
        }
    }
    image.save(&src)?;
    let pic = Decoder::default().open(&src)?;
    for f in Format::ALL {
        let path = dir.path().join("副本").with_extension(f.extension());
        let edits = Edits::new(&pic);
        edits.save_as(&pic, &path, f)?;
        assert!(edits.save_as(&pic, &path, f).is_err());
        assert_eq!(
            image::guess_format(&std::fs::read(&path)?)?,
            image::ImageFormat::from_extension(f.extension()).unwrap()
        );
        let saved = image::open(&path)?.to_rgba8();
        assert_eq!(saved.dimensions(), image.dimensions());
        if f == Format::Jpeg {
            assert!(saved.get_pixel(1, 1).0.into_iter().all(|c| c >= 250));
            let [r, g, b, _] = saved.get_pixel(38, 8).0;
            assert!((123..=131).contains(&r) && (123..=131).contains(&g) && b >= 250);
        } else {
            assert_eq!(saved.get_pixel(38, 8), image.get_pixel(38, 8));
            assert_eq!(saved.get_pixel(1, 1)[3], 0);
        }
    }
    Ok(())
}

#[test]
fn wide_rotated_png_crosses_output_bands_without_seams() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("原图.png");
    let image = sample(19200, 237);
    image.save(&path)?;
    let pic = Decoder::default().open(&path)?;
    let mut edits = Edits::new(&pic);
    edits.crop = Region {
        x: 6,
        y: 3,
        w: 19190,
        h: 232,
    };
    edits.rotate();
    edits.flip(false);
    edits.levels = [-4, 3, 2];
    let dest = dir.path().join("副本.png");
    edits.save_copy(&pic, &dest)?;
    assert_eq!(image::open(dest)?.to_rgba8(), edits.export(&pic)?);
    Ok(())
}
