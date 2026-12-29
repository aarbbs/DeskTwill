//! Find an inset, screen-aligned picture in already redacted physical pixels.
//! Only the sampling grid is downscaled. All returned edges are pixel boundaries.
use crate::{frame::Snapshot, geometry::Rect};
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

#[cfg(test)]
mod samples;

const MIN_SIDE: usize = 32;
const LINES: usize = 8;
const BUDGET: Duration = Duration::from_millis(50);

pub fn eligible(snap: &Snapshot, area: Rect) -> bool {
    let scene = &snap.scene;
    area.width() >= MIN_SIDE as i32 + 2
        && area.height() >= MIN_SIDE as i32 + 2
        && scene.desktop.intersection(area) == Some(area)
        && scene
            .monitors
            .iter()
            .any(|m| m.intersection(area) == Some(area))
        && !scene.blocked(area)
}

pub struct Request {
    started: Instant,
    cancelled: AtomicBool,
}

impl Request {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            cancelled: AtomicBool::new(false),
        }
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn expired(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed) || self.started.elapsed() >= BUDGET
    }

    pub fn detect(&self, snap: &Snapshot, area: Rect) -> Option<Rect> {
        let desk = snap.scene.desktop;
        if self.expired() || !eligible(snap, area) || !snap.bitmap.fits(desk) {
            return None;
        }
        let stride = snap.bitmap.width as usize;
        let first = (area.y - desk.y) as usize * stride + (area.x - desk.x) as usize;
        let pixels = &snap.bitmap.bytes.as_chunks::<4>().0[first..];
        let (w, h) = (area.width() as usize, area.height() as usize);
        let x = Axis {
            pixels,
            across: 1,
            along: stride,
            len: w,
            span: h,
        };
        let y = Axis {
            pixels,
            across: stride,
            along: 1,
            len: h,
            span: w,
        };
        // Bound the work even on very large virtual desktops.
        let mut step = w.max(h).div_ceil(1280);
        while w.div_ceil(step) * h.div_ceil(step) > 520_000 {
            step += 1;
        }
        let (cols, rows) = self.project(x, step)?;
        let (mut xs, vertical) = x.edges(cols, step);
        let (mut ys, horizontal) = y.edges(rows, step);
        // A page of repeating text can crowd out the top and bottom peaks.
        // The endpoints of a long perpendicular side supply two more votes.
        xs.extend(horizontal);
        ys.extend(vertical);
        let xs = pairs(xs);
        let ys = pairs(ys);
        let mut candidates = Vec::new();
        for &(l, r) in &xs {
            if self.expired() {
                return None;
            }
            for &(t, b) in &ys {
                let (rw, rh) = (r - l, b - t);
                let coverage = (rw * rh) as f32 / (w * h) as f32;
                if coverage < 0.1 || rw.max(rh) > 10 * rw.min(rh) {
                    continue;
                }
                let sides = [
                    x.support(l, t, b, true),
                    x.support(r, t, b, false),
                    y.support(t, l, r, true),
                    y.support(b, l, r, false),
                ];
                let weakest = sides.iter().copied().fold(1.0, f32::min);
                if weakest < 0.48 {
                    continue;
                }
                let support = sides.iter().sum::<f32>() * 0.25;
                if support < 0.67 {
                    continue;
                }
                let texture = x.texture(l, t, r, b).max(y.texture(t, l, b, r));
                if texture < 0.04 {
                    continue;
                }
                let center = 1.0
                    - 0.5
                        * ((l + r).abs_diff(w) as f32 / w as f32
                            + (t + b).abs_diff(h) as f32 / h as f32);
                // A broad, uniform mat surrounding textured content is typically
                // the parent card. Prefer the tighter boundary of the picture.
                let dx = rw / 32;
                let dy = rh / 32;
                let corner = x.at(l + dx, t + dy);
                let mat = (1..16).all(|i| {
                    let u = l + rw * i / 16;
                    let v = t + rh * i / 16;
                    [
                        x.at(u, t + dy),
                        x.at(u, b - 1 - dy),
                        x.at(l + dx, v),
                        x.at(r - 1 - dx, v),
                    ]
                    .into_iter()
                    .all(|p| diff(p, corner) < 3)
                });
                let score = 0.44 * support
                    + 0.19 * weakest
                    + 0.15 * center
                    + 0.12 * coverage.sqrt()
                    + 0.10 * texture
                    - if mat { 0.18 } else { 0. };
                let rect = Rect::new(
                    area.x + l as i32,
                    area.y + t as i32,
                    area.x + r as i32,
                    area.y + b as i32,
                );
                candidates.push((score, rect));
            }
        }
        let &(score, best) = candidates.iter().max_by(|a, b| a.0.total_cmp(&b.0))?;
        // Nearby peaks of one shadow are not two competing pictures.
        let ambiguous = candidates.iter().any(|&(s, r)| {
            let overlap = best.intersection(r).map_or(0, |i| i.width() * i.height());
            let union = best.width() * best.height() + r.width() * r.height() - overlap;
            score - s < 0.055 && overlap as f32 / (union as f32) < 0.85
        });
        (score >= 0.74 && !ambiguous && !self.expired()).then_some(best)
    }

    fn project(&self, x: Axis<'_>, step: usize) -> Option<(Vec<u32>, Vec<u32>)> {
        let w = x.len.div_ceil(step);
        let h = x.span.div_ceil(step);
        if w < 5 || h < 5 {
            return None;
        }
        let mut cols = vec![0; w];
        let mut rows = vec![0; h];
        // Three rolling rows of B,G,R,Y. A colour step supplements Sobel when
        // foreground and background have different hues but identical luminance.
        let mut lines = [vec![[0; 4]; w], vec![[0; 4]; w], vec![[0; 4]; w]];
        for j in 0..h {
            if j % 32 == 0 && self.expired() {
                return None;
            }
            lines.rotate_left(1);
            let [a, m, b] = &mut lines;
            let row = &x.pixels[j * step * x.along..][..x.len];
            for (dst, &[blue, g, r, _]) in b.iter_mut().zip(row.iter().step_by(step)) {
                let luma = (29 * blue as u32 + 150 * g as u32 + 77 * r as u32) >> 8;
                *dst = [blue, g, r, luma as u8];
            }
            if j < 2 {
                continue;
            }
            let mut sum = 0;
            for i in 1..w - 1 {
                let dx = lum(a[i + 1]) - lum(a[i - 1])
                    + 2 * (lum(m[i + 1]) - lum(m[i - 1]))
                    + lum(b[i + 1])
                    - lum(b[i - 1]);
                let dy =
                    lum(b[i - 1]) - lum(a[i - 1]) + 2 * (lum(b[i]) - lum(a[i])) + lum(b[i + 1])
                        - lum(a[i + 1]);
                let gx = dx.unsigned_abs().max(2 * diff(m[i - 1], m[i + 1]) as u32);
                let gy = dy.unsigned_abs().max(2 * diff(a[i], b[i]) as u32);
                // Prefer gradients normal to a long edge. Cap a single pixel's vote.
                cols[i] += gx.saturating_sub(gy / 2 + 16).min(96);
                sum += gy.saturating_sub(gx / 2 + 16).min(96);
            }
            rows[j - 1] = sum;
        }
        Some((cols, rows))
    }
}

type Pixel = [u8; 4];
fn lum(p: Pixel) -> i32 {
    p[3] as i32
}
fn diff(a: Pixel, b: Pixel) -> u8 {
    a[0].abs_diff(b[0])
        .max(a[1].abs_diff(b[1]))
        .max(a[2].abs_diff(b[2]))
}

/// Same operations on a row or a column, with no transposed copy.
#[derive(Clone, Copy)]
struct Axis<'a> {
    pixels: &'a [Pixel],
    across: usize,
    along: usize,
    len: usize,
    span: usize,
}

impl Axis<'_> {
    fn at(self, x: usize, y: usize) -> Pixel {
        self.pixels[x * self.across + y * self.along]
    }

    fn edges(self, mut votes: Vec<u32>, step: usize) -> (Vec<usize>, Vec<usize>) {
        let mut edges = Vec::new();
        let mut longest = 0..0;
        for _ in 0..LINES {
            let Some((idx, &peak)) = votes.iter().enumerate().max_by_key(|(_, v)| **v) else {
                break;
            };
            if peak == 0 {
                break;
            }
            let end = votes.len().min(idx + 3);
            votes[idx.saturating_sub(2)..end].fill(0);
            let coarse = idx * step;
            let range = coarse.saturating_sub(step).max(1)..=(coarse + step + 1).min(self.len - 1);
            let stride = self.span.div_ceil(192);
            // Measure the transition between adjacent original pixels. A border
            // at p includes p on the left/top, excludes p on the right/bottom.
            if let Some(pos) = range.max_by_key(|&p| {
                (0..self.span)
                    .step_by(stride)
                    .map(|k| diff(self.at(p - 1, k), self.at(p, k)).min(64) as u32)
                    .sum::<u32>()
            }) {
                edges.push(pos);
                let mut start = 0;
                for k in 0..self.span {
                    if diff(self.at(pos - 1, k), self.at(pos, k)) < 15 {
                        if start > 0 && k > start + longest.len() && k - start >= MIN_SIDE {
                            longest = start..k;
                        }
                        start = k + 1;
                    }
                }
            }
        }
        let mut ends = Vec::new();
        if longest.len() >= self.span / 4 {
            ends.extend([longest.start, longest.end]);
        }
        (edges, ends)
    }

    fn support(self, pos: usize, start: usize, end: usize, leading: bool) -> f32 {
        let outer = if leading { pos - 1 } else { pos };
        let far = if leading {
            outer.saturating_sub(3)
        } else {
            (outer + 3).min(self.len - 1)
        };
        let mut total = 0u32;
        let mut gap = 0;
        let mut quiet_steps = 0;
        const N: usize = 64;
        for i in 0..N {
            let k = start + (2 * i + 1) * (end - start) / (2 * N);
            let jump = diff(self.at(pos - 1, k), self.at(pos, k));
            let outside = diff(self.at(outer, k), self.at(far, k));
            let quiet =
                jump >= 7 && outside == 0 && diff(self.at(outer, k), self.at(outer, start)) <= 2;
            quiet_steps += usize::from(quiet);
            // A long break through the middle often joins two adjacent photos.
            if jump < 10 && !quiet && (6..N - 6).contains(&i) {
                gap += 1;
                if gap >= 6 {
                    return 0.;
                }
            } else {
                gap = 0;
            }
            // A drop shadow can have a gentle outer ramp. Keep the much
            // sharper transition at the picture itself at full strength.
            let distinct = outside <= 10 || jump / 4 >= outside;
            total += jump.saturating_sub(5).min(22) as u32 * if distinct { 4 } else { 2 };
        }
        let strength = total as f32 / (N * 22 * 4) as f32;
        // A weak but consistent colour step against a flat background is
        // meaningful. Do not count lines that extend far beyond the corners
        // as full evidence (grids and mixed inner/outer card edges).
        let continuous = |from: usize, to: usize| {
            to - from >= 3
                && (0..8)
                    .filter(|i| {
                        let k = from + (2 * i + 1) * (to - from) / 16;
                        diff(self.at(pos - 1, k), self.at(pos, k)) >= 12
                    })
                    .count()
                    >= 6
        };
        let reach = ((end - start) / 20).max(4);
        let extensions = u8::from(continuous(start.saturating_sub(reach), start))
            + u8::from(continuous(end, (end + reach).min(self.span)));
        strength.max(quiet_steps as f32 / N as f32 * 0.88) - 0.42 * extensions as f32
    }

    fn texture(self, l: usize, t: usize, r: usize, b: usize) -> f32 {
        // Sample well inside the candidate to reject empty panels and grid cells.
        let mut changes = 0;
        for j in 1..=12 {
            let y = t + (b - t) * j / 13;
            let mut prev = self.at(l + (r - l) / 14, y);
            for i in 2..=13 {
                let p = self.at(l + (r - l) * i / 14, y);
                changes += usize::from(diff(prev, p) >= 3);
                prev = p;
            }
        }
        (changes as f32 / 60.).min(1.)
    }
}

fn pairs(mut edges: Vec<usize>) -> Vec<(usize, usize)> {
    edges.sort_unstable();
    edges.dedup();
    let mut pairs = Vec::new();
    for (i, &l) in edges.iter().enumerate() {
        for &r in &edges[i + 1..] {
            if r - l >= MIN_SIDE {
                pairs.push((l, r));
            }
        }
    }
    pairs
}
