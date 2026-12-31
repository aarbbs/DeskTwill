//! Edits are parameters relative to the loaded picture, never a stack of bitmaps.
use super::{PIXELS, Picture, Region, SIDE, geometry::Transform, tiles};
use anyhow::{Context, Result, ensure};
use image::{Frame, RgbaImage, imageops};
use rayon::prelude::*;
use std::{
    io::{BufWriter, Write},
    path::Path,
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Edits {
    size: (u32, u32),
    transform: Transform,
    pub crop: Region,
    // Brightness, contrast and saturation, each in -100..=100.
    pub levels: [i16; 3],
}

impl Edits {
    pub fn new(pic: &Picture) -> Self {
        Self {
            size: (pic.width, pic.height),
            transform: Transform::default(),
            crop: Region {
                x: 0,
                y: 0,
                w: pic.width,
                h: pic.height,
            },
            levels: [0; 3],
        }
    }

    pub fn size(self) -> (u32, u32) {
        self.transform.size(self.size)
    }

    pub fn rotate(&mut self) {
        let r = self.crop;
        self.crop = Region {
            x: self.size().1 - r.y - r.h,
            y: r.x,
            w: r.h,
            h: r.w,
        };
        self.transform.turns = (self.transform.turns + 1) % 4;
    }

    pub fn flip(&mut self, vertical: bool) {
        let (w, h) = self.size();
        if vertical {
            self.crop.y = h - self.crop.y - self.crop.h;
        } else {
            self.crop.x = w - self.crop.x - self.crop.w;
        }
        self.transform.mirror = !self.transform.mirror;
        self.transform.turns = (if vertical { 6 } else { 4 } - self.transform.turns) % 4;
    }

    pub fn centered(self, ratio: Option<(u32, u32)>) -> Region {
        let (w, h) = self.size();
        let (a, b) = ratio.unwrap_or((w, h));
        let cw = w.min((h * a / b).max(1));
        let ch = h.min((w * b / a).max(1));
        Region {
            x: (w - cw) / 2,
            y: (h - ch) / 2,
            w: cw,
            h: ch,
        }
    }

    pub fn within_limits(self) -> bool {
        let r = self.crop;
        r.w > 0
            && r.h > 0
            && r.w.max(r.h) <= tiles::MAX_SIDE
            && u64::from(r.w) * u64::from(r.h) <= tiles::MAX_PIXELS
    }

    // Crop is drawn on top of the preview, so dragging never processes pixels.
    pub fn same_preview(self, other: Self) -> bool {
        self.transform == other.transform && self.levels == other.levels
    }

    fn render(self, pixels: RgbaImage, export: bool) -> RgbaImage {
        let mut pixels = self.transform.apply(pixels);
        let [brightness, contrast, saturation] = self.levels.map(|n| f32::from(n) / 100.);
        if export || self.levels != [0; 3] {
            pixels.as_mut().par_chunks_mut(64 * 1024).for_each(|block| {
                for [b, g, r, _] in block.as_chunks_mut::<4>().0 {
                    if self.levels != [0; 3] {
                        let gray = 0.2126 * *r as f32 + 0.7152 * *g as f32 + 0.0722 * *b as f32;
                        let adjust = |c: u8| {
                            let value = c as f32 + (c as f32 - gray) * saturation;
                            ((value - 127.5) * (1. + contrast) + 127.5 + brightness * 255.).round()
                                as u8
                        };
                        *b = adjust(*b);
                        *g = adjust(*g);
                        *r = adjust(*r);
                    }
                    if export {
                        std::mem::swap(b, r);
                    }
                }
            });
        }
        pixels
    }

    fn export(self, pic: &Picture) -> Result<RgbaImage> {
        ensure!(pic.image.frame_count() == 1, "动图仅支持查看。");
        ensure!(
            self.within_limits(),
            "请将选区缩至单边 65535 像素、总计 7.68 亿像素以内。"
        );
        let (w, h) = self.size();
        ensure!(
            self.size == (pic.width, pic.height)
                && self.crop.x <= w.saturating_sub(self.crop.w)
                && self.crop.w <= w
                && self.crop.y <= h.saturating_sub(self.crop.h)
                && self.crop.h <= h,
            "选区超出原图范围。"
        );
        let r = self.transform.inverse(self.crop, self.size);
        let pixels = if let Some(source) = &pic.tiles {
            source.crop(r, pic.turns)?
        } else {
            let frame = frame(pic);
            let mut pixels = RgbaImage::new(r.w, r.h);
            let stride = frame.width() as usize * 4;
            for (i, row) in pixels
                .as_mut()
                .chunks_exact_mut(r.w as usize * 4)
                .enumerate()
            {
                let start = (r.y as usize + i) * stride + r.x as usize * 4;
                row.copy_from_slice(&frame.as_raw()[start..start + row.len()]);
            }
            pixels
        };
        Ok(self.render(pixels, true))
    }

    // Only the output band is resident. Inverting each band separately also
    // handles a rotated crop (a vertical strip in the original decoder).
    fn write_png(self, pic: &Picture, out: impl Write) -> Result<()> {
        let r = self.crop;
        ensure!(self.within_limits(), "PNG 超出大图尺寸上限。");
        let mut encoder = png::Encoder::new(out, r.w, r.h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        let mut stream = writer.stream_writer_with_size(128 * 1024)?;
        let rows = (4 * 1024 * 1024 / r.w).min(r.h);
        for y in (0..r.h).step_by(rows as usize) {
            let crop = Region {
                y: r.y + y,
                h: rows.min(r.h - y),
                ..r
            };
            let pixels = Self { crop, ..self }.export(pic)?;
            stream.write_all(pixels.as_raw())?;
        }
        stream.finish()?;
        writer.finish()?;
        Ok(())
    }

    pub fn save_copy(self, pic: &Picture, path: &Path) -> Result<()> {
        self.save_as(pic, path, Format::Png)
    }

    pub fn save_as(self, pic: &Picture, path: &Path, format: Format) -> Result<()> {
        ensure!(
            format.matches(path),
            "文件名应以 .{} 结尾。",
            format.extension()
        );
        ensure!(!path.try_exists()?, "文件已存在，请为副本换个名字。");
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("无效的保存位置。")?)
            .context("无法创建副本，请选择可写的文件夹。")?;
        let mut out = BufWriter::new(tmp.as_file_mut());
        if format == Format::Png {
            self.write_png(pic, &mut out)?;
        } else {
            let (w, h) = (self.crop.w, self.crop.h);
            let side = if format == Format::Webp { 16383 } else { SIDE };
            ensure!(
                w.max(h) <= side && u64::from(w) * u64::from(h) <= PIXELS,
                "{} 单边最多 {side} 像素，总计 6400 万像素。请选择 PNG 或先裁剪。",
                format.name()
            );
            let mut pixels = self.export(pic)?;
            if format == Format::Jpeg {
                // JPEG has no alpha channel. Composite straight RGBA onto white in place.
                let buf: &mut [u8] = pixels.as_mut();
                for i in 0..(w * h) as usize {
                    let alpha = u16::from(buf[i * 4 + 3]);
                    for j in 0..3 {
                        let c = u16::from(buf[i * 4 + j]);
                        buf[3 * i + j] = (255 - ((255 - c) * alpha + 127) / 255) as u8;
                    }
                }
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92).encode(
                    &buf[..(w * h * 3) as usize],
                    w,
                    h,
                    image::ExtendedColorType::Rgb8,
                )?;
            } else {
                pixels.write_to(
                    &mut out,
                    if format == Format::Webp {
                        image::ImageFormat::WebP
                    } else {
                        image::ImageFormat::Bmp
                    },
                )?;
            }
        }
        out.flush()?;
        drop(out);
        tmp.persist_noclobber(path)
            .context("无法保存副本，请检查文件名或另选位置。")?;
        Ok(())
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Png,
    Jpeg,
    Webp,
    Bmp,
}

impl Format {
    pub const ALL: [Self; 4] = [Self::Png, Self::Jpeg, Self::Webp, Self::Bmp];

    pub fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Webp => "WebP",
            Self::Bmp => "BMP",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Bmp => "bmp",
        }
    }

    pub fn matches(self, path: &Path) -> bool {
        let ext = super::extension(path);
        ext == Some(self.extension())
            || self == Self::Jpeg && matches!(ext, Some("jpeg" | "jpe" | "jfif"))
    }
}

fn frame(pic: &Picture) -> image::ImageBuffer<image::Rgba<u8>, &[u8]> {
    let size = pic.image.size(0);
    image::ImageBuffer::from_raw(
        size.width.0 as u32,
        size.height.0 as u32,
        pic.image.as_bytes(0).unwrap(),
    )
    .expect("full BGRA frame")
}

pub struct Preview(RgbaImage);
impl Preview {
    pub fn new(pic: &Picture) -> Self {
        let src = frame(pic);
        let (w, h) = src.dimensions();
        let longest = w.max(h);
        Self(if longest > 1600 {
            imageops::thumbnail(
                &src,
                (w * 1600 / longest).max(1),
                (h * 1600 / longest).max(1),
            )
        } else {
            RgbaImage::from_raw(w, h, src.as_raw().to_vec()).unwrap()
        })
    }

    pub fn render(&self, edits: Edits) -> Arc<gpui::RenderImage> {
        Arc::new(gpui::RenderImage::new(vec![Frame::new(
            edits.render(self.0.clone(), false),
        )]))
    }
}

#[cfg(all(test, feature = "visual-tests"))]
pub(crate) fn check_large_export(path: &Path) -> Result<()> {
    let pic = super::Decoder::default().open(path)?;
    if (pic.width, pic.height) != (21600, 10800) {
        return Ok(());
    }
    let mut edits = Edits::new(&pic);
    edits.crop = edits.centered(Some((16, 9)));
    let dir = tempfile::tempdir()?;
    let dest = dir.path().join("earth-16-9.png");
    let start = std::time::Instant::now();
    edits.save_copy(&pic, &dest)?;
    let elapsed = start.elapsed();
    assert_eq!(image::image_dimensions(&dest)?, (19200, 10800));
    // Compare every decoded scanline against differently sized source windows.
    let mut reader =
        png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&dest)?)).read_info()?;
    for y in (0..10800).step_by(180) {
        let band = Edits {
            crop: Region {
                x: 1200,
                y,
                w: 19200,
                h: 180,
            },
            ..edits
        }
        .export(&pic)?;
        for row in band.as_raw().as_chunks::<{ 19200 * 4 }>().0 {
            assert!(
                reader.next_row()?.unwrap().data() == row,
                "export mismatch near row {y}"
            );
        }
    }
    assert!(reader.next_row()?.is_none());
    println!(
        "EXPORT 19200x10800 save_ms={} bytes={} all 207360000 RGBA pixels matched",
        elapsed.as_millis(),
        dest.metadata()?.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests;
