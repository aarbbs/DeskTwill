//! One premultiplied BGRA scene for the on-screen HUD, rehearsal and encoder.
pub mod hud;
pub mod pad;
use crate::{
    frame::Bitmap,
    geometry::{Point, Rect},
};
use pad::Keys;
use tiny_skia::{FillRule, Paint, PathBuilder, PixmapMut, Stroke, Transform};

#[derive(Default, Clone, Copy)]
pub struct Options {
    pub rate: crate::video::Rate,
    pub pointer: bool,
    pub clicks: bool,
    pub keys: bool,
    pub microphone: bool,
    pub warm: bool,
    pub large: bool,
    pub top: bool,
}
#[derive(Default, Clone, Copy)]
pub struct Mouse {
    pub cursor: Option<Point>,
    pub buttons: [bool; 2],
}
#[cfg(not(test))]
pub fn sample(area: Rect, opts: Options) -> Mouse {
    use windows_sys::Win32::{
        Foundation::POINT,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    };
    if !opts.pointer && !opts.clicks {
        return Mouse::default();
    }
    unsafe {
        let mut info = CURSORINFO {
            cbSize: size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if GetCursorInfo(&mut info) == 0 || info.flags != CURSOR_SHOWING {
            return Mouse::default();
        }
        let p = Point::new(info.ptScreenPos.x, info.ptScreenPos.y);
        if !area.contains(p) {
            return Mouse::default();
        }
        let hit = WindowFromPoint(POINT { x: p.x, y: p.y });
        let mut pid = 0;
        if hit.is_null()
            || GetWindowThreadProcessId(hit, &mut pid) == 0
            || (pid == std::process::id()
                && GetWindowLongW(hit, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT == 0)
        {
            return Mouse::default();
        }
        Mouse {
            cursor: Some(Point::new(p.x - area.x, p.y - area.y)),
            buttons: [VK_LBUTTON, VK_RBUTTON]
                .map(|vk| opts.clicks && GetAsyncKeyState(vk as i32) < 0),
        }
    }
}
#[cfg(test)]
pub fn sample(_: Rect, _: Options) -> Mouse {
    Mouse {
        cursor: Some(Point::new(205, 94)),
        buttons: [true, false],
    }
}

#[derive(Clone)]
pub struct Layer {
    pub badge: bool,
    pub rect: Rect,
    pub bitmap: Bitmap,
}
impl Layer {
    fn empty(rect: Rect) -> Self {
        let (width, height) = (rect.width() as u32, rect.height() as u32);
        Self {
            rect,
            badge: false,
            bitmap: Bitmap {
                width,
                height,
                bytes: vec![0; (width * height * 4) as usize],
            },
        }
    }
    fn canvas(&mut self) -> PixmapMut<'_> {
        PixmapMut::from_bytes(
            &mut self.bitmap.bytes,
            self.bitmap.width,
            self.bitmap.height,
        )
        .unwrap()
    }
    pub fn blend(&self, dst: &mut Bitmap) {
        for (y, row) in self
            .bitmap
            .bytes
            .chunks_exact(self.bitmap.width as usize * 4)
            .enumerate()
        {
            let i = ((self.rect.y as usize + y) * dst.width as usize + self.rect.x as usize) * 4;
            for (s, d) in row
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.bytes[i..i + row.len()].as_chunks_mut::<4>().0)
            {
                let inv = 255 - u16::from(s[3]);
                for k in 0..3 {
                    d[k] = s[k].saturating_add(((u16::from(d[k]) * inv + 127) / 255) as u8)
                }
            }
        }
    }
}

struct Ripple {
    center: Point,
    right: bool,
    down: u64,
    released: Option<u64>,
}
#[derive(Default)]
pub struct Effects {
    waves: Vec<Ripple>,
    wait_for_up: bool,
    pointer: Option<Point>,
}
impl Effects {
    pub fn reset_after_gap(&mut self) {
        *self = Self {
            wait_for_up: true,
            ..Self::default()
        };
    }
    pub fn mouse(&mut self, s: Mouse, now: u64) {
        if self.wait_for_up {
            if s.cursor.is_none() || s.buttons.contains(&true) {
                return;
            }
            self.wait_for_up = false;
        }
        self.pointer = s.cursor;
        let Some(p) = s.cursor else {
            self.waves.clear();
            return;
        };
        self.waves
            .retain(|r| r.released.is_none_or(|t| now.saturating_sub(t) < 450));
        for (i, down) in s.buttons.into_iter().enumerate() {
            let right = i == 1;
            if let Some(r) = self
                .waves
                .iter_mut()
                .find(|r| r.right == right && r.released.is_none())
            {
                r.center = p;
                if !down {
                    r.released = Some(now)
                }
            } else if down {
                if self.waves.len() >= 8 {
                    self.waves.remove(0);
                }
                self.waves.push(Ripple {
                    center: p,
                    right,
                    down: now,
                    released: None,
                })
            }
        }
    }
    pub fn layers(&self, w: u32, h: u32, o: Options, keys: &Keys, ms: u64) -> Vec<Layer> {
        let bounds = Rect::new(0, 0, w as i32, h as i32);
        let scale = (w.min(h) as f32 / 360.).clamp(0.78, 1.8);
        let mut out = Vec::new();
        if o.clicks {
            for r in &self.waves {
                let t = r.released.map(|v| ms.saturating_sub(v) as f32 / 450.);
                if t.is_some_and(|n| n >= 1.) {
                    continue;
                }
                let fade = t.map_or(1., |n| (1. - n).powf(1.4));
                let press = (ms.saturating_sub(r.down) as f32 / 110.).min(1.);
                let k = scale * if o.large { 1.45 } else { 1. };
                let base = 14. + 8. * (1. - press).powi(2);
                let radius = k * t.map_or(base, |n| base + (40. - base) * (1. - (1. - n).powi(3)));
                let p = r.center;
                let d = (radius + 5. * k).ceil() as i32;
                let Some(rect) =
                    bounds.intersection(Rect::new(p.x - d, p.y - d, p.x + d + 1, p.y + d + 1))
                else {
                    continue;
                };
                let mut layer = Layer::empty(rect);
                let mut canvas = layer.canvas();
                let (x, y) = ((p.x - rect.x) as f32, (p.y - rect.y) as f32);
                let mut ink = Paint::default();
                let [red, g, b] = if r.right ^ o.warm {
                    [255, 119, 73]
                } else {
                    [62, 222, 255]
                };
                let ring = PathBuilder::from_circle(x, y, radius).unwrap();
                for (width, c, a) in [
                    (3.8, [13, 23, 54], 170.),
                    (2.05, [red, g, b], 255.),
                    (0.65, [255; 3], 200.),
                ] {
                    ink.set_color_rgba8(c[2], c[1], c[0], (a * fade) as u8);
                    canvas.stroke_path(
                        &ring,
                        &ink,
                        &Stroke {
                            width: width * scale.min(1.35),
                            ..Default::default()
                        },
                        Transform::identity(),
                        None,
                    );
                }
                for (size, opacity) in [(12., 28.), (8., 42.), (5., 95.), (2.5, 170.)] {
                    let center = PathBuilder::from_circle(x, y, size * k).unwrap();
                    ink.set_color_rgba8(b, g, red, (opacity * fade) as u8);
                    canvas.fill_path(
                        &center,
                        &ink,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
                out.push(layer);
            }
        }
        if o.keys
            && let Some(cap) = keycaps(bounds, scale, keys, o.top)
        {
            out.push(cap)
        }
        out
    }
    // The desktop already has a hardware pointer. Draw its proxy in the file only.
    pub fn pointer(&self, b: &mut Bitmap) {
        let Some(p) = self.pointer else { return };
        let scale = (b.width.min(b.height) as f32 / 360.).clamp(0.75, 1.8);
        let mut path = PathBuilder::new();
        path.move_to(p.x as f32, p.y as f32);
        for (x, y) in [
            (2., 24.),
            (8., 18.),
            (13., 28.),
            (18., 25.),
            (13., 16.),
            (21., 16.),
        ] {
            path.line_to(p.x as f32 + x * scale, p.y as f32 + y * scale);
        }
        path.close();
        let path = path.finish().unwrap();
        let mut ink = Paint::default();
        let mut canvas = PixmapMut::from_bytes(&mut b.bytes, b.width, b.height).unwrap();
        ink.set_color_rgba8(255, 255, 255, 255);
        canvas.stroke_path(
            &path,
            &ink,
            &Stroke {
                width: 3.5 * scale,
                ..Default::default()
            },
            Transform::identity(),
            None,
        );
        ink.set_color_rgba8(56, 36, 24, 255);
        canvas.fill_path(&path, &ink, FillRule::Winding, Transform::identity(), None);
    }
}
fn keycaps(bounds: Rect, scale: f32, keys: &Keys, top: bool) -> Option<Layer> {
    use crate::annotation::{Layout, sample_text};
    if keys.caps.is_empty() || keys.fade <= 0. {
        return None;
    }
    let labels: Vec<_> = keys
        .caps
        .iter()
        .map(|cap| {
            if cap.count > 1 {
                format!("{} ×{}", cap.name, cap.count)
            } else {
                cap.name.to_string()
            }
        })
        .collect();
    for px in (10..=(20. * scale) as i32).rev() {
        let layouts = labels
            .iter()
            .map(|name| Layout::new(Point::default(), name, px))
            .collect::<anyhow::Result<Vec<_>>>()
            .ok()?;
        let pad = (px / 2).max(4);
        let gap = 4;
        let widths: Vec<_> = layouts
            .iter()
            .map(|l| l.bounds.width().max(px) + pad * 2)
            .collect();
        let width = widths.iter().sum::<i32>() + gap * (widths.len() as i32 - 1);
        let height = layouts[0].height + pad + 5;
        if width + 6 > bounds.width() || height + 6 > bounds.height() {
            continue;
        }
        let x = (bounds.width() - width) / 2;
        let edge = (pad * 2).min((bounds.height() - height) / 2);
        let y = if top {
            edge
        } else {
            bounds.height() - edge - height
        };
        let mut layer = Layer::empty(Rect::new(x, y, x + width, y + height));
        layer.badge = true;
        let mut offset = 0;
        for (i, c) in keys.caps.iter().enumerate() {
            let w = widths[i];
            let dy = if c.up { 0 } else { 2 };
            for row in dy..height {
                let r = pad.min(9);
                let d = (r - (row - dy).min(height - 1 - row)).max(0);
                let inset = r - ((r * r - d * d) as f32).sqrt().round() as i32;
                let start = (row * width + offset + inset) as usize;
                let color = if row >= height - 3 {
                    [125, 228, 206, 255]
                } else if c.up {
                    [97, 79, 70, 255]
                } else {
                    [63, 39, 28, 255]
                };
                layer.bitmap.bytes.as_chunks_mut::<4>().0[start..start + (w - 2 * inset) as usize]
                    .fill(color);
            }
            let at = Point::new(offset + (w - layouts[i].bounds.width()) / 2, dy + pad / 2);
            sample_text(
                &mut layer.bitmap,
                Rect::new(0, 0, width, height),
                at,
                &labels[i],
                px,
                0xffffff,
            )
            .ok()?;
            offset += w + gap;
        }
        for v in &mut layer.bitmap.bytes {
            *v = (*v as f32 * keys.fade).round() as u8
        }
        return Some(layer);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_held_click_replayed_across_gap() {
        let mut state = Effects::default();
        let mut mouse = Mouse {
            cursor: Some(Point::new(10, 10)),
            buttons: [true, false],
        };
        state.mouse(mouse, 0);
        assert_eq!(state.waves.len(), 1);
        state.reset_after_gap();
        state.mouse(mouse, 1000);
        assert!(state.waves.is_empty());
        mouse.buttons[0] = false;
        state.mouse(mouse, 1200);
        mouse.buttons[0] = true;
        state.mouse(mouse, 1300);
        assert_eq!(state.waves.len(), 1);
    }
    #[test]
    fn hold_drag_double_tap_right_click_and_edge_clip() {
        let mut fx = Effects::default();
        let opts = Options {
            clicks: true,
            ..Default::default()
        };
        let mut at = Mouse {
            cursor: Some(Point::new(84, 60)),
            buttons: [true, false],
        };
        fx.mouse(at, 0);
        let frame = |fx: &Effects, t| fx.layers(180, 120, opts, &Keys::default(), t);
        assert!(frame(&fx, 0)[0].rect.width() > frame(&fx, 110)[0].rect.width());
        at.cursor = Some(Point::new(1, 0));
        fx.mouse(at, 120);
        assert_eq!(frame(&fx, 120)[0].rect.x, 0);
        at.buttons[0] = false;
        fx.mouse(at, 130);
        at.buttons = [true, true];
        fx.mouse(at, 155);
        assert_eq!(frame(&fx, 155).len(), 3);
        at.buttons = [false, false];
        fx.mouse(at, 160);
        assert!(frame(&fx, 611).is_empty());
        assert!(
            fx.layers(16, 16, Options::default(), &Keys::default(), 180)
                .is_empty()
        );
    }
}
