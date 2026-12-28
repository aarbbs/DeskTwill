//! Both the GPUI preview and final image use the exact same opaque BGRA patch.
//! Only pixels affected by annotations are re-uploaded to the GPU.
use super::{Editor, Layout, Mark, MosaicMode, Shape, typography};
use crate::{
    frame::{Bitmap, Snapshot},
    geometry::{Point, Rect},
};
use anyhow::{Context, Result};
use std::hash::{BuildHasher, RandomState};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, PathBuilder, PixmapMut, Stroke, Transform};

fn union(a: Rect, b: Rect) -> Rect {
    Rect::new(
        a.x.min(b.x),
        a.y.min(b.y),
        a.right.max(b.right),
        a.bottom.max(b.bottom),
    )
}

impl Mark {
    fn bounds(&self) -> Result<Rect> {
        let margin = self.style.width * 5 + 4;
        let bounds = match &self.shape {
            Shape::Rectangle(a, b) | Shape::Arrow(a, b) => Rect::between(*a, *b),
            Shape::Pen(path) => path
                .iter()
                .map(|p| Rect::new(p.x, p.y, p.x + 1, p.y + 1))
                .reduce(union)
                .unwrap(),
            Shape::Mosaic(a, b, _) => return Ok(Rect::between(*a, *b)),
            Shape::Text(at, b) => return Ok(Layout::new(*at, b.value(), self.style.font)?.bounds),
        };
        Ok(Rect::new(
            bounds.x - margin,
            bounds.y - margin,
            bounds.right + margin,
            bounds.bottom + margin,
        ))
    }
    fn apply(&self, bitmap: &mut Bitmap, area: Rect) -> Result<()> {
        let s = self.style;
        if let Shape::Mosaic(a, b, ref pattern) = self.shape {
            if let Some(r) = Rect::between(a, b).intersection(area) {
                match s.mosaic {
                    MosaicMode::Secure => secure_mosaic(bitmap, area, r, a, s.block, pattern),
                    MosaicMode::Solid => fill(bitmap, area, r, s.solid_color),
                    MosaicMode::Classic => pixelate(bitmap, area, r, s.block),
                }
            }
            return Ok(());
        }
        if let Shape::Text(p, b) = &self.shape {
            let layout = Layout::new(*p, b.value(), s.font)?;
            return typography::draw(bitmap, area, b.value(), s.font, s.color, layout);
        }
        let mut canvas = PixmapMut::from_bytes(&mut bitmap.bytes, bitmap.width, bitmap.height)
            .context("无效画布")?;
        let [b, g, r, _] = s.color.to_le_bytes();
        let mut ink = Paint::default();
        // tiny-skia treats channels as RGBA. Our opaque source and solid inks both use BGR.
        ink.set_color_rgba8(b, g, r, 255);
        let width = s.width as f32;
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        let local = |p: Point| ((p.x - area.x) as f32, (p.y - area.y) as f32);
        let mut path = PathBuilder::new();
        let mut fill = false;
        match &self.shape {
            Shape::Rectangle(a, b) => {
                let (x, y) = local(*a);
                let (x2, y2) = local(*b);
                path.move_to(x, y);
                path.line_to(x2, y);
                path.line_to(x2, y2);
                path.line_to(x, y2);
                path.close();
            }
            Shape::Arrow(a, b) => {
                let (x, y) = local(*a);
                let (x2, y2) = local(*b);
                let len = (x2 - x).hypot(y2 - y);
                if len == 0. {
                    return Ok(());
                }
                let (u, v) = ((x2 - x) / len, (y2 - y) / len);
                let head = (width * 4.5).min(len * 0.72);
                let wing = (head * 0.48).max(width * 0.75);
                let neck = len - head * 0.8;
                let half = (width * 0.5).min(len * 0.18);
                path.move_to(x - v * half, y + u * half);
                for (along, across) in [
                    (neck, half),
                    (len - head, wing),
                    (len, 0.),
                    (len - head, -wing),
                    (neck, -half),
                    (0., -half),
                ] {
                    path.line_to(x + u * along - v * across, y + v * along + u * across);
                }
                path.close();
                fill = true;
            }
            Shape::Pen(points) => {
                let (x, y) = local(points[0]);
                if points.len() == 1 {
                    path.push_circle(x, y, width / 2.);
                    fill = true;
                } else {
                    path.move_to(x, y);
                    for p in &points[1..] {
                        let (x, y) = local(*p);
                        path.line_to(x, y);
                    }
                }
            }
            _ => unreachable!(),
        }
        let path = path.finish().context("无法创建标注路径")?;
        if fill {
            canvas.fill_path(&path, &ink, FillRule::Winding, Transform::identity(), None);
        } else {
            canvas.stroke_path(&path, &ink, &stroke, Transform::identity(), None);
        }
        Ok(())
    }
}

/// Overwrite every channel, including alpha, across the entire clipped rectangle.
fn fill(image: &mut Bitmap, area: Rect, r: Rect, color: u32) {
    let pixel = (0xff000000 | color).to_le_bytes();
    let stride = image.width as usize;
    let pixels = image.bytes.as_chunks_mut::<4>().0;
    for y in r.y..r.bottom {
        let start = (y - area.y) as usize * stride + (r.x - area.x) as usize;
        pixels[start..start + r.width() as usize].fill(pixel);
    }
}

/// Only the mark's random state and cell coordinates determine the color.
/// Anchor the grid at mouse-down so dragging, cropping and replay never reshuffle it.
fn secure_mosaic(
    image: &mut Bitmap,
    area: Rect,
    r: Rect,
    anchor: Point,
    size: i32,
    pattern: &RandomState,
) {
    const TILES: [u32; 8] = [
        0x354052, 0x445167, 0x58667a, 0x69778b, 0x8290a2, 0x97a5b6, 0xb0bcc9, 0xc7d1db,
    ];
    let cells = |lo: i32, hi: i32, origin: i32| {
        let first = (lo - origin).div_euclid(size);
        let last = (hi - 1 - origin).div_euclid(size);
        (first..=last).map(move |i| {
            let start = origin + i * size;
            (i, start.max(lo), (start + size).min(hi))
        })
    };
    for (row, top, bottom) in cells(r.y, r.bottom, anchor.y) {
        for (col, left, right) in cells(r.x, r.right, anchor.x) {
            let tile = pattern.hash_one((col, row)) as usize % TILES.len();
            fill(
                image,
                area,
                Rect::new(left, top, right, bottom),
                TILES[tile],
            );
        }
    }
}

/// Average opaque pixels in place, including earlier annotations. Merge trailing
/// narrow slivers into the last full cell to avoid returning isolated source pixels.
fn pixelate(image: &mut Bitmap, area: Rect, r: Rect, size: i32) {
    let stride = image.width as usize;
    let pixels = image.bytes.as_chunks_mut::<4>().0;
    let grid = |a: i32, b: i32| {
        let count = ((b - a + size / 2) / size).max(1);
        (0..count).map(move |n| (a + (b - a) * n / count, a + (b - a) * (n + 1) / count))
    };
    for (top, bottom) in grid(r.y, r.bottom) {
        for (left, right) in grid(r.x, r.right) {
            let range = |y: i32| {
                let i = (y - area.y) as usize * stride + (left - area.x) as usize;
                i..i + (right - left) as usize
            };
            let mut sum = [0u32; 3];
            let n = ((bottom - top) * (right - left)) as u32;
            for y in top..bottom {
                for p in &pixels[range(y)] {
                    for i in 0..3 {
                        sum[i] += p[i] as u32;
                    }
                }
            }
            let [b, g, r] = sum.map(|v| if n == 1 { 112 } else { ((v + n / 2) / n) as u8 });
            for y in top..bottom {
                pixels[range(y)].fill([b, g, r, 255]);
            }
        }
    }
}

pub fn preview_bounds(editor: &Editor, selection: Rect) -> Result<Option<Rect>> {
    let mut area = None;
    for mark in editor.marks() {
        if let Some(r) = mark.bounds()?.intersection(selection) {
            area = Some(area.map_or(r, |a| union(a, r)));
        }
    }
    Ok(area)
}

fn apply_marks(image: &mut Bitmap, editor: &Editor, region: Rect) -> Result<()> {
    let mut marks = editor.marks();
    while let Some(mark) = marks.next() {
        // Before averaging, suppress even earlier annotations under future masks.
        // Otherwise a partially covered block could leak them beyond the mask.
        if let Shape::Mosaic(a, b, _) = mark.shape
            && mark.style.mosaic == MosaicMode::Classic
            && let Some(area) = Rect::between(a, b).intersection(region)
        {
            for later in marks.clone() {
                if let Shape::Mosaic(a, b, _) = later.shape
                    && later.style.mosaic != MosaicMode::Classic
                    && let Some(overlap) = Rect::between(a, b).intersection(area)
                {
                    fill(image, region, overlap, 0);
                }
            }
        }
        mark.apply(image, region)?;
    }
    Ok(())
}

pub fn patch(snap: &Snapshot, editor: &Editor, region: Rect) -> Result<Bitmap> {
    let mut image = snap.bitmap.crop(&snap.scene, region)?;
    apply_marks(&mut image, editor, region)?;
    Ok(image)
}

pub fn compose(snap: &Snapshot, editor: &Editor, selection: Rect) -> Result<Bitmap> {
    let mut image = snap.bitmap.crop(&snap.scene, selection)?;
    if let Some(r) = preview_bounds(editor, selection)? {
        if r == selection {
            apply_marks(&mut image, editor, r)?;
        } else {
            let rendered = patch(snap, editor, r)?;
            let width = r.width() as usize * 4;
            for (y, row) in rendered.bytes.chunks_exact(width).enumerate() {
                let start = (((r.y - selection.y) as usize + y) * image.width as usize
                    + (r.x - selection.x) as usize)
                    * 4;
                image.bytes[start..start + width].copy_from_slice(row);
            }
        }
    }
    Ok(image)
}
