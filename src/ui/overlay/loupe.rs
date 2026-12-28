//! The loupe only reads the frozen, already redacted desktop. It never enters the export.
use super::*;
use crate::{clipboard, store::Clip};
use gpui::{Bounds, ImageId, Task, canvas, fill, point, size};
use std::time::Duration;

// An odd number of rows and columns centers the pointer on one whole pixel.
const COLS: usize = 45;
const ROWS: usize = 29;
const ZOOM: f32 = 4.;
const VIEW_W: f32 = COLS as f32 * ZOOM;
const VIEW_H: f32 = ROWS as f32 * ZOOM;
const WIDTH: f32 = VIEW_W + 12.;
const HEIGHT: f32 = VIEW_H + 124.;
const GAP: f32 = 16.;
const OUTSIDE: u32 = 0x202020;

struct Sample {
    frame: ImageId,
    pointer: Point,
    pixels: Bitmap,
    color: u32,
}

impl Sample {
    fn new(snap: &Snapshot, frame: ImageId, pointer: Point) -> Self {
        let x = pointer.x - (COLS / 2) as i32;
        let y = pointer.y - (ROWS / 2) as i32;
        let area = Rect::new(x, y, x + COLS as i32, y + ROWS as i32);
        let mut pixels = Bitmap {
            width: COLS as u32,
            height: ROWS as u32,
            bytes: bgra(OUTSIDE).repeat(COLS * ROWS),
        };
        // Preserve the offset at edges, including gaps between staggered monitors.
        for screen in &snap.scene.monitors {
            if let Some(part) = screen.intersection(area) {
                pixels
                    .blit(area, &snap.bitmap, snap.scene.desktop, part)
                    .expect("monitor inside frozen desktop");
            }
        }
        let center = pixels.bytes.as_chunks::<4>().0[ROWS / 2 * COLS + COLS / 2];
        Self {
            frame,
            pointer,
            pixels,
            color: u32::from_le_bytes(center) & 0xffffff,
        }
    }

    fn value(&self, as_rgb: bool) -> String {
        if as_rgb {
            let [_, r, g, b] = self.color.to_be_bytes();
            format!("rgb({r}, {g}, {b})")
        } else {
            format!("#{:06X}", self.color)
        }
    }

    fn paint(&self, bounds: Bounds<gpui::Pixels>, w: &mut Window) {
        // Solid, pixel-snapped spans give nearest-neighbor zoom at any DPI without
        // filtering a texture or uploading a new GPU image on every mouse event.
        let step = bounds.size.width / COLS as f32;
        let pixels = self.pixels.bytes.as_chunks::<4>().0;
        for (y, row) in pixels.as_chunks::<COLS>().0.iter().enumerate() {
            let mut x = 0;
            for span in row.chunk_by(|a, b| a == b) {
                let origin = bounds.origin + point(step * x as f32, step * y as f32);
                let rect = Bounds::new(origin, size(step * span.len() as f32, step));
                w.paint_quad(fill(rect, rgb(u32::from_le_bytes(span[0]) & 0xffffff)));
                x += span.len();
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Loupe {
    sample: Option<Arc<Sample>>,
    as_rgb: bool,
    feedback: Option<(&'static str, Task<()>)>,
}

impl Loupe {
    fn sample(&mut self, snap: &Snapshot, frame: ImageId, p: Point) -> Arc<Sample> {
        if let Some(sample) = &self.sample
            && sample.pointer == p
            && sample.frame == frame
        {
            return sample.clone();
        }
        let sample = Arc::new(Sample::new(snap, frame, p));
        // A copy confirmation belongs to this pixel and this frozen frame only.
        self.feedback = None;
        self.sample = Some(sample.clone());
        sample
    }

    pub(super) fn toggle(&mut self) {
        self.as_rgb = !self.as_rgb;
        self.feedback = None;
    }
}

fn place(m: Mapping, screen: Rect, p: Point, avoid: &[Bounds<f32>]) -> (f32, f32, f32) {
    let (l, t, r, b) = (
        m.x(screen.x),
        m.y(screen.y),
        m.x(screen.right),
        m.y(screen.bottom),
    );
    let k = 1_f32.min((r - l) / WIDTH).min((b - t) / HEIGHT);
    let (width, height) = (WIDTH * k, HEIGHT * k);
    let sides = |pointer: f32, start: f32, end: f32, length: f32| {
        let after = pointer + GAP;
        let before = pointer - GAP - length;
        let limit = (end - length).max(start);
        let clamp = |v: f32| v.clamp(start, limit);
        if after <= limit || (before < start && end - pointer >= pointer - start) {
            [clamp(after), clamp(before)]
        } else {
            [clamp(before), clamp(after)]
        }
    };
    let [x, other_x] = sides(m.x(p.x), l, r, width);
    let [y, other_y] = sides(m.y(p.y), t, b, height);
    // A small selection can put the toolbar across both lower quadrants, with
    // too little space above the pointer. Try the controls' far edges as well.
    let quadrants = [(x, y), (other_x, y), (x, other_y), (other_x, other_y)];
    let edges = avoid.iter().flat_map(|control| {
        [
            (x, control.bottom() + 6.),
            (x, control.top() - height - 6.),
            (control.right() + 6., y),
            (control.left() - width - 6., y),
        ]
    });
    let clear = |&(left, top): &(f32, f32)| {
        let panel = Bounds::new(point(left, top), size(width, height));
        left >= l
            && top >= t
            && panel.right() <= r
            && panel.bottom() <= b
            && !panel.contains(&point(m.x(p.x), m.y(p.y)))
            && !avoid.iter().any(|control| panel.intersects(control))
    };
    let (x, y) = quadrants
        .into_iter()
        .find(clear)
        .or_else(|| {
            edges
                .filter(clear)
                .min_by_key(|(left, top)| ((left - x).abs() + (top - y).abs()).round() as i32)
        })
        .unwrap_or((x, y));
    (x, y, k)
}

impl Overlay {
    fn sample_color(&mut self) -> Arc<Sample> {
        self.loupe
            .sample(&self.snap, self.image.id, self.selection.pointer)
    }

    pub(super) fn copy_color(&mut self, w: &Window, cx: &mut Context<Self>) {
        let value = self.sample_color().value(self.loupe.as_rgb);
        let message = match clipboard::copy(native::hwnd(w), Clip::Text(value)) {
            Ok(()) => "已复制",
            Err(_) => "复制失败",
        };
        // Replacing the task cancels any earlier timeout.
        let clear = cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(850))
                .await;
            let _ = view.update(cx, |this, cx| {
                this.loupe.feedback = None;
                cx.notify();
            });
        });
        self.loupe.feedback = Some((message, clear));
        cx.notify();
    }

    pub(super) fn loupe_panel(
        &mut self,
        m: Mapping,
        bar: &Bar,
        notice: Option<Bounds<f32>>,
    ) -> Div {
        let sample = self.sample_color();
        let p = sample.pointer;
        let screen = self.snap.scene.monitor(p);
        let mut avoid = vec![Bounds::new(
            point(bar.label_x, bar.label_y),
            size(148., 27.),
        )];
        avoid.extend(notice);
        if !self.selection.dragging() && !self.editor.dragging() {
            let (x, y, k) = self.position_dock(m);
            avoid.push(Bounds::new(point(x, y), size(modes::DOCK_WIDTH * k, 46.)));
            if self.selection.chosen.is_some() {
                let (top, bottom) = bar.occupied(self.editor.tool != Tool::Select);
                avoid.push(Bounds::new(
                    point(bar.x, top),
                    size(bar.width, bottom - top),
                ));
            }
        }
        let (x, y, k) = place(m, screen, p, &avoid);
        let coords = format!("X: {}, Y: {}", p.x, p.y);
        let value = sample.value(self.loupe.as_rgb);
        let color = sample.color;
        let block = |x, y, width, height| at(x * k, y * k, width * k, height * k);
        let (mx, my) = (VIEW_W / 2., VIEW_H / 2.);
        let mut lens = block(6., 6., VIEW_W, VIEW_H).child(
            canvas(|_, _, _| (), move |bounds, _, w, _| sample.paint(bounds, w)).size_full(),
        );
        // Contrast on both light and dark samples. The inner 4×4 cell stays clear.
        for (offset, tint) in [(0., 0x101624aa), (-1., 0xffffffed)] {
            for (x, y, width, height) in [
                (0., my + offset, mx - 5., 1.),
                (mx + 5., my + offset, mx - 5., 1.),
                (mx + offset, 0., 1., my - 5.),
                (mx + offset, my + 5., 1., my - 5.),
            ] {
                lens = lens.child(block(x, y, width, height).bg(rgba(tint)));
            }
        }
        for (r, tint) in [(5., 0x101624), (4., ACCENT), (3., 0x101624)] {
            lens = lens.child(
                block(mx - r, my - r, 2. * r, 2. * r)
                    .border_1()
                    .border_color(rgb(tint)),
            );
        }
        let info = block(10., VIEW_H + 14., WIDTH - 20., 40.)
            .id("loupe")
            .role(gpui::Role::Label)
            .aria_label(format!("{coords}  {value}"))
            .aria_keyshortcuts("Shift F Control+C")
            .font_family("Consolas")
            .child(
                block(0., 4., 30., 30.)
                    .bg(rgb(color))
                    .rounded(px(7. * k))
                    .border_1()
                    .border_color(rgba(0xffffff66)),
            )
            .child(
                block(38., 0., WIDTH - 58., 21.)
                    .text_size(px(if self.loupe.as_rgb { 13. * k } else { 16. * k }))
                    .font_weight(FontWeight::BOLD)
                    .child(value),
            )
            .child(
                block(38., 20., WIDTH - 58., 18.)
                    .text_color(rgb(0xb5bed1))
                    .child(format!("X {}   Y {}", p.x, p.y)),
            );
        let hint = |y, key: &'static str, label: &'static str| {
            block(10., VIEW_H + y, WIDTH - 20., 24.)
                .flex()
                .items_center()
                .gap(px(10. * k))
                .child(
                    div()
                        .w(px(57. * k))
                        .rounded(px(5. * k))
                        .border_1()
                        .border_color(rgb(0x465064))
                        .bg(rgb(0x2b3345))
                        .text_center()
                        .font_family("Segoe UI")
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(key),
                )
                .child(
                    div()
                        .when(label == "已复制", |s| s.text_color(rgb(ACCENT)))
                        .when(label == "复制失败", |s| s.text_color(rgb(RED)))
                        .child(label),
                )
        };
        let feedback = self.loupe.feedback.as_ref().map(|(text, _)| *text);
        // No occlusion, cursor overrides or mouse handlers on the panel.
        at(x, y, WIDTH * k, HEIGHT * k)
            .bg(rgb(0x191f2e))
            .rounded(px(11. * k))
            .shadow_md()
            .text_color(rgb(0xf1f4fc))
            .text_size(px(12.5 * k))
            .line_height(px(18. * k))
            .whitespace_nowrap()
            .child(lens)
            .child(info)
            .child(block(10., VIEW_H + 58., WIDTH - 20., 1.).bg(rgb(0x363e50)))
            .child(
                hint(65., "Shift", "切换 HEX / RGB")
                    .id("loupe-format")
                    .role(gpui::Role::Label)
                    .aria_label("Shift 切换 HEX / RGB"),
            )
            .child(
                hint(92., "Ctrl + C", feedback.unwrap_or("复制颜色值"))
                    .id(if feedback.is_some() {
                        "loupe-feedback"
                    } else {
                        "loupe-copy"
                    })
                    .role(gpui::Role::Label)
                    .aria_label(feedback.unwrap_or("Ctrl + C 复制颜色值")),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        let desktop = Rect::new(-3, -2, 2, 1);
        Snapshot {
            scene: Scene::new(desktop, vec![desktop], vec![]),
            bitmap: Bitmap {
                width: 5,
                height: 3,
                bytes: (0..15).flat_map(|n| [n, 123, 58, 255]).collect(),
            },
            composed: vec![],
        }
    }

    #[test]
    fn corners_preserve_every_source_pixel_and_pad_the_rest() {
        let snap = snapshot();
        let desk = snap.scene.desktop;
        for x in [desk.x, desk.right - 1] {
            for y in [desk.y, desk.bottom - 1] {
                let sample = Sample::new(&snap, ImageId(1), Point::new(x, y));
                assert_eq!((sample.pixels.width, sample.pixels.height), (45, 29));
                for (i, &pixel) in sample.pixels.bytes.as_chunks::<4>().0.iter().enumerate() {
                    let col = x + (i % COLS) as i32 - 22;
                    let row = y + (i / COLS) as i32 - 14;
                    let expected = if desk.contains(Point::new(col, row)) {
                        [((row + 2) * 5 + col + 3) as u8, 123, 58, 255]
                    } else {
                        bgra(OUTSIDE)
                    };
                    assert_eq!(pixel, expected);
                }
            }
        }
    }

    #[test]
    fn format_switch_reuses_sample_until_pointer_or_frozen_frame_changes() {
        let mut snap = snapshot();
        snap.bitmap.bytes[..4].copy_from_slice(&bgra(0x3a7bd5));
        let mut loupe = Loupe::default();
        let p = Point::new(-3, -2);
        let sample = loupe.sample(&snap, ImageId(1), p);
        assert_eq!(sample.value(loupe.as_rgb), "#3A7BD5");
        loupe.toggle();
        let same = loupe.sample(&snap, ImageId(1), p);
        assert!(Arc::ptr_eq(&sample, &same));
        assert_eq!(same.value(loupe.as_rgb), "rgb(58, 123, 213)");
        loupe.toggle();
        snap.bitmap.bytes[..4].copy_from_slice(&bgra(0x000001));
        assert_eq!(loupe.sample(&snap, ImageId(2), p).value(false), "#000001");
        let next = loupe.sample(&snap, ImageId(2), Point::new(-2, -2));
        assert_eq!(next.value(false), "#3A7B01");
    }

    #[test]
    fn clears_the_toolbar_when_neither_diagonal_fits_above_it() {
        let desktop = Rect::new(50, 50, 1050, 730);
        let m = Mapping { desktop, scale: 1. };
        let dock = Bounds::new(point(295., 14.), size(410., 46.));
        let bar = Bounds::new(point(8., 196.), size(478., 48.));
        let (x, y, _) = place(m, desktop, Point::new(330, 235), &[dock, bar]);
        assert_eq!((x, y), (296., 250.));
    }

    #[test]
    fn placement_keeps_the_return_action_visible() {
        let desktop = Rect::new(0, 0, 900, 560);
        let m = Mapping { desktop, scale: 1. };
        let action = Bounds::new(point(234., 480.), size(432., 70.));
        let p = Point::new(420, 300);
        let (x, y, _) = place(m, desktop, p, &[action]);
        let panel = Bounds::new(point(x, y), size(WIDTH, HEIGHT));
        assert!(!panel.intersects(&action));
        assert!(!panel.contains(&point(420., 300.)));
    }

    #[test]
    fn stays_on_pointer_monitor_at_every_corner_and_dpi() {
        let screens = [Rect::new(-1920, -300, 0, 780), Rect::new(0, 0, 2560, 1440)];
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            let m = Mapping {
                desktop: Rect::new(-1920, -300, 2560, 1440),
                scale,
            };
            for screen in screens {
                for x in [screen.x, screen.right - 1] {
                    for y in [screen.y, screen.bottom - 1] {
                        let p = m.physical(m.x(x), m.y(y));
                        let (l, t, k) = place(m, screen, p, &[]);
                        assert_eq!(k, 1.);
                        assert_eq!(
                            l,
                            if x == screen.x {
                                m.x(x) + GAP
                            } else {
                                m.x(x) - GAP - WIDTH
                            }
                        );
                        assert_eq!(
                            t,
                            if y == screen.y {
                                m.y(y) + GAP
                            } else {
                                m.y(y) - GAP - HEIGHT
                            }
                        );
                        assert!(screen.contains(m.physical(l, t)));
                        assert!(screen.contains(m.physical(l + WIDTH, t + HEIGHT)));
                    }
                }
            }
        }
    }
}
