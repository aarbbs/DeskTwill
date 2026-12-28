//! Windows OCR runs on the supplied crop only, using installed language packs.
use crate::frame::Bitmap;
use anyhow::{Context, Result, ensure};
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Security::Cryptography::CryptographicBuffer,
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

struct Runtime;
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() }
    }
}

#[cfg(test)]
mod benchmark;

#[derive(Clone, Copy, PartialEq, Default)]
pub enum Language {
    #[default]
    Auto,
    Chinese,
    English,
}
impl Language {
    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "自动 ⇄",
            Self::Chinese => "中文 ⇄",
            Self::English => "英文 ⇄",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Chinese,
            Self::Chinese => Self::English,
            Self::English => Self::Auto,
        }
    }
}
pub struct Reading {
    pub text: String,
    pub tag: String,
}
fn han(ch: char) -> bool {
    matches!(ch,'\u{3400}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'|'\u{20000}'..='\u{3134f}')
}
fn tight(a: char, b: char) -> bool {
    han(a) && han(b)
        || "，。？！：、；）】》”’%,.;:!?)]}".contains(b)
        || "（《【“‘([{".contains(a)
        || ("，。？！：、；）】》”’".contains(a) && han(b))
        || (han(a) && "（《【“‘".contains(b))
}
fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.trim().chars().peekable();
    while let Some(c) = chars.next() {
        if c == ' '
            && let (Some(a), Some(&b)) = (out.chars().next_back(), chars.peek())
            && tight(a, b)
        {
            continue;
        }
        out.push(c);
    }
    out
}
fn enhance(b: &Bitmap, max: u32) -> Result<Bitmap> {
    use image::{
        GrayImage,
        imageops::{self, FilterType},
    };
    ensure!(
        b.width > 0 && b.height > 0 && b.width.max(b.height) <= max,
        "选区过大，请将单边缩小到 {max} 像素以内再识别"
    );
    let mut hist = [0usize; 256];
    let mut grey = Vec::with_capacity(b.bytes.len() / 4);
    for &[blue, g, r, _] in b.bytes.as_chunks::<4>().0 {
        let y = (77 * r as u32 + 150 * g as u32 + 29 * blue as u32) >> 8;
        grey.push(y as u8);
        hist[y as usize] += 1;
    }
    let quantile = |n| {
        let mut acc = 0;
        hist.iter()
            .position(|v| {
                acc += v;
                acc > n
            })
            .unwrap_or(255) as i32
    };
    let lo = quantile(grey.len() / 1000);
    let hi = quantile(grey.len() - 1 - grey.len() / 1000);
    let inverse = quantile(grey.len() / 2) < (lo + hi) / 2;
    let range = (hi - lo).max(1);
    for y in &mut grey {
        let v = ((*y as i32 - lo) * 255 / range).clamp(0, 255) as u8;
        *y = if inverse { 255 - v } else { v };
    }
    let mut heights = Vec::new();
    let mut run = 0u32;
    for row in grey.chunks_exact(b.width as usize) {
        if row.iter().filter(|y| **y < 175).count() > 1 {
            run += 1;
        } else {
            if run >= 6 {
                heights.push(run);
            }
            run = 0;
        }
    }
    if run >= 6 {
        heights.push(run);
    }
    heights.sort_unstable();
    let glyph = heights.get(heights.len() / 2).copied().unwrap_or(16);
    if glyph >= 19 && range > 140 && !inverse {
        return Ok(b.clone());
    }
    let pad = 12.min((max - b.width.max(b.height)) / 2);
    let factor = match glyph {
        0..=13 => 4,
        14..=15 => 3,
        16..=25 => 2,
        _ => 1,
    }
    .min((max - 2 * pad) / b.width.max(b.height))
    .max(1);
    let raw = GrayImage::from_raw(b.width, b.height, grey).context("选区格式有误")?;
    let (w, h) = (b.width * factor, b.height * factor);
    let large = if factor == 1 {
        raw
    } else {
        imageops::resize(&raw, w, h, FilterType::CatmullRom)
    };
    let large = if factor >= 4 {
        imageops::unsharpen(&large, 1.6, 2)
    } else {
        large
    };
    let (width, height) = (w + 2 * pad, h + 2 * pad);
    let mut bytes = vec![255; (width * height * 4) as usize];
    for (x, y, p) in large.enumerate_pixels() {
        let idx = (((y + pad) * width + x + pad) * 4) as usize;
        bytes[idx..idx + 3].fill(p[0]);
    }
    Ok(Bitmap {
        width,
        height,
        bytes,
    })
}
struct Line {
    body: String,
    x: f32,
    top: f32,
    bottom: f32,
}
fn arrange(mut lines: Vec<Line>) -> String {
    lines.sort_by(|a, b| a.top.total_cmp(&b.top).then(a.x.total_cmp(&b.x)));
    let mut text = String::new();
    let mut last: Option<Line> = None;
    for line in lines {
        if let Some(prev) = last {
            if line.top < prev.bottom - (prev.bottom - prev.top) * 0.55 {
                text.push(' ');
            } else {
                text.push('\n');
                if line.top - prev.bottom
                    > (prev.bottom - prev.top).max(line.bottom - line.top) * 1.35
                {
                    text.push('\n');
                }
            }
        }
        text.push_str(&line.body);
        last = Some(line);
    }
    text
}
fn run(engine: &OcrEngine, b: &Bitmap) -> Result<String> {
    let data = CryptographicBuffer::CreateFromByteArray(&b.bytes)?;
    let image = SoftwareBitmap::CreateCopyFromBuffer(
        &data,
        BitmapPixelFormat::Bgra8,
        b.width as i32,
        b.height as i32,
    )?;
    let result = engine
        .RecognizeAsync(&image)?
        .join()
        .context("识别失败，请缩小选区再试")?;
    let mut lines = Vec::new();
    for line in result.Lines()? {
        let mut row = Line {
            body: clean(&line.Text()?.to_string()),
            x: f32::MAX,
            top: f32::MAX,
            bottom: 0.,
        };
        let mut end = None;
        let mut reconstructed = String::new();
        for word in line.Words()? {
            let r = word.BoundingRect()?;
            let token = word.Text()?.to_string();
            if let Some((right, prev_height)) = end
                && let (Some(a), Some(b)) =
                    (reconstructed.chars().next_back(), token.chars().next())
            {
                let gap = (r.X - right) / r.Height.max(prev_height).max(1.);
                if gap > 0.35 && han(a) && han(b) || (!tight(a, b) && gap > 0.21) {
                    reconstructed.push(' ');
                }
            }
            reconstructed.push_str(&token);
            end = Some((r.X + r.Width, r.Height));
            row.x = row.x.min(r.X);
            row.top = row.top.min(r.Y);
            row.bottom = row.bottom.max(r.Y + r.Height);
        }
        if !reconstructed.is_empty() {
            row.body = reconstructed;
        }
        if !row.body.is_empty() {
            lines.push(row);
        }
    }
    Ok(arrange(lines))
}
pub fn recognize(b: Bitmap, language: Language) -> Result<Reading> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.context("无法启动 Windows 文字识别")?;
    let _runtime = Runtime;
    let mut languages = OcrEngine::AvailableRecognizerLanguages()
        .context("无法获取本机 OCR 语言包")?
        .into_iter()
        .filter_map(|lang| Some((lang.LanguageTag().ok()?.to_string(), lang)))
        .filter(|(tag, _)| match language {
            Language::Auto => tag.starts_with("zh-") || tag.starts_with("en-"),
            Language::Chinese => tag.starts_with("zh-"),
            Language::English => tag.starts_with("en-"),
        })
        .collect::<Vec<_>>();
    languages.sort_by_key(|(tag, _)| {
        if tag.starts_with("zh-Hans") || tag == "zh-CN" {
            0
        } else if tag.starts_with("zh-") {
            1
        } else if tag == "en-US" {
            2
        } else {
            3
        }
    });
    ensure!(
        !languages.is_empty(),
        "请在 Windows 设置 → 语言和区域中安装{} OCR 语言包",
        if language == Language::Auto {
            "中文或英文"
        } else {
            if language == Language::Chinese {
                "中文"
            } else {
                "英文"
            }
        }
    );
    let enhanced = enhance(&b, OcrEngine::MaxImageDimension()?)?;
    let mut best = None;
    let mut tried = [false; 2];
    for (tag, lang) in languages {
        let en = tag.starts_with("en-");
        if std::mem::replace(&mut tried[en as usize], true) {
            continue;
        }
        let engine = OcrEngine::TryCreateFromLanguage(&lang)
            .context("无法创建识别引擎，请检查 OCR 语言包")?;
        let mut text = run(&engine, &enhanced)?;
        if text.trim().is_empty() {
            text = run(&engine, &b)?;
        }
        if text.trim().is_empty() {
            continue;
        }
        let count = text.chars().filter(|c| han(*c)).count();
        let contains_chinese = count >= 2
            || (count == 1 && text.chars().filter(char::is_ascii_alphanumeric).count() < 8);
        best = Some(Reading { text, tag });
        if contains_chinese || en || language != Language::Auto {
            break;
        }
    }
    let value = best.context("未找到文字，请框紧正文或切换语言重试")?;
    ensure!(value.text.len() <= 16_384, "结果过长，请分段框选");
    Ok(value)
}

#[cfg(test)]
pub fn fixture() -> Bitmap {
    let mut image = Bitmap {
        width: 560,
        height: 180,
        bytes: vec![255; 560 * 180 * 4],
    };
    crate::annotation::sample_text(
        &mut image,
        crate::geometry::Rect::new(0, 0, 560, 180),
        crate::geometry::Point::new(34, 22),
        "海岸漫游  北京\nHello World 2026",
        42,
        0x121516,
    )
    .unwrap();
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn punctuation_and_vertical_order() {
        assert_eq!(clean("北 京 ， 世 界 ！"), "北京，世界！");
        let line = |s: &str, y: f32| Line {
            body: s.into(),
            x: 0.,
            top: y,
            bottom: y + 20.,
        };
        assert_eq!(
            arrange(vec![
                line("第三行", 90.),
                line("第一行", 0.),
                line("第二行", 26.)
            ]),
            "第一行\n第二行\n\n第三行"
        );
        assert!(enhance(&fixture(), 300).is_err());
    }
    #[test]
    #[ignore = "requires Windows zh and en OCR language packs"]
    fn windows_local_ocr() {
        let zh = recognize(fixture(), Language::Chinese).unwrap().text;
        let en = recognize(fixture(), Language::English).unwrap().text;
        println!("Chinese {zh:?}, English {en:?}");
        assert!(zh.contains("北京") && zh.contains("海岸"));
        assert!(en.contains("Hello World") && en.contains("2026"));
    }
}
