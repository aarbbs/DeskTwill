//! Keep only viewport-sized textures resident. No file I/O or scaling in paint.
use super::*;
use crate::viewer::tiles::{EDGE, Key};
use gpui::{Bounds, ContentMask, Pixels, RenderImage, point, size};
use std::collections::HashMap;

type Texture = Arc<RenderImage>;

#[derive(Default)]
pub(super) struct Cache {
    tiles: HashMap<Key, (Texture, u64)>,
    tick: u64,
    job: Option<Task<()>>,
    pub(super) settle: Option<Task<()>>,
    pub(super) ready: bool,
    pub(super) error: Option<String>,
}

impl Cache {
    pub(super) fn zoom_changed(&mut self, cx: &mut Context<Launcher>) {
        // During a wheel burst, the visible geometry tracks every event;
        // don't start an expensive scan for an intermediate zoom level.
        self.settle = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(32))
                .await;
            let _ = this.update(cx, |app, cx| {
                app.viewer.cache.settle = None;
                cx.notify();
            });
        }));
    }

    pub fn clear(&mut self, cx: &mut Context<Launcher>) {
        for (_, (image, _)) in self.tiles.drain() {
            cx.drop_image(image, None);
        }
        *self = Self::default();
    }
}

#[derive(Clone, Copy)]
struct Grid {
    size: [u32; 2],
    extent: [f32; 2],
    origin: [f32; 2],
    step: u32,
    budget: usize,
}

fn lod(ratio: f32, overview: u32) -> u32 {
    let mut step = 1;
    while step < overview && (step * 2) as f32 * ratio <= 1.0001 {
        step *= 2;
    }
    step
}

impl Grid {
    fn new(v: &Viewer, p: &Picture, overview: u32) -> Self {
        let ratio = v.ratio();
        let scale = ratio / v.scale_factor;
        let extent = [p.width as f32 * scale, p.height as f32 * scale];
        let origin = std::array::from_fn(|i| (v.area[i] - extent[i]) * 0.5 + v.pan[i]);
        let physical = v.area[0] * v.area[1] * v.scale_factor.powi(2);
        // At most 128 MiB for CPU tile pixels, leaving a similar allowance
        // for uploaded textures. Smaller viewports have a smaller working set.
        let budget = ((physical * 5. / (EDGE * EDGE) as f32).ceil() as usize + 16).clamp(24, 128);
        Self {
            size: [p.width, p.height],
            extent,
            origin,
            step: lod(ratio, overview),
            budget,
        }
    }

    fn visible(&self, area: [f32; 2]) -> (Vec<Key>, Vec<Key>) {
        let mut span = [(0, 0, 0); 2];
        for i in 0..2 {
            let n = self.size[i].div_ceil(self.step);
            let count = n.div_ceil(EDGE);
            let factor = n as f32 / self.extent[i] / EDGE as f32;
            let a = ((-self.origin[i] * factor).floor() as u32).min(count - 1);
            let b = (((area[i] - self.origin[i]) * factor).ceil() as u32).clamp(a + 1, count);
            span[i] = (a, b, count);
        }
        let [(x0, x1, nx), (y0, y1, ny)] = span;
        let mut visible = Vec::new();
        let mut extra = Vec::new();
        for y in y0.saturating_sub(1)..(y1 + 1).min(ny) {
            for x in x0.saturating_sub(1)..(x1 + 1).min(nx) {
                let k = Key {
                    step: self.step,
                    x,
                    y,
                };
                if (x0..x1).contains(&x) && (y0..y1).contains(&y) {
                    visible.push(k);
                } else {
                    extra.push(k);
                }
            }
        }
        let distance = |k: &Key| {
            (k.x as i64 * 2 + 1 - i64::from(x0 + x1)).pow(2)
                + (k.y as i64 * 2 + 1 - i64::from(y0 + y1)).pow(2)
        };
        visible.sort_unstable_by_key(distance);
        extra.sort_unstable_by_key(distance);
        extra.truncate(self.budget.saturating_sub(visible.len()).min(8));
        (visible, extra)
    }

    fn rect(self, origin: gpui::Point<Pixels>, key: Option<Key>, guard: bool) -> Bounds<Pixels> {
        let axis = |i: usize| {
            let (lo, hi) = if let Some(k) = key {
                let total = self.size[i].div_ceil(k.step);
                let start = [k.x, k.y][i] * EDGE;
                let pad = u32::from(guard);
                (
                    start.saturating_sub(pad) as f32 / total as f32,
                    ((start + EDGE + pad).min(total)) as f32 / total as f32,
                )
            } else {
                (0., 1.)
            };
            let a = self.origin[i] + lo * self.extent[i];
            let b = self.origin[i] + hi * self.extent[i];
            (px(a), px(b - a))
        };
        let (x, width) = axis(0);
        let (y, height) = axis(1);
        Bounds::new(origin + point(x, y), size(width, height))
    }
}

pub(super) struct Layer {
    grid: Grid,
    overview: Texture,
    cells: Vec<(Key, Option<(Key, Texture)>)>,
}

impl Layer {
    pub fn paint(self, area: Bounds<Pixels>, w: &mut Window) {
        let base = self.grid.rect(area.origin, None, false);
        let draw = |w: &mut Window, bounds: Bounds<Pixels>, image| {
            // Use the mask for clipping, never round a fractional source
            // coordinate to a sub-rectangle of the texture.
            let _ = w.paint_image(bounds, bounds, Default::default(), image, 0, false);
        };
        if self.cells.is_empty() {
            draw(w, base, self.overview);
            return;
        }
        for (key, texture) in self.cells {
            let mask = ContentMask {
                bounds: self.grid.rect(area.origin, Some(key), false),
            };
            w.with_content_mask(Some(mask), |w| {
                if let Some((loaded, texture)) = texture {
                    draw(w, self.grid.rect(area.origin, Some(loaded), true), texture);
                } else {
                    // Exclusive masks also prevent double compositing alpha.
                    draw(w, base, self.overview.clone());
                }
            });
        }
    }
}

impl Viewer {
    pub(super) fn plan(&mut self, cx: &mut Context<Launcher>) -> Option<Layer> {
        let pic = self.picture.as_ref()?;
        let source = pic.tiles.as_ref()?;
        let mut grid = Grid::new(self, pic, source.step);
        let cache = &mut self.cache;
        cache.tick += 1;
        let mut layer = Layer {
            grid,
            overview: pic.image.clone(),
            cells: vec![],
        };
        let (visible, near) = loop {
            if grid.step >= source.step || self.area.iter().any(|&n| n <= 0.) {
                cache.ready = true;
                return Some(layer);
            }
            let keys = grid.visible(self.area);
            if keys.0.len() <= grid.budget {
                break keys;
            }
            grid.step *= 2;
        };
        layer.grid = grid;
        let mut missing = Vec::new();
        for &key in &visible {
            let texture = if let Some((tex, stamp)) = cache.tiles.get_mut(&key) {
                *stamp = cache.tick;
                Some((key, tex.clone()))
            } else {
                missing.push(key);
                let mut parent = key;
                let mut found = None;
                while parent.step * 2 < source.step {
                    parent = Key {
                        step: parent.step * 2,
                        x: parent.x / 2,
                        y: parent.y / 2,
                    };
                    if let Some((tile, _)) = cache.tiles.get(&parent) {
                        found = Some((parent, tile.clone()));
                        break;
                    }
                }
                found
            };
            layer.cells.push((key, texture));
        }
        cache.ready = missing.is_empty();
        for key in near {
            if let Some((_, stamp)) = cache.tiles.get_mut(&key) {
                *stamp = cache.tick;
            } else if cache.ready {
                missing.push(key);
            }
        }
        if !missing.is_empty()
            && cache.job.is_none()
            && cache.settle.is_none()
            && cache.error.is_none()
        {
            // Only one small batch may be outstanding. On completion the next
            // render plans against the latest viewport, not stale pointer events.
            // Bound both axes, not just the tile count. A row of separated
            // misses should never imply reading a full panorama.
            let first = missing[0];
            let (mut min_x, mut max_x, mut min_y, mut max_y) = (first.x, first.x, first.y, first.y);
            missing.retain(|k| {
                let (x0, x1) = (min_x.min(k.x), max_x.max(k.x));
                let (y0, y1) = (min_y.min(k.y), max_y.max(k.y));
                if x1 - x0 >= 4 || y1 - y0 >= 4 {
                    return false;
                }
                (min_x, max_x, min_y, max_y) = (x0, x1, y0, y1);
                true
            });
            let source = source.clone();
            let turns = pic.turns;
            cache.job = Some(cx.spawn(async move |this, cx| {
                let result = source.fetch(missing, turns).await;
                let _ = this.update(cx, |app, cx| {
                    let cache = &mut app.viewer.cache;
                    cache.job = None;
                    match result {
                        Ok(tiles) => {
                            for (k, t) in tiles {
                                cache.tiles.insert(k, (t, cache.tick));
                            }
                            while cache.tiles.len() > grid.budget {
                                let key =
                                    *cache.tiles.iter().min_by_key(|(_, (_, s))| *s).unwrap().0;
                                cx.drop_image(cache.tiles.remove(&key).unwrap().0, None);
                            }
                        }
                        Err(e) => cache.error = Some(format!("细节读取失败，已保留预览。{e}")),
                    }
                    cx.notify();
                });
            }));
        }
        Some(layer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wheel_keeps_the_source_pixel_under_the_pointer() {
        let anchor = [72., -91.];
        for factor in [1.25, 0.8, 2.] {
            let pan = anchor_pan([12., -21.], anchor, factor);
            assert_eq!((anchor[0] - pan[0]) / factor, 60.);
            assert_eq!((anchor[1] - pan[1]) / factor, -70.);
        }
    }

    #[test]
    fn levels_follow_physical_pixels_and_keep_source_at_actual_size() {
        assert_eq!(lod(0.06, 16), 16);
        assert_eq!(lod(0.125, 16), 8);
        assert_eq!(lod(0.35, 16), 2);
        assert_eq!(lod(1., 16), 1);
        assert_eq!(lod(2., 16), 1);
    }

    #[test]
    fn viewport_includes_only_intersecting_tiles_and_bounded_neighbours() {
        let g = Grid {
            size: [32000, 18000],
            extent: [32000., 18000.],
            origin: [-15000., -8000.],
            step: 1,
            budget: 96,
        };
        let (shown, extra) = g.visible([1920., 1080.]);
        assert!((12..=20).contains(&shown.len()));
        assert!(extra.len() <= 8 && extra.iter().all(|k| !shown.contains(k)));
        assert!(
            shown
                .iter()
                .all(|k| k.x >= 29 && k.x <= 33 && k.y >= 15 && k.y <= 17)
        );
    }
}
