//! GPUI rendering proofs. Set test scale before painting actual controls; no
//! interpolation of an earlier screenshot, no change to the Windows display DPI.
use super::*;
use crate::ui::{
    caret,
    text_field::FieldLayout,
    theme::{DARK, LIGHT},
};
use gpui::{Bounds, canvas, fill, point, size};

const CARET_X: [u32; 3] = [50, 190, 330];
const SAMPLE: &str = "中文 DeskTwill";

fn comparison(
    x: f32,
    y: f32,
    before: bool,
    p: &'static Palette,
    sample: &'static str,
    offset: usize,
) -> Div {
    let current = FieldLayout::default();
    let text = current.element(sample, None);
    at(x, y, 160., 32.)
        .bg(rgb(p.panel))
        .rounded(px(6.))
        .text_color(rgb(p.text))
        .text_size(px(15.))
        .line_height(px(24.))
        .child(at(12., 4., 136., 24.).child(text))
        .child(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, _| {
                    let position = current.position_for_index(offset).unwrap();
                    assert_eq!(
                        position.y,
                        current.position_for_index(sample.len()).unwrap().y
                    );
                    if before {
                        // Hold the text layout fixed and vary only the insertion stroke.
                        let mut old = w.pixel_snap_bounds(Bounds::new(
                            position + point(px(0.), px(3.)),
                            size(px(1.5), px(18.)),
                        ));
                        old.origin.x -= w.pixel_snap(old.size.width / 2.);
                        w.paint_quad(fill(old, rgb(p.accent)));
                    } else {
                        let line = caret::anchor(w, position, bounds, px(24.));
                        let stem = caret::stem(w, line, px(15.));
                        caret::paint(w, stem, p.caret);
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
}

// Draw a steady caret in the DPI fixture so the comparison is independent of
// window activation and blink phase on the background desktop.
fn caret_sample(x: u32, offset: usize, color: u32) -> Div {
    let layout = FieldLayout::default();
    let text = layout.element(SAMPLE, None);
    at(x as f32, 294., 128., 24.)
        .text_size(px(15.))
        .line_height(px(24.))
        .overflow_hidden()
        .child(text)
        .child(
            canvas(
                |_, _, _| (),
                move |mut bounds, _, w, _| {
                    let pos = layout.position_for_index(offset).unwrap();
                    let first = layout.position_for_index(0).unwrap();
                    let last = layout.position_for_index(SAMPLE.len()).unwrap();
                    assert_eq!(first.y, last.y);
                    let run = w.text_style().to_run(SAMPLE.len());
                    let base = w
                        .text_system()
                        .shape_line(SAMPLE.into(), px(15.), &[run], None);
                    assert!((last.x - first.x - base.width()).abs() < px(0.01));
                    assert_eq!(
                        layout.index_for_position(pos + point(px(0.1), px(12.))),
                        offset
                    );
                    let line = caret::anchor(w, pos, bounds, px(24.));
                    let stem = caret::stem(w, line, px(15.));
                    assert!(stem.size.height > px(0.) && stem.size.height <= line.size.height);
                    assert!(caret::stem(w, line, px(13.)).size.height <= stem.size.height);
                    assert!(stem.left() >= w.pixel_snap(bounds.left()));
                    assert!(stem.right() <= w.pixel_snap(bounds.right()) + px(0.001));
                    if offset == SAMPLE.len() {
                        // Also exercise a forced clip edge independently of the
                        // normal trailing space shown in the picture.
                        bounds.size.width = pos.x - bounds.left();
                        let clipped = caret::anchor(w, pos, bounds, px(24.));
                        assert_eq!(stem.size.width, clipped.size.width);
                        assert!(clipped.right() <= w.pixel_snap(bounds.right()) + px(0.001));
                    }
                    caret::paint(w, stem, color);
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full(),
        )
}

impl Overlay {
    pub(super) fn proof_key(&mut self, k: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if k == "f10" && self.ocr_field().is_some() {
            w.render_to_image()
                .unwrap()
                .save(if self.ocr_field().is_some_and(|field| field.editing()) {
                    ".local/previews/ocr-scroll.png"
                } else {
                    crate::ui::smoke::observed(16384);
                    ".local/previews/ocr-ready.png"
                })
                .unwrap();
            return true;
        }
        if k == "f10" && self.editor.tool == Tool::Mosaic && self.proof == 0 {
            let file = if self.editor.dragging() {
                ".local/previews/mosaic-drag.png"
            } else {
                ".local/previews/mosaic-modes.png"
            };
            w.render_to_image().unwrap().save(file).unwrap();
            return true;
        }
        if k == "f10" && self.mode == Mode::Shot && self.proof == 0 {
            w.render_to_image()
                .unwrap()
                .save(".local/previews/loupe.png")
                .unwrap();
            return true;
        }
        if k == "f10" && self.proof != 0 {
            let frame = w.render_to_image().unwrap();
            let (width, height) = (500 * self.proof / 100, 340 * self.proof / 100);
            let output = image::imageops::crop_imm(&frame, 0, 0, width, height).to_image();
            output
                .save(format!(".local/previews/dpi-{}.png", self.proof))
                .unwrap();
            if self.proof == 200 {
                image::imageops::crop_imm(&output, 56, 212, 888, 168)
                    .to_image()
                    .save(".local/previews/caret.png")
                    .unwrap();
            }
            let [_, r, g, b] = palette(cx).caret.to_be_bytes();
            let device = |v: u32| v * self.proof / 100;
            let is_caret = |x, y| output.get_pixel(x, y).0[..3] == [r, g, b];
            let widths = CARET_X.map(|x| {
                let columns = (device(x)..device(x + 128))
                    .filter(|&col| is_caret(col, device(306)))
                    .collect::<Vec<_>>();
                let center = columns[columns.len() / 2];
                let height = (device(294)..device(318))
                    .filter(|&row| is_caret(center, row))
                    .count() as u32;
                let line = Bounds::new(point(px(0.), px(0.)), size(px(1.), px(24.)));
                let expected = (f32::from(caret::stem(w, line, px(15.)).size.height)
                    * w.scale_factor())
                .round() as u32;
                assert_eq!(height, expected);
                columns.len()
            });
            println!(
                "{}% caret widths at start, middle and end: {widths:?}",
                self.proof
            );
            let expected = caret::system_width() as usize;
            assert_eq!(widths, [expected; 3]);
            println!("GPUI type proof {}% at {width} x {height}", self.proof);
            return true;
        }
        self.proof = match k {
            "f6" => 100,
            "f7" => 125,
            "f8" => 150,
            "f9" => 200,
            _ => return false,
        };
        self.mode = Mode::Video;
        self.dock = Some((45., 14.));
        self.selection.reset();
        w.set_scale_factor(self.proof as f32 / 100.);
        cx.notify();
        true
    }
    pub(super) fn render_proof(&self, w: &Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let m = self.map(w);
        let mut bar = Bar::place(
            &self.snap.scene,
            m,
            self.snap.scene.desktop,
            self.anchor,
            false,
            self.mode,
        );
        bar.x = 49.;
        bar.width = 402.;
        bar.y = 211.;
        let label = |y, text: &'static str| {
            at(49., y, 70., 32.)
                .flex()
                .items_center()
                .text_size(px(14.))
                .text_color(rgb(p.muted))
                .child(text)
        };
        div()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .font(ui_font())
            .text_size(px(14.))
            .line_height(px(21.))
            .text_color(rgb(p.text))
            .bg(rgb(p.base))
            .child(self.mode_strip(m, cx))
            .child(
                at(49., 76., 402., 34.)
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("文字输入光标")
                    .child(format!("{}%", self.proof)),
            )
            .child(label(114., "调整前"))
            .child(comparison(
                119.,
                114.,
                true,
                &LIGHT,
                "周五分享会",
                "周五分".len(),
            ))
            .child(comparison(291., 114., true, &DARK, SAMPLE, "中文 De".len()))
            .child(label(151., "调整后"))
            .child(comparison(
                119.,
                151.,
                false,
                &LIGHT,
                "周五分享会",
                "周五分".len(),
            ))
            .child(comparison(
                291.,
                151.,
                false,
                &DARK,
                SAMPLE,
                "中文 De".len(),
            ))
            .child(self.video_settings(&bar, m, cx))
            .children(
                CARET_X
                    .into_iter()
                    .zip([0, "中文 De".len(), SAMPLE.len()])
                    .map(|(x, offset)| caret_sample(x, offset, p.caret)),
            )
    }
}
