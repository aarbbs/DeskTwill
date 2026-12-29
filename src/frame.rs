//! Frozen pixels and window geometry have the same origin. No UI or Win32 dependencies.
use crate::geometry::{Point, Rect};
use anyhow::{Result, ensure};

#[derive(Clone, Default)]
pub struct Surface {
    pub rect: Rect,
    /// Empty for a rectangular window, otherwise disjoint desktop-space bands.
    pub shape: Vec<Rect>,
    pub exclusion: Option<usize>,
    pub opaque: bool,
    /// Only set for an unclipped window eligible for an individual system capture.
    pub source: Option<(usize, u32)>,
}

impl Surface {
    fn regions(&self) -> &[Rect] {
        if self.shape.is_empty() {
            std::slice::from_ref(&self.rect)
        } else {
            &self.shape
        }
    }
}

#[derive(Clone)]
pub struct Restriction {
    pub hwnd: usize,
    pub visible: Vec<Rect>,
    /// Preview only. Never part of the bitmap, diagnostics or video frames.
    pub app: Option<String>,
}

#[derive(Clone)]
pub struct Scene {
    pub desktop: Rect,
    pub monitors: Vec<Rect>,
    pub windows: Vec<Surface>, // topmost first
    pub protected: Vec<Restriction>,
    // Only for this session. No titles, processes or window contents in diagnostics.
    pub unverified: Vec<(usize, Rect)>,
}

impl Scene {
    pub fn new(desktop: Rect, monitors: Vec<Rect>, windows: Vec<Surface>) -> Self {
        let mut protected = Vec::new();
        for (i, surface) in windows.iter().enumerate() {
            let Some(hwnd) = surface.exclusion else {
                continue;
            };
            let mut pieces: Vec<_> = surface
                .regions()
                .iter()
                .flat_map(|r| monitors.iter().filter_map(|m| m.intersection(*r)))
                .collect();
            // A nearer exclusion owns its mask even if the window is translucent.
            // Ordinary translucent windows cannot clear protection underneath.
            let mut next = Vec::new();
            for &cover in windows[..i]
                .iter()
                .filter(|w| w.opaque || w.exclusion.is_some())
                .flat_map(Surface::regions)
                .filter(|r| r.intersection(surface.rect).is_some())
            {
                for piece in pieces.drain(..) {
                    piece.subtract(cover, &mut next);
                }
                std::mem::swap(&mut pieces, &mut next);
                if pieces.is_empty() {
                    break;
                }
            }
            // Keep the identity even when hidden, so a lost affinity can still be guarded.
            protected.push(Restriction {
                hwnd,
                visible: pieces,
                app: None,
            });
        }
        Self {
            desktop,
            monitors,
            windows,
            protected,
            unverified: vec![],
        }
    }

    pub fn exclusions(&self) -> impl Iterator<Item = usize> + '_ {
        self.protected.iter().map(|r| r.hwnd)
    }

    pub fn monitor(&self, p: Point) -> Rect {
        self.monitors
            .iter()
            .copied()
            .find(|m| m.contains(p))
            .unwrap_or(self.monitors[0])
    }

    pub fn hover(&self, p: Point) -> Rect {
        self.windows
            .iter()
            .find(|w| w.rect.contains(p) && w.regions().iter().any(|r| r.contains(p)))
            .map(|w| w.rect)
            .unwrap_or_else(|| self.monitor(p))
    }

    /// Topmost confirmed exclusions, clipped to the requested physical pixels.
    pub fn masks(&self, rect: Rect) -> Vec<Rect> {
        let mut masks: Vec<_> = self
            .protected
            .iter()
            .flat_map(|w| &w.visible)
            .filter_map(|r| r.intersection(rect))
            .collect();
        masks.sort_by_key(|r| (r.x, r.y, r.right, r.bottom));
        masks.dedup();
        masks
    }
    pub fn covered(&self, rect: Rect) -> bool {
        let mut parts = vec![rect];
        for mask in self.masks(rect) {
            let mut uncovered = Vec::new();
            for part in parts {
                part.subtract(mask, &mut uncovered);
            }
            if uncovered.is_empty() {
                return true;
            }
            parts = uncovered;
        }
        false
    }
    pub fn unverified_at(&self, area: Rect) -> bool {
        self.unverified
            .iter()
            .any(|(_, r)| r.intersection(area).is_some())
    }
    pub fn blocked(&self, rect: Rect) -> bool {
        self.protected
            .iter()
            .flat_map(|w| &w.visible)
            .any(|r| r.intersection(rect).is_some())
    }
}

/// B,G,R,A byte order, rows from top to bottom. Pixel data never includes selection chrome.
#[derive(Clone)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

impl Bitmap {
    fn offset(&self, desktop: Rect, x: i32, y: i32) -> usize {
        ((y - desktop.y) as usize * self.width as usize + (x - desktop.x) as usize) * 4
    }

    pub fn fits(&self, area: Rect) -> bool {
        area.valid()
            && self.width == area.width() as u32
            && self.height == area.height() as u32
            && self.bytes.len() == self.width as usize * self.height as usize * 4
    }

    /// Copy a physical rectangle between two possibly different desktop origins and strides.
    pub fn blit(&mut self, dst: Rect, src: &Self, origin: Rect, area: Rect) -> Result<()> {
        ensure!(
            self.fits(dst)
                && src.fits(origin)
                && dst.intersection(area) == Some(area)
                && origin.intersection(area) == Some(area),
            "画面尺寸已变化，请重新截图"
        );
        let stride = area.width() as usize * 4;
        for y in area.y..area.bottom {
            let start = src.offset(origin, area.x, y);
            let out = self.offset(dst, area.x, y);
            self.bytes[out..out + stride].copy_from_slice(&src.bytes[start..start + stride]);
        }
        Ok(())
    }

    /// Probe the interior to ignore window borders, caption bars and video controls.
    /// Black is only a reason to try another source, never evidence of protection.
    pub fn looks_blank(&self, origin: Rect, area: Rect) -> bool {
        if !self.fits(origin)
            || origin.intersection(area) != Some(area)
            || area.width() < 48
            || area.height() < 36
        {
            return false;
        }
        for row in 0..16 {
            let y = area.y + area.height() * (row + 4) / 23;
            for col in 0..24 {
                let x = area.x + area.width() * (col + 2) / 27;
                let i = self.offset(origin, x, y);
                if self.bytes[i..i + 3].iter().any(|&v| v > 3) {
                    return false;
                }
            }
        }
        true
    }

    pub fn redact(&mut self, scene: &Scene) {
        self.mask(scene.desktop, &scene.masks(scene.desktop))
    }
    pub fn mask(&mut self, area: Rect, masks: &[Rect]) {
        for r in masks.iter().filter_map(|r| r.intersection(area)) {
            for y in r.y..r.bottom {
                let start = self.offset(area, r.x, y);
                self.bytes[start..start + r.width() as usize * 4]
                    .as_chunks_mut::<4>()
                    .0
                    .fill([57, 46, 40, 255]);
                // A quiet diagonal texture distinguishes withheld pixels from a black app window.
                let phase = y.wrapping_add(r.x).rem_euclid(16) as usize;
                for i in ((15 - phase)..r.width() as usize).step_by(16) {
                    self.bytes[start + i * 4..start + i * 4 + 4]
                        .copy_from_slice(&[77, 64, 57, 255]);
                }
            }
        }
    }

    pub fn crop(&self, scene: &Scene, rect: Rect) -> Result<Self> {
        ensure!(
            scene.desktop.intersection(rect) == Some(rect),
            "选区超出桌面"
        );
        ensure!(!scene.covered(rect), "整个选区受系统保护，请调整范围");
        ensure!(
            scene
                .monitors
                .iter()
                .any(|m| m.intersection(rect).is_some()),
            "选区不在显示器内"
        );
        let width = rect.width() as u32;
        let height = rect.height() as u32;
        let stride = width as usize * 4;
        let mut bytes = Vec::with_capacity(stride * height as usize);
        for y in rect.y..rect.bottom {
            let start = self.offset(scene.desktop, rect.x, y);
            bytes.extend_from_slice(&self.bytes[start..start + stride]);
        }
        let mut output = Self {
            width,
            height,
            bytes,
        };
        output.mask(rect, &scene.masks(rect));
        Ok(output)
    }
}

#[derive(Clone)]
pub struct Snapshot {
    pub scene: Scene,
    pub bitmap: Bitmap,
    pub composed: Vec<Rect>,
}

#[cfg(test)]
mod tests {
    use super::*;
    const D: Rect = Rect::new(-2, -1, 2, 2);
    fn sample() -> Bitmap {
        Bitmap {
            width: 4,
            height: 3,
            bytes: (0..12u8).flat_map(|b| [b, 44, 77, 255]).collect(),
        }
    }

    #[test]
    fn patch_preserves_negative_origin_and_neighboring_pixels() {
        let part = Rect::new(-1, 0, 1, 2);
        let mut b = sample();
        let patch = Bitmap {
            width: 2,
            height: 2,
            bytes: [40, 50, 60, 255].repeat(4),
        };
        b.blit(D, &patch, part, part).unwrap();
        for (i, &p) in b.bytes.as_chunks::<4>().0.iter().enumerate() {
            if [5, 6, 9, 10].contains(&i) {
                assert_eq!(p, [40, 50, 60, 255]);
            } else {
                assert_eq!(p, [i as u8, 44, 77, 255]);
            }
        }
        assert!(b.blit(D, &patch, D, D).is_err());
        assert!(b.blit(D, &patch, part, D).is_err());
    }

    #[test]
    fn black_probe_ignores_borders_small_areas_and_normal_dark_themes() {
        let desk = Rect::new(-100, -60, 100, 60);
        let mut b = Bitmap {
            width: 200,
            height: 120,
            bytes: [0, 0, 0, 255].repeat(200 * 120),
        };
        b.bytes[..200 * 12 * 4].fill(255);
        assert!(b.looks_blank(desk, desk));
        assert!(!b.looks_blank(desk, Rect::new(0, 0, 12, 12)));
        b.bytes = [18, 16, 22, 255].repeat(200 * 120);
        assert!(!b.looks_blank(desk, desk));
        b.bytes.fill(255);
        assert!(!b.looks_blank(desk, desk));
    }

    #[test]
    fn cropped_rows_keep_stride_colors_and_dimensions() {
        let scene = Scene::new(D, vec![D], vec![]);
        let img = sample().crop(&scene, Rect::new(-1, 0, 1, 2)).unwrap();
        assert_eq!((img.width, img.height), (2, 2));
        assert_eq!(
            img.bytes,
            [
                5, 44, 77, 255, 6, 44, 77, 255, 9, 44, 77, 255, 10, 44, 77, 255
            ]
        );
        for bad in [Rect::new(-3, 0, 0, 1), Rect::new(1, 1, 1, 1)] {
            assert!(sample().crop(&scene, bad).is_err());
        }
    }

    #[test]
    fn protection_follows_z_order_and_masks_partial_overlap() {
        let front = Rect::new(-1, 0, 1, 2);
        let scene = Scene::new(
            D,
            vec![D],
            vec![
                Surface {
                    rect: front,
                    opaque: true,
                    ..Default::default()
                },
                Surface {
                    rect: D,
                    exclusion: Some(1),
                    opaque: true,
                    ..Default::default()
                },
            ],
        );
        assert_eq!(scene.hover(Point::default()), front);
        assert!(!scene.blocked(front));
        let mut b = sample();
        b.redact(&scene);
        assert_eq!(b.bytes[..4], [57, 46, 40, 255]);
        assert_eq!(b.crop(&scene, front).unwrap().bytes[0], 5);
        assert!(b.crop(&scene, Rect::new(-2, 0, -1, 2)).is_err());
        let partial = sample().crop(&scene, Rect::new(-2, 0, 1, 2)).unwrap();
        assert_eq!(&partial.bytes[..5], &[57, 46, 40, 255, 5]);
    }

    #[test]
    fn layered_order_assigns_each_pixel_to_only_the_first_visible_restriction() {
        let left = Rect::new(-2, -1, 0, 2);
        let right = Rect::new(0, -1, 2, 2);
        let small = Rect::new(-1, 0, 1, 2);
        let glass = Surface {
            rect: D,
            opaque: false,
            ..Default::default()
        };
        let foreground = Surface {
            rect: small,
            opaque: true,
            ..Default::default()
        };
        let first = Surface {
            rect: D,
            shape: vec![left, Rect::new(1, -1, 2, 2)],
            exclusion: Some(11),
            opaque: false,
            ..Default::default()
        };
        let last = Surface {
            rect: D,
            exclusion: Some(22),
            ..Default::default()
        };
        let scene = Scene::new(D, vec![left, right], vec![glass, foreground, first, last]);
        assert!(!scene.blocked(small));
        for y in D.y..D.bottom {
            for x in D.x..D.right {
                let p = Point::new(x, y);
                let owners: Vec<_> = scene
                    .protected
                    .iter()
                    .filter(|w| w.visible.iter().any(|r| r.contains(p)))
                    .map(|w| w.hwnd)
                    .collect();
                if small.contains(p) {
                    assert!(owners.is_empty());
                } else {
                    assert_eq!(owners, [if x == 0 { 22 } else { 11 }]);
                }
            }
        }
    }

    #[test]
    fn mask_phase_is_the_same_in_preview_and_output() {
        let area = Rect::new(-64, -12, 16, 28);
        let s = Scene::new(
            area,
            vec![area],
            vec![Surface {
                rect: Rect::new(-50, -9, 8, 14),
                exclusion: Some(1),
                ..Default::default()
            }],
        );
        let mut image = Bitmap {
            width: 80,
            height: 40,
            bytes: vec![255; 80 * 40 * 4],
        };
        image.redact(&s);
        let r = Rect::new(-55, -10, 11, 20);
        let crop = image.crop(&s, r).unwrap();
        for y in r.y..r.bottom {
            let from = image.offset(area, r.x, y);
            let to = crop.offset(r, r.x, y);
            let count = r.width() as usize * 4;
            assert_eq!(
                &image.bytes[from..from + count],
                &crop.bytes[to..to + count]
            );
        }
    }
    #[test]
    fn monitor_gap_cannot_be_exported_alone() {
        let scene = Scene::new(
            D,
            vec![Rect::new(-2, -1, 0, 2), Rect::new(1, 0, 2, 2)],
            vec![],
        );
        assert!(sample().crop(&scene, Rect::new(0, -1, 1, 1)).is_err());
        assert_eq!(scene.hover(Point::new(1, 1)), scene.monitors[1]);
    }
}
