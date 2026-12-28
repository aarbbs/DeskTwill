//! Measure scrolling in the actual frames, independently of the wheel setting.
use crate::frame::Bitmap;
use anyhow::{Result, ensure};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Still,
    Appended(u32),
    Backtracked,
    Mismatch,
    Limit,
}

pub struct Stitch {
    pub image: Bitmap,
    previous: Samples,
    height: u32,
    max_height: u32,
    fixed: Vec<FixedSide>,
}

// Preserve the first copy of a stationary navigation pane. Insert extra
// height in a quiet horizontal gap, leaving bottom controls bottom-aligned.
struct FixedSide {
    x: Range<usize>,
    gap: usize,
    pixels: Vec<u8>,
}

impl FixedSide {
    fn detect(first: &Bitmap, next: &Bitmap) -> Vec<Self> {
        let w = first.width as usize;
        let h = first.height as usize;
        let a = first.bytes.as_chunks::<4>().0;
        let b = next.bytes.as_chunks::<4>().0;
        let moving = |&x: &usize| (0..h).any(|y| distance(a[y * w + x], b[y * w + x]) > 6);
        let Some(left) = (0..w).find(moving) else {
            return vec![];
        };
        let right = (left..w).rfind(moving).unwrap() + 1;
        [0..left, right..w]
            .into_iter()
            .filter_map(|mut x| {
                // A title bar or status line can extend across a blank
                // document margin. Look for sidebar detail in the body.
                let detailed = |&col: &usize| {
                    (h / 6..h - h / 8)
                        .filter(|&y| distance(a[y * w + col], a[(y - 1) * w + col]) > 8)
                        .take(4)
                        .count()
                        >= 4
                };
                if x.start == 0 {
                    x.end = x.clone().rfind(detailed)? + 1;
                } else {
                    x.start = x.clone().find(detailed)?;
                }
                if x.len() < 8 {
                    return None;
                }
                let gap = (h / 2..h - h / 12).rev().min_by_key(|&y| {
                    x.clone()
                        .map(|col| {
                            let i = y * w + col;
                            u64::from(distance(a[i], a[i - w]))
                                + u64::from(distance(a[i], a[i + w]))
                                + u64::from(distance(a[i], a[i.saturating_sub(1)]))
                        })
                        .sum::<u64>()
                })?;
                let mut pixels = Vec::with_capacity(x.len() * h * 4);
                for row in first.bytes.chunks_exact(w * 4) {
                    pixels.extend_from_slice(&row[x.start * 4..x.end * 4]);
                }
                Some(Self { x, gap, pixels })
            })
            .collect()
    }

    fn paint(&self, out: &mut Bitmap, next: &Bitmap, from: usize) {
        let stride = out.width as usize * 4;
        let side = self.x.len() * 4;
        let extra = (out.height - next.height) as usize;
        let mut columns = 0..self.x.len();
        // A longer line can enter an initially empty margin. Never paint
        // over newly visible document pixels.
        let changed = |&x: &usize| {
            let current = next.bytes.as_chunks::<4>().0;
            let original = self.pixels.as_chunks::<4>().0;
            (0..next.height as usize).any(|y| {
                distance(
                    current[y * next.width as usize + self.x.start + x],
                    original[y * self.x.len() + x],
                ) > 6
            })
        };
        if self.x.start == 0 {
            if let Some(x) = columns.clone().find(changed) {
                columns.end = x;
            }
        } else if let Some(x) = columns.clone().rfind(changed) {
            columns.start = x + 1;
        }
        let len = columns.len() * 4;
        let offset = columns.start * 4;
        for y in from..out.height as usize {
            let row = if y < self.gap {
                y
            } else {
                y.saturating_sub(extra).max(self.gap)
            };
            let dst = y * stride + self.x.start * 4 + offset;
            let src = row * side + offset;
            out.bytes[dst..dst + len].copy_from_slice(&self.pixels[src..src + len]);
        }
    }
}

// Keep the last *accepted viewport* separate from the output. They differ
// above the join when the page has a pinned header.
type Pixel = [u8; 4];
struct Samples {
    cols: usize,
    pixels: Vec<Pixel>,
}

fn distance(a: Pixel, b: Pixel) -> u8 {
    a[0].abs_diff(b[0])
        .max(a[1].abs_diff(b[1]))
        .max(a[2].abs_diff(b[2]))
}

impl Samples {
    fn read(b: &Bitmap) -> Self {
        let width = b.width as usize;
        // Ignore window shadows and the usual scrollbar at the right edge.
        let pad = (width / 16).min(24);
        let cols = (width - 2 * pad).min(128);
        let xs: Vec<_> = (0..cols)
            .map(|i| pad + (2 * i + 1) * (width - 2 * pad) / (2 * cols))
            .collect();
        let mut pixels = Vec::with_capacity(cols * b.height as usize);
        for row in b.bytes.as_chunks::<4>().0.chunks_exact(width) {
            pixels.extend(xs.iter().map(|&x| row[x]));
        }
        Self { cols, pixels }
    }

    fn align(&self, next: &Self) -> Result<(u32, u32), Step> {
        let mut changed = Vec::new();
        for (i, (&a, &b)) in self.pixels.iter().zip(&next.pixels).enumerate() {
            if distance(a, b) > 8 {
                changed.push(i);
            }
        }
        if changed.len() < 16 {
            return Err(Step::Still);
        }
        let cols = self.cols;
        let top = changed[0] / cols;
        let end = changed[changed.len() - 1] / cols + 1;
        let height = self.pixels.len() / cols;
        let overlap = (height / 8).max(24);
        let range = (end - top).saturating_sub(overlap) as i32;
        if range == 0 {
            // Local activity like a blinking caret is not a lost scroll.
            return Err(Step::Still);
        }

        // Score only pixels that changed in place, in BOTH directions. A
        // blank margin or static sidebar must not vote for every possible
        // offset. Weight near matches to tolerate small rendering changes.
        let score = |shift: i32, points: &[usize]| {
            let offset = shift as isize * cols as isize;
            let mut count = 0;
            let mut confirmed = 0;
            let mut error = 0u32;
            let active = top * cols..end * cols;
            for &i in points {
                let old = i.wrapping_add_signed(offset);
                let new = i.wrapping_add_signed(-offset);
                if active.contains(&old) {
                    let delta = distance(self.pixels[old], next.pixels[i]);
                    // A vacated line can agree with any blank area. Require
                    // detail that moved OUT of the source and INTO the target.
                    if confirmed < 4
                        && delta <= 12
                        && distance(self.pixels[old], next.pixels[old]) > 8
                    {
                        confirmed += 1;
                    }
                    error += delta.min(40) as u32;
                    count += 1;
                }
                if active.contains(&new) {
                    error += distance(self.pixels[i], next.pixels[new]).min(40) as u32;
                    count += 1;
                }
            }
            if count < 16 || confirmed < 4 {
                return 0.;
            }
            1. - error as f32 / (40. * count as f32)
        };
        // Bound the full offset search, then verify the best candidates on
        // every changed sample. Include upward motion to reject reverse aliases.
        let probes: Vec<_> = changed
            .iter()
            .step_by(changed.len().div_ceil(512))
            .copied()
            .collect();
        let mut candidates = Vec::new();
        for dy in -range..=range {
            if dy != 0 {
                let fit = score(dy, &probes);
                if fit >= 0.65 {
                    candidates.push((dy, fit));
                }
            }
        }
        candidates.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
        let mut best = (0, 0.);
        let mut second = 0f32;
        for &(dy, _) in candidates.iter().take(8) {
            let fit = score(dy, &changed);
            if fit > best.1 {
                second = best.1;
                best = (dy, fit);
            } else {
                second = second.max(fit);
            }
        }
        if best.1 < 0.76 || best.1 - second < 0.015 {
            return Err(Step::Mismatch);
        }
        if best.0 < 0 {
            return Err(Step::Backtracked);
        }
        // Cut inside the verified overlap. The old footer is replaced, the
        // new header is skipped, and the first header stays in the output.
        let shift = best.0 as usize;
        let seam = self.join(next, top..end - shift, shift);
        Ok((shift as u32, seam as u32))
    }

    // Cutting through a stationary hover highlight stamps it once per wheel
    // step. Choose a join surrounded by agreeing rows on both sides.
    fn join(&self, next: &Self, overlap: Range<usize>, shift: usize) -> usize {
        let mid = overlap.len() / 2;
        let radius = (shift + 2).min(overlap.len() / 4);
        let mut cost = Vec::with_capacity(overlap.len() + 1);
        cost.push(0usize);
        for y in overlap.clone() {
            let a = (y + shift) * self.cols;
            let b = y * self.cols;
            let changes = (0..self.cols)
                .filter(|&x| distance(self.pixels[a + x], next.pixels[b + x]) > 4)
                .count();
            cost.push(cost.last().unwrap() + changes);
        }
        overlap.start
            + (radius..=overlap.len() - radius)
                .min_by_key(|&i| (cost[i + radius] - cost[i - radius], i.abs_diff(mid)))
                .unwrap()
    }
}

impl Stitch {
    pub fn new(first: Bitmap) -> Result<Self> {
        let max_height = (48_000_000 / first.width.max(1)).min(30_000);
        ensure!(
            first.width >= 40 && first.height >= 60 && first.height <= max_height,
            "滚动选区尺寸不合适"
        );
        Ok(Self {
            height: first.height,
            previous: Samples::read(&first),
            image: first,
            max_height,
            fixed: vec![],
        })
    }

    pub fn push(&mut self, next: &Bitmap) -> Step {
        if next.width != self.image.width || next.height != self.height {
            return Step::Mismatch;
        }
        let samples = Samples::read(next);
        let (rows, seam) = match self.previous.align(&samples) {
            Ok(m) => m,
            Err(step) => return step,
        };
        if self.image.height + rows > self.max_height {
            return Step::Limit;
        }
        let stride = next.width as usize * 4;
        if self.image.height == self.height {
            self.fixed = FixedSide::detect(&self.image, next);
        }
        let base = (self.image.height - self.height) as usize;
        let cut = base + (rows + seam) as usize;
        self.image.bytes.truncate(cut * stride);
        self.image
            .bytes
            .extend_from_slice(&next.bytes[seam as usize * stride..]);
        self.previous = samples;
        self.image.height += rows;
        for side in &self.fixed {
            side.paint(&mut self.image, next, cut.min(base + side.gap));
        }
        Step::Appended(rows)
    }

    pub fn thumbnail(&self, max_w: u32, max_h: u32) -> Bitmap {
        let scale = (max_w as f32 / self.image.width as f32)
            .min(max_h as f32 / self.image.height as f32)
            .min(1.);
        let width = (self.image.width as f32 * scale).max(1.) as u32;
        let height = (self.image.height as f32 * scale).max(1.) as u32;
        let mut bytes = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                let i = (((y * self.image.height / height) * self.image.width)
                    + (x * self.image.width / width)) as usize
                    * 4;
                bytes.extend_from_slice(&self.image.bytes[i..i + 4]);
            }
        }
        Bitmap {
            width,
            height,
            bytes,
        }
    }
}

#[cfg(test)]
pub fn fixture(w: u32, h: u32, start: u32) -> Bitmap {
    let mut bytes = Vec::new();
    for y in start..start + h {
        for x in 0..w {
            bytes.extend([
                (y * 13 + x * 2) as u8,
                (y * 7 + x + y / 17) as u8,
                (y * 3 + x / 3) as u8,
                255,
            ]);
        }
    }
    Bitmap {
        width: w,
        height: h,
        bytes,
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_bursts_small_steps_and_reversals() {
        let view = |y| fixture(270, 420, y);
        let mut s = Stitch::new(view(0)).unwrap();
        assert_eq!(s.push(&view(1)), Step::Appended(1));
        assert_eq!(s.push(&view(345)), Step::Appended(344));
        assert_eq!(s.push(&view(198)), Step::Backtracked);
        assert_eq!(s.push(&view(345)), Step::Still);
        assert_eq!(s.push(&view(402)), Step::Appended(57));
        assert_eq!(s.image.bytes, fixture(270, 822, 0).bytes);
    }

    #[test]
    fn fixed_header_footer_and_sidebar_appear_once() {
        let page = |y, h| {
            let mut frame = fixture(320, h, y);
            for (row, line) in frame
                .bytes
                .as_chunks_mut::<{ 320 * 4 }>()
                .0
                .iter_mut()
                .enumerate()
            {
                line[..104 * 4].fill(200);
                if row < 44 {
                    line.fill(81);
                } else if row >= h as usize - 35 {
                    line.fill(17);
                }
            }
            frame
        };
        let mut s = Stitch::new(page(0, 300)).unwrap();
        for y in [90, 180, 270, 360] {
            assert_eq!(s.push(&page(y, 300)), Step::Appended(90));
        }
        assert_eq!(s.image.bytes, page(0, 660).bytes);
    }

    #[test]
    fn both_navigation_panes_and_bottom_buttons_survive_once() {
        let view = |y, h| {
            let mut b = fixture(480, h, y);
            for (r, row) in b.bytes.as_chunks_mut::<1920>().0.iter_mut().enumerate() {
                for (start, end) in [(0, 108), (403, 480)] {
                    row[start * 4..end * 4].fill(237);
                    if (20..201).contains(&r) && r % 27 < 9
                        || (h as usize - 21..h as usize - 10).contains(&r)
                    {
                        row[(start + 6) * 4..(end - 9) * 4].fill(44);
                    }
                }
            }
            b
        };
        let mut s = Stitch::new(view(0, 300)).unwrap();
        let mut last = 0;
        for y in [42, 95, 160, 225, 280, 340, 430] {
            assert_eq!(s.push(&view(y, 300)), Step::Appended(y - last));
            last = y;
        }
        assert!(s.image.bytes == view(0, 730).bytes);
    }

    #[test]
    fn stationary_hover_does_not_repeat_at_every_join() {
        let view = |start| {
            let mut b = fixture(320, 320, start);
            for p in b.bytes[151 * 320 * 4..173 * 320 * 4].as_chunks_mut::<4>().0 {
                p[0] = p[0].saturating_sub(12);
            }
            b
        };
        let mut s = Stitch::new(view(0)).unwrap();
        for y in (40..=400).step_by(40) {
            assert_eq!(s.push(&view(y)), Step::Appended(40));
        }
        let base = fixture(320, 720, 0);
        assert!(
            s.image
                .bytes
                .iter()
                .zip(base.bytes)
                .filter(|(a, b)| **a != *b)
                .count()
                <= 22 * 320
        );
    }

    #[test]
    fn empty_margins_cannot_compete_with_actual_moving_detail() {
        let page = |start: usize, h: usize| {
            let mut b = Bitmap {
                width: 480,
                height: h as u32,
                bytes: vec![255; 480 * h * 4],
            };
            for (row, color) in [(15, 40), (310, 120), (620, 85)] {
                if row >= start && row + 10 < start + h {
                    for y in row - start..row - start + 10 {
                        let i = (y * 480 + 156) * 4;
                        b.bytes[i..i + 172 * 4].fill(color);
                    }
                }
            }
            b
        };
        let mut s = Stitch::new(page(0, 600)).unwrap();
        assert_eq!(s.push(&page(60, 600)), Step::Appended(60));
        assert_eq!(s.image.bytes, page(0, 660).bytes);
    }

    #[test]
    fn identical_rows_do_not_establish_a_unique_shift() {
        let striped = |offset: usize| {
            let mut b = fixture(180, 200, 0);
            for (y, row) in b
                .bytes
                .as_chunks_mut::<{ 180 * 4 }>()
                .0
                .iter_mut()
                .enumerate()
            {
                row.fill(if (y + offset) % 25 < 3 { 50 } else { 245 });
            }
            b
        };
        let mut s = Stitch::new(striped(0)).unwrap();
        assert_eq!(s.push(&striped(0)), Step::Still);
        assert_eq!(s.push(&striped(9)), Step::Mismatch);
        assert_eq!(s.image.height, 200);
    }

    #[test]
    fn no_duplicate_exact_overlap_and_recovery() {
        let mut s = Stitch::new(fixture(180, 200, 0)).unwrap();
        assert_eq!(s.push(&fixture(180, 200, 0)), Step::Still);
        assert_eq!(s.push(&fixture(180, 200, 77)), Step::Appended(77));
        assert_eq!(s.push(&fixture(180, 200, 77)), Step::Still);
        assert_eq!(s.push(&fixture(180, 200, 268)), Step::Mismatch);
        assert_eq!(s.push(&fixture(180, 200, 187)), Step::Appended(110));
        assert_eq!(s.image.bytes, fixture(180, 387, 0).bytes);
        s.max_height = 390;
        assert_eq!(s.push(&fixture(180, 200, 195)), Step::Limit);
        assert_eq!(s.image.height, 387);
    }
}
