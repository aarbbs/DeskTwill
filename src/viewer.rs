//! Local image decoding and copy-only editing. The picker, folder browser and Windows
//! registration all use the same list. No decoding on GPUI's main thread.
mod containers;
mod geometry;
pub use geometry::Region;
pub mod edit;
mod system;
pub use system::decoder_extensions;
#[cfg(test)]
mod tests;
pub mod tiles;

use anyhow::{Context, Result, bail, ensure};
use image::{
    AnimationDecoder, DynamicImage, Frame, ImageDecoder, ImageFormat, ImageReader, Limits,
    codecs::{gif::GifDecoder, png::PngDecoder, webp::WebPDecoder},
};
use std::{
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

pub const EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "jfif", "jpe", "png", "apng", "gif", "webp", "bmp", "ico", "tif", "tiff", "svg",
    "avif", "heic", "heif", "jp2", "j2k", "psd", "tga", "dds", "hdr", "exr", "pbm", "pgm", "ppm",
    "pam", "pnm", "qoi", "ff", "jxr", "wdp", "hdp",
];

// Only advertise optional extensions reported by an installed Windows decoder.
pub const OPTIONAL: &[&str] = &[
    "jxl", "dng", "cr2", "cr3", "nef", "arw", "orf", "rw2", "raf", "pef", "srw",
];
const MIB: u64 = 1024 * 1024;
const FILE_LIMIT: u64 = 128 * MIB;
const PIXELS: u64 = 64_000_000;
const SIDE: u32 = 16384;
const ANIMATION_BYTES: u64 = 192 * MIB;
const MAX_FRAMES: usize = 512;
const MAX_ENTRIES: usize = 20_000;

pub fn extension(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    EXTENSIONS
        .iter()
        .chain(OPTIONAL)
        .copied()
        .find(|e| e.eq_ignore_ascii_case(ext))
}

#[derive(Clone)]
pub struct Picture {
    pub tiles: Option<Arc<tiles::Source>>,
    pub turns: u8,
    pub image: Arc<gpui::RenderImage>,
    pub width: u32,
    pub height: u32,
}

impl Picture {
    // Rotate the decoded BGRA buffers once, without re-reading the source or
    // copying the input frames. Preserve the original animation timing.
    pub fn clockwise(&self) -> Self {
        let frames = (0..self.image.frame_count())
            .map(|i| {
                let size = self.image.size(i);
                let frame = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(
                    i32::from(size.width) as u32,
                    i32::from(size.height) as u32,
                    self.image.as_bytes(i).unwrap(),
                )
                .expect("composited frame has full canvas dimensions");
                Frame::from_parts(image::imageops::rotate90(&frame), 0, 0, self.image.delay(i))
            })
            .collect::<Vec<_>>();
        Self {
            image: Arc::new(gpui::RenderImage::new(frames)),
            width: self.height,
            height: self.width,
            tiles: self.tiles.clone(),
            turns: (self.turns + 1) % 4,
        }
    }
}

// Codec extraction and font lookup are lazy and shared only while the viewer is open.
#[derive(Default)]
pub struct Decoder {
    tool: OnceLock<tempfile::TempDir>,
    fonts: OnceLock<resvg::usvg::FontdbResolver>,
}

fn dimensions((w, h): (u32, u32)) -> Result<()> {
    ensure!(
        w > 0 && h > 0 && w.max(h) <= SIDE && u64::from(w) * u64::from(h) <= PIXELS,
        "尺寸 {w} × {h} 不在可显示范围内。请将单边缩至 {SIDE} 像素以内，总像素不超过 6400 万。"
    );
    Ok(())
}

fn limits() -> Limits {
    let mut l = Limits::default();
    l.max_image_width = Some(SIDE);
    l.max_image_height = Some(SIDE);
    l.max_alloc = Some(512 * MIB);
    l
}

fn still(mut decoder: impl ImageDecoder) -> Result<Vec<Frame>> {
    dimensions(decoder.dimensions())?;
    ensure!(
        decoder.total_bytes() <= 512 * MIB,
        "解码数据超过 512 MiB，请降低色深或分辨率。"
    );
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(vec![Frame::new(image.into_rgba8())])
}

fn animation<'a>(decoder: impl AnimationDecoder<'a>) -> Result<Vec<Frame>> {
    let mut frames = Vec::new();
    let mut bytes = 0u64;
    for frame in decoder.into_frames() {
        let frame = frame?;
        dimensions(frame.buffer().dimensions())?;
        bytes += frame.buffer().len() as u64;
        ensure!(
            frames.len() < MAX_FRAMES && (frames.is_empty() || bytes <= ANIMATION_BYTES),
            "动图超过 512 帧或解码后超过 192 MiB，请减少帧数或分辨率。"
        );
        frames.push(frame);
    }
    Ok(frames)
}

fn raster(bytes: &[u8], ext: &str) -> Result<Vec<Frame>> {
    let input = Cursor::new(bytes);
    let format = image::guess_format(bytes)
        .ok()
        .or_else(|| ImageFormat::from_extension(ext))
        .context("无法识别图片格式，请检查文件是否完整。")?;
    match format {
        ImageFormat::Gif => {
            let mut decoder = GifDecoder::new(input)?;
            dimensions(decoder.dimensions())?;
            decoder.set_limits(limits())?;
            animation(decoder)
        }
        ImageFormat::WebP => {
            let mut decoder = WebPDecoder::new(input)?;
            dimensions(decoder.dimensions())?;
            if decoder.has_animation() {
                decoder.set_background_color(image::Rgba([0; 4]))?;
                animation(decoder)
            } else {
                still(decoder)
            }
        }
        ImageFormat::Png => {
            let decoder = PngDecoder::with_limits(input, limits())?;
            dimensions(decoder.dimensions())?;
            if decoder.is_apng()? {
                animation(decoder.apng()?)
            } else {
                still(decoder)
            }
        }
        _ => {
            let mut reader = ImageReader::with_format(input, format);
            reader.limits(limits());
            still(reader.into_decoder()?)
        }
    }
}

impl Decoder {
    #[cfg(test)]
    pub fn open(&self, path: &Path) -> Result<Picture> {
        self.load(path, None)
    }

    pub fn load(&self, path: &Path, progress: Option<tiles::Progress>) -> Result<Picture> {
        let ext = extension(path).context("不支持此文件扩展名，请选择图片。")?;
        let meta = path
            .metadata()
            .context("无法读取文件，请确认文件存在且有权限。")?;
        ensure!(meta.is_file(), "请选择图片文件。");
        let max = if ext == "svg" { 8 * MIB } else { FILE_LIMIT };
        let check = |len| -> Result<()> {
            ensure!(len <= max, "文件超过 {} MiB，请选择较小的图片。", max / MIB);
            Ok(())
        };
        if matches!(
            ext,
            "jpg" | "jpeg" | "jpe" | "jfif" | "bmp" | "tiff" | "tif" | "png"
        ) {
            ensure!(
                meta.len() <= tiles::MAX_FILE,
                "大图文件超过 1 GiB，请先缩小文件。"
            );
            if let Some(pic) = tiles::try_open(path, progress)? {
                return Ok(pic);
            }
        }
        check(meta.len())?;
        let mut frames = if matches!(ext, "psd" | "jp2" | "j2k") {
            self.container(path, if ext == "psd" { "psd_pipe" } else { "j2k_pipe" })?
        } else {
            let mut bytes = Vec::with_capacity(meta.len() as usize);
            fs::File::open(path)?
                .take(max + 1)
                .read_to_end(&mut bytes)?;
            check(bytes.len() as u64)?;
            match ext {
                "svg" => self.svg(&bytes)?,
                "heic" | "heif" | "avif" => {
                    match system::decode(&bytes) {
                        Ok(frames) => frames,
                        Err(e) if e.downcast_ref::<windows::core::Error>().is_none() => {
                            return Err(e);
                        }
                        Err(_) => {
                            // Older FFmpeg paths can expose just the first tile as stream 0.
                            // Never present a tile as the complete photograph.
                            ensure!(
                                !bytes.windows(4).any(|w| w == b"grid"),
                                "此分块图片需要 Windows HEIF 和 HEVC 图像解码支持。"
                            );
                            drop(bytes);
                            self.container(path, "mov")?
                        }
                    }
                }
                "jxr" | "hdp" | "wdp" => system::decode(&bytes)?,
                _ if OPTIONAL.contains(&ext) => system::decode(&bytes).with_context(|| {
                    format!("无法读取 {ext}，请检查文件与 Windows 图像编解码器。")
                })?,
                _ => raster(&bytes, ext)?,
            }
        };
        let (width, height) = frames
            .first()
            .context("图片没有可显示的画面。")?
            .buffer()
            .dimensions();
        // GPUI takes straight BGRA, including the frames of animated images.
        for frame in &mut frames {
            ensure!(
                frame.buffer().dimensions() == (width, height),
                "动图帧尺寸不一致。"
            );
            for pixel in frame.buffer_mut().as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
        }
        Ok(Picture {
            tiles: None,
            turns: 0,
            image: Arc::new(gpui::RenderImage::new(frames)),
            width,
            height,
        })
    }

    fn svg(&self, bytes: &[u8]) -> Result<Vec<Frame>> {
        use resvg::{tiny_skia, usvg};
        let text = std::str::from_utf8(bytes).context("请使用 UTF-8 编码的 SVG。")?;
        let skipped = std::sync::atomic::AtomicBool::new(false);
        let mut opts = usvg::Resolvers::default();
        // Never follow a file/URL, or recursively decode arbitrary images.
        opts.image_href.resolve_string = Box::new(|_, _, _| {
            skipped.store(true, std::sync::atomic::Ordering::Relaxed);
            None
        });
        opts.image_href.resolve_data = Box::new(|_, _, _, _| {
            skipped.store(true, std::sync::atomic::Ordering::Relaxed);
            None
        });
        if text.contains("<text") {
            opts.font = self.fonts.get_or_init(usvg::FontdbResolver::system);
        }
        let tree = usvg::Tree::from_str(text, &usvg::Options::default(), &opts)
            .context("SVG 解析失败，请检查文件。")?;
        ensure!(
            !skipped.load(std::sync::atomic::Ordering::Relaxed),
            "此 SVG 引用了外部或内嵌图片，请先导出为 PNG。"
        );
        let size = tree.size().to_int_size();
        let (w, h) = (size.width(), size.height());
        dimensions((w, h))?;
        let mut map = tiny_skia::Pixmap::new(w, h).context("无法分配 SVG 画布。")?;
        resvg::render(&tree, tiny_skia::Transform::identity(), &mut map.as_mut());
        let pixels = image::RgbaImage::from_fn(w, h, |x, y| {
            let c = map.pixels()[(y * w + x) as usize].demultiply();
            image::Rgba([c.red(), c.green(), c.blue(), c.alpha()])
        });
        Ok(vec![Frame::new(pixels)])
    }
}

// Defer sibling discovery until the first request to change images.
pub fn siblings(path: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for (i, entry) in fs::read_dir(path.parent().context("无法定位文件夹。")?)?.enumerate()
    {
        if i >= MAX_ENTRIES {
            bail!("文件夹超过 20000 项，请用「打开图片」直接选择。");
        }
        let entry = entry?;
        if extension(Path::new(&entry.file_name())).is_some() && entry.file_type()?.is_file() {
            paths.push(entry.path());
        }
    }
    paths.sort_by_cached_key(|p| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase()
    });
    Ok(paths)
}
