//! Playback and export of a finished recording.
mod player;
use super::*;
use crate::ui::theme::Button;
use crate::video::{Format, Playback};

#[derive(Default)]
pub(super) struct Review {
    pub(super) format: Format,
    drag: Option<(Rect, bool)>,
    stream: Option<Playback>,
    frame: u32,
    audible: bool,
    received: bool,
}

impl Review {
    pub(super) fn stop(&mut self) {
        self.stream = None;
        self.drag = None;
    }
    fn playing(&self) -> bool {
        self.stream.as_ref().is_some_and(|p| p.playing)
    }
}

fn card(x: f32, y: f32, width: f32, height: f32) -> Div {
    at(x, y, width, height).flex().items_center()
}

fn surface(r: Rect, m: Mapping) -> Div {
    at(
        m.x(r.x),
        m.y(r.y),
        r.width() as f32 / m.scale,
        r.height() as f32 / m.scale,
    )
}

fn button(label: &'static str, glyph: Icon, style: Button) -> gpui::Stateful<Div> {
    div()
        .id(label)
        .aria_label(label)
        .h(px(38.))
        .px(px(14.))
        .rounded(px(10.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .keyboard_button(style, 1)
        .child(icon(glyph, 17., style.fg))
        .child(label)
}

impl Overlay {
    pub(super) fn review_key(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let Some(Product::Video(rec)) = &self.product else {
            return;
        };
        if e.is_held {
            return;
        }
        let position = self.review.frame;
        let end = rec.frames - 1;
        let play = self.review.playing();
        match e.keystroke.key.as_str() {
            "space" => self.play_pause(),
            "left" => self.seek(position.saturating_sub(5 * rec.rate.fps()), play),
            "right" => self.seek((position + 5 * rec.rate.fps()).min(end), play),
            "home" => self.seek(0, play),
            "end" => self.seek(end, false),
            "m" if rec.audio => self.toggle_audio(),
            _ => return,
        }
        cx.notify();
    }

    fn drag_review(&mut self, p: Point, cx: &mut Context<Self>) {
        if let Some((track, _)) = self.review.drag
            && let Some(Product::Video(r)) = &self.product
        {
            let fraction = ((p.x - track.x) as f32 / track.width().max(1) as f32).clamp(0., 1.);
            self.review.frame = (fraction * (r.frames - 1) as f32).round() as u32;
            cx.notify();
        }
    }

    pub(super) fn render_review(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let m = self.map(w);
        let screen = self.snap.scene.monitor(self.anchor);
        let sw = screen.width() as f32 / m.scale;
        let sh = screen.height() as f32 / m.scale;
        let width = (sw - if sw < 600. { 12. } else { 48. }).min(1440.);
        let height = (sh - if sh < 540. { 12. } else { 48. }).min(1040.);
        let x = m.x(screen.x) + (sw - width) / 2.;
        let y = m.y(screen.y) + (sh - height) / 2.;
        let header = 64.;
        let bottom = y + height - 68.;
        let area = Rect::between(
            m.physical(x + 12., y + header),
            m.physical(x + width - 12., bottom),
        );
        let stage = self.video_stage(area, w, cx);
        let Some(Product::Video(r)) = &self.product else {
            unreachable!()
        };
        let meta = format!(
            "{} × {}  ·  {} fps  ·  {}",
            r.size.0,
            r.size.1,
            r.rate.fps(),
            if r.audio { "含录音" } else { "无声" }
        );
        let back = match self.discard {
            Some(Exit::Close) => "丢弃并关闭",
            Some(_) => "确认丢弃",
            None => "返回重录",
        };
        let hint = "空格播放或暂停  ·  ← → 跳转 5 秒";
        let mut root = div()
            .relative()
            .size_full()
            .bg(rgb(p.base))
            .track_focus(&self.focus)
            .tab_group()
            .font(ui_font())
            .text_size(px(14.))
            .line_height(px(21.))
            .text_color(rgb(p.text))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                if this.review.drag.is_some() {
                    this.drag_review(this.point(w, e.position), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, e: &MouseUpEvent, w, cx| {
                    if this.review.drag.is_some() {
                        this.drag_review(this.point(w, e.position), cx);
                        if let Some((_, resume)) = this.review.drag.take() {
                            this.seek(this.review.frame, resume);
                        }
                        cx.notify();
                    }
                }),
            )
            .child(
                img(self.image.clone())
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Fill),
            )
            .child(div().absolute().size_full().bg(rgba(0x0c1025c9)))
            .child(
                at(x, y, width, height)
                    .rounded(px(19.))
                    .bg(rgb(p.panel))
                    .shadow_lg(),
            )
            .child(stage)
            .child(
                card(x + 20., y + 10., width - 40., 44.)
                    .gap(px(11.))
                    .child(
                        div()
                            .size(px(36.))
                            .rounded(px(11.))
                            .bg(rgb(p.base))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(Icon::Film, 20., p.accent)),
                    )
                    .child(
                        div()
                            .text_size(px(17.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("录屏预览"),
                    )
                    .when(width > 650., |s| {
                        s.child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(p.muted))
                                .child(meta),
                        )
                    }),
            );
        let report = r.report.clone();
        let issue = report.contains("受限")
            || report.contains("未录")
            || report.contains("无可用")
            || report.contains("失败")
            || report.contains("异常")
            || report.contains("移动");
        let report = format!("{report}  ·  {}", r.codec);
        let color = if issue { p.warning } else { p.muted };
        root = root.child(
            card(x + width - 234., y + 14., 214., 36.)
                .justify_end()
                .gap(px(8.))
                .child(
                    div()
                        .id("report")
                        .flex()
                        .items_center()
                        .rounded(px(8.))
                        .px(px(10.))
                        .h(px(32.))
                        .gap(px(6.))
                        .bg(rgb(if issue { p.warning_bg } else { p.base }))
                        .text_color(rgb(color))
                        .text_size(px(13.))
                        .child(icon(Icon::Shield, 16., color))
                        .child(if report.contains("无可用") {
                            "无可用画面"
                        } else if issue {
                            "有未录入画面"
                        } else {
                            "录制详情"
                        })
                        .help_tip(format!("帧统计   {report}")),
                )
                .child(self.close_button(34., cx)),
        );
        let footer = card(x + 18., bottom, width - 36., 68.)
            .gap(px(10.))
            .child(
                button(
                    back,
                    Icon::Back,
                    if self.discard.is_some() {
                        p.danger
                    } else {
                        p.secondary
                    },
                )
                .on_click(cx.listener(|this, _, w, cx| {
                    this.leave(this.discard.unwrap_or(Exit::Back), w, cx)
                })),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(13.))
                    .text_color(rgb(p.muted))
                    .pl(px(6.))
                    .when(width >= 820., |s| s.child(hint)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .p(px(3.))
                    .gap(px(2.))
                    .rounded(px(10.))
                    .bg(rgb(p.base))
                    .children(Format::ALL.into_iter().map(|format| {
                        let selected = self.review.format == format;
                        let style = if selected { p.selected } else { p.quiet };
                        div()
                            .id(format.label())
                            .aria_label(format.label())
                            .aria_toggled(selected.into())
                            .keyboard_button(style.pending(self.busy), 1)
                            .rounded(px(7.))
                            .h(px(32.))
                            .px(px(if width > 500. { 11. } else { 5. }))
                            .flex()
                            .items_center()
                            .text_size(px(13.))
                            .child(format.label())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.busy {
                                    this.review.format = format;
                                    this.error = None;
                                    cx.notify();
                                }
                            }))
                    })),
            )
            .child(
                button(
                    if self.busy { "保存中…" } else { "保存" },
                    Icon::Save,
                    p.primary.pending(self.busy),
                )
                .on_click(cx.listener(|this, _, w, cx| this.publish_product(Action::Save, w, cx))),
            );
        if let Some(msg) = self.error.as_deref().or(r.warning) {
            root = root.child(
                card(x + 24., y + header + 10., width - 48., 36.)
                    .justify_center()
                    .child(
                        div()
                            .rounded(px(10.))
                            .px(px(14.))
                            .py(px(7.))
                            .bg(rgb(p.warning_bg))
                            .text_color(rgb(p.warning))
                            .flex()
                            .gap(px(8.))
                            .items_center()
                            .text_size(px(13.))
                            .child(icon(Icon::Shield, 16., p.warning))
                            .child(msg.to_owned()),
                    ),
            );
        }
        root.child(footer)
    }
}
