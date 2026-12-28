//! Measure and rasterize with the same font in a memory DC. Text uses an 8-bit
//! coverage mask, so the output is independent of subpixel order on the monitor.
use crate::{
    frame::Bitmap,
    geometry::{Point, Rect},
};
use anyhow::{Result, ensure};
use std::{ops::Range, ptr::null_mut};
use unicode_segmentation::UnicodeSegmentation;
use windows_sys::Win32::{Foundation::SIZE, Graphics::Gdi::*};

// Rasterise the same glyphs at 3x and average coverage. This also works
// when desktop font smoothing is off. Allocate only one visible line at a time.
const SUPER: i32 = 3;
struct FontDc {
    dc: HDC,
    font: HFONT,
    bitmap: HBITMAP,
}
impl Drop for FontDc {
    fn drop(&mut self) {
        unsafe {
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
        }
    }
}

impl FontDc {
    fn new(px: i32) -> Result<Self> {
        unsafe {
            let face: Vec<_> = crate::fonts::primary().encode_utf16().chain([0]).collect();
            let this = Self {
                dc: CreateCompatibleDC(null_mut()),
                font: CreateFontW(
                    -px * SUPER,
                    0,
                    0,
                    0,
                    FW_NORMAL as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    0,
                    0,
                    ANTIALIASED_QUALITY as u32,
                    0,
                    face.as_ptr(),
                ),
                bitmap: null_mut(),
            };
            ensure!(
                !this.dc.is_null()
                    && !this.font.is_null()
                    && !SelectObject(this.dc, this.font).is_null(),
                "无法初始化文字字体"
            );
            Ok(this)
        }
    }
}

struct Line {
    range: Range<usize>,
    stops: Vec<(usize, i32)>,
    // UTF-16 advances at mask resolution, only for spaced annotation text.
    dx: Vec<i32>,
}
impl Line {
    fn x(&self, index: usize) -> i32 {
        self.stops[self
            .stops
            .partition_point(|(i, _)| *i <= index)
            .saturating_sub(1)]
        .1
    }
    fn index(&self, x: i32) -> usize {
        self.stops
            .iter()
            .min_by_key(|(_, pos)| (pos - x).abs())
            .unwrap()
            .0
    }
}

pub struct Layout {
    pub bounds: Rect,
    pub height: i32,
    lines: Vec<Line>,
}

impl Layout {
    pub fn new(at: Point, body: &str, font: i32) -> Result<Self> {
        Self::measure(at, body, font, true)
    }
    pub(crate) fn plain(at: Point, body: &str, font: i32) -> Result<Self> {
        Self::measure(at, body, font, false)
    }
    fn measure(at: Point, body: &str, font: i32, spaced: bool) -> Result<Self> {
        let ctx = FontDc::new(font)?;
        let mut lines = Vec::new();
        let mut offset = 0;
        let mut width = 1;
        let height = (font * 3 + 1) / 2;
        for s in body.split('\n') {
            let wide: Vec<_> = s.encode_utf16().collect();
            let mut advances = vec![0; wide.len() + 1];
            let mut size = SIZE::default();
            if !wide.is_empty() {
                unsafe {
                    ensure!(
                        GetTextExtentExPointW(
                            ctx.dc,
                            wide.as_ptr(),
                            wide.len() as i32,
                            i32::MAX,
                            null_mut(),
                            advances[1..].as_mut_ptr(),
                            &mut size
                        ) != 0,
                        "无法测量文字"
                    );
                }
            }
            let mut stops = vec![(offset, 0)];
            let mut units = 0;
            let mut extra = 0;
            let mut dx = if spaced {
                advances
                    .windows(2)
                    .map(|pair| pair[1] - pair[0])
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            for (i, g) in s.grapheme_indices(true) {
                units += g.encode_utf16().count();
                if spaced {
                    let gap = (crate::fonts::letter_spacing(g, font as f32) * SUPER as f32).round()
                        as i32;
                    dx[units - 1] += gap;
                    extra += gap;
                }
                stops.push((offset + i + g.len(), (advances[units] + extra + 1) / SUPER));
            }
            width = width.max((size.cx + extra + 2) / SUPER + 2);
            lines.push(Line {
                range: offset..offset + s.len(),
                stops,
                dx,
            });
            offset += s.len() + 1;
        }
        Ok(Self {
            bounds: Rect::new(at.x, at.y, at.x + width, at.y + height * lines.len() as i32),
            height,
            lines,
        })
    }
    pub fn caret(&self, index: usize) -> Point {
        let row = self
            .lines
            .partition_point(|l| l.range.end < index)
            .min(self.lines.len() - 1);
        Point::new(
            self.bounds.x + self.lines[row].x(index),
            self.bounds.y + row as i32 * self.height,
        )
    }
    pub fn index(&self, p: Point) -> usize {
        let row = ((p.y - self.bounds.y) / self.height).clamp(0, self.lines.len() as i32 - 1);
        self.lines[row as usize].index(p.x - self.bounds.x)
    }
    pub fn highlights(&self, range: Range<usize>) -> Vec<Rect> {
        self.lines
            .iter()
            .enumerate()
            .filter_map(|(row, line)| {
                let start = line.range.start.max(range.start);
                let end = line.range.end.min(range.end);
                let y = self.bounds.y + row as i32 * self.height;
                (start < end).then(|| {
                    Rect::new(
                        self.bounds.x + line.x(start),
                        y,
                        self.bounds.x + line.x(end),
                        y + self.height,
                    )
                })
            })
            .collect()
    }
}

// Keycaps and fixture images use normal text metrics. They aren't editors.
pub(crate) fn sample_text(
    image: &mut Bitmap,
    area: Rect,
    at: Point,
    body: &str,
    px: i32,
    color: u32,
) -> Result<()> {
    draw(image, area, body, px, color, Layout::plain(at, body, px)?)
}

pub(super) fn draw(
    image: &mut Bitmap,
    area: Rect,
    body: &str,
    px: i32,
    color: u32,
    layout: Layout,
) -> Result<()> {
    let at = Point::new(layout.bounds.x, layout.bounds.y);
    let Some(r) = layout.bounds.intersection(area) else {
        return Ok(());
    };
    let mut ctx = FontDc::new(px)?;
    let (w, h) = (r.width() * SUPER, r.height().min(layout.height) * SUPER);
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut ptr = null_mut();
        ctx.bitmap = CreateDIBSection(ctx.dc, &info, DIB_RGB_COLORS, &mut ptr, null_mut(), 0);
        ensure!(
            !ctx.bitmap.is_null() && !ptr.is_null() && !SelectObject(ctx.dc, ctx.bitmap).is_null(),
            "无法创建文字遮罩"
        );
        let len = w as usize * h as usize * 4;
        ptr.cast::<u8>().write_bytes(0, len);
        SetBkMode(ctx.dc, TRANSPARENT as i32);
        SetTextColor(ctx.dc, 0x00ffffff);
        let ink = color.to_le_bytes();
        for (n, line) in layout.lines.iter().enumerate() {
            let top = at.y + n as i32 * layout.height;
            if top >= r.bottom {
                break;
            }
            let from = top.max(r.y);
            let until = (top + layout.height).min(r.bottom);
            if until <= from || line.range.is_empty() {
                continue;
            }
            let wide: Vec<_> = body[line.range.clone()].encode_utf16().collect();
            ptr.cast::<u8>().write_bytes(0, len);
            let y = (top - from) * SUPER;
            let mut x = (at.x - r.x) * SUPER;
            if line.dx.is_empty() {
                ensure!(
                    TextOutW(ctx.dc, x, y, wide.as_ptr(), wide.len() as i32) != 0,
                    "无法绘制文字"
                );
            } else {
                // ExtTextOutW accepts at most 8192 UTF-16 units per call.
                // The buffer's 16 KiB limit can exceed this on long ASCII lines.
                let mut start = 0;
                while start < wide.len() && x < w {
                    let mut end = (start + 8192).min(wide.len());
                    if end < wide.len() && (0xdc00..=0xdfff).contains(&wide[end]) {
                        end -= 1;
                    }
                    let dx = &line.dx[start..end];
                    ensure!(
                        ExtTextOutW(
                            ctx.dc,
                            x + SUPER,
                            y,
                            0,
                            null_mut(),
                            wide[start..end].as_ptr(),
                            dx.len() as u32,
                            dx.as_ptr()
                        ) != 0,
                        "无法绘制标注文字"
                    );
                    x += dx.iter().sum::<i32>();
                    start = end;
                }
            }
            ensure!(GdiFlush() != 0, "无法绘制文字");
            let mask = std::slice::from_raw_parts(ptr.cast::<u8>(), len);
            for y in from..until {
                let i =
                    ((y - area.y) as usize * image.width as usize + (r.x - area.x) as usize) * 4;
                for (x, out) in image.bytes[i..i + r.width() as usize * 4]
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .enumerate()
                {
                    let mut sum = 0;
                    for row in 0..SUPER {
                        let j = (((y - from) * SUPER + row) * w + x as i32 * SUPER) as usize * 4;
                        for col in 0..SUPER {
                            sum += mask[j + col as usize * 4 + 1] as u32;
                        }
                    }
                    let a = (sum + 4) / 9;
                    for k in 0..3 {
                        out[k] =
                            ((out[k] as u32 * (255 - a) + ink[k] as u32 * a + 127) / 255) as u8;
                    }
                }
            }
        }
    }
    Ok(())
}
