//! GPUI rendering proofs. Set test scale before painting actual controls; no
//! interpolation of an earlier screenshot, no change to the Windows display DPI.
use super::*;
impl Overlay {
    pub(super) fn proof_key(&mut self, k: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if k == "f10" && self.editor.tool == Tool::Mosaic && self.proof == 0 {
            let file = if self.editor.dragging() {
                ".local/previews/mosaic-drag.png"
            } else {
                ".local/previews/mosaic-modes.png"
            };
            w.render_to_image().unwrap().save(file).unwrap();
            return true;
        }
        if k == "f10" && self.proof != 0 {
            let frame = w.render_to_image().unwrap();
            let (width, height) = (500 * self.proof / 100, 340 * self.proof / 100);
            let output = image::imageops::crop_imm(&frame, 0, 0, width, height).to_image();
            output
                .save(format!(".local/previews/dpi-{}.png", self.proof))
                .unwrap();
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
        let sample = "提取文字   DeskTwill 2026  ·  12:30  ·  42 px";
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
                    .child("中文与数字排版")
                    .child(format!("{}%", self.proof)),
            )
            .child(label(114., "基准"))
            .child(
                at(116., 114., 350., 32.)
                    .flex()
                    .items_center()
                    .font_family("Microsoft YaHei UI")
                    .text_size(px(13.))
                    .text_color(rgb(p.muted))
                    .child(sample),
            )
            .child(label(151., "v0.4"))
            .child(
                at(116., 151., 350., 32.)
                    .flex()
                    .items_center()
                    .child(sample),
            )
            .child(self.video_settings(&bar, m, cx))
    }
}
