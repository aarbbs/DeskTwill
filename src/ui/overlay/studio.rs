//! A range-anchored strip with a collapsible, local rehearsal surface.
use super::*;
use crate::demo::{Effects, Mouse, pad::Pad};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Studio {
    pub open: bool,
    pub image: Option<Arc<RenderImage>>,
    pub grab: Option<(f32, f32)>,
    pub at: Option<(f32, f32)>,
    pub pad: Arc<Pad>,
    trial: Effects,
    born: Option<Instant>,
    example: Option<Instant>,
    sample_wave: bool,
    animate_until: u64,
    pointer: Mouse,
    pub slot: usize,
}
impl Studio {
    pub fn reset(&mut self) {
        self.pad.clear();
        self.trial = Effects::default();
        self.pointer = Mouse::default();
        self.open = false;
        self.at = None;
        self.grab = None;
        self.example = None;
        self.slot = 0;
    }
    fn time(&mut self) -> u64 {
        self.born
            .get_or_insert_with(Instant::now)
            .elapsed()
            .as_millis() as u64
    }
}
pub(super) fn place(
    bar: &Bar,
    viewer: Rect,
    m: Mapping,
    at: Option<(f32, f32)>,
    open: bool,
) -> (f32, f32, f32, f32) {
    let w = (viewer.width() as f32 / m.scale - 16.).min(428.);
    let h = if open { 248. } else { 60. };
    let (left, top) = (m.x(viewer.x) + 8., m.y(viewer.y) + 8.);
    let right = (m.x(viewer.right) - w - 8.).max(left);
    let bottom = (m.y(viewer.bottom) - h - 8.).max(top);
    let (a, b) = bar.occupied(true);
    let y = if bar.y == a { a } else { b - h };
    let (x, y) = at.unwrap_or((bar.x + bar.width - w, y));
    (x.clamp(left, right), y.clamp(top, bottom), w, h)
}
impl Overlay {
    pub(super) fn move_studio(&mut self, e: &MouseMoveEvent, cx: &mut Context<Self>) {
        if let Some((x, y)) = self.studio.grab {
            self.studio.at = Some((f32::from(e.position.x) - x, f32::from(e.position.y) - y));
            cx.notify();
        }
    }
    pub(super) fn rehearse(&mut self, w: &mut Window, p: &Palette) {
        let t = self.studio.time();
        let mut keys = self.studio.pad.snapshot();
        if let Some(age) = self.studio.example.map(|i| i.elapsed().as_millis()) {
            if age < 1800 && self.recording.keys {
                keys = crate::demo::pad::synthetic_chord();
                keys.fade = ((1800 - age) as f32 / 220.).min(1.);
            } else {
                self.studio.example = None
            }
        }
        let mut b = Bitmap {
            width: 400,
            height: 78,
            bytes: bgra(p.stage).repeat(400 * 78),
        };
        for y in (10..78).step_by(16) {
            for x in (10..400).step_by(16) {
                let i = (y * 400 + x) * 4;
                b.bytes[i..i + 4].copy_from_slice(&bgra(p.line));
            }
        }
        let mut o = self.recording;
        o.clicks = true;
        o.keys = true;
        for l in self.studio.trial.layers(400, 78, o, &keys, t) {
            l.blend(&mut b)
        }
        if let Some(old) = self.studio.image.replace(render_bitmap(b)) {
            let _ = w.drop_image(old);
        }
        if t < self.studio.animate_until
            || self.studio.pad.active()
            || self.studio.pointer.buttons.contains(&true)
        {
            w.request_animation_frame();
        }
    }
    fn try_mouse(
        &mut self,
        button: MouseButton,
        down: bool,
        p: Point,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.studio.example = None;
        if self.studio.sample_wave {
            self.studio.trial = Effects::default();
            self.studio.sample_wave = false;
        }
        self.error = None;
        self.studio.pointer.cursor = Some(p);
        self.studio.pointer.buttons[usize::from(button == MouseButton::Right)] = down;
        let t = self.studio.time();
        self.studio.animate_until = t + 510;
        self.studio.trial.mouse(self.studio.pointer, t);
        if down && self.recording.keys && !self.studio.pad.activate(native::hwnd(w)) {
            self.error = Some("请再次点击试用区取得焦点".into());
        }
        cx.notify();
    }
    pub(super) fn studio_toggle(&mut self, i: usize) {
        self.studio.pad.clear();
        self.error = None;
        let time = self.studio.time();
        self.studio.animate_until = time + 1850;
        let o = &mut self.recording;
        match i {
            0 => self.studio.open = !self.studio.open,
            1 => o.microphone = !o.microphone,
            2 => o.pointer = !o.pointer,
            3 => o.clicks = !o.clicks,
            4 => o.keys = !o.keys,
            5 => o.warm = !o.warm,
            6 => o.large = !o.large,
            _ => o.top = !o.top,
        }
        if i == 4 || i == 7 {
            self.studio.example = Some(Instant::now());
        }
        if matches!(i, 3 | 5 | 6) {
            self.studio.sample_wave = true;
            self.studio.trial = Effects::default();
            let mut mouse = Mouse {
                cursor: Some(Point::new(308, 44)),
                buttons: [true, false],
            };
            self.studio.trial.mouse(mouse, time);
            mouse.buttons[0] = false;
            self.studio.trial.mouse(mouse, time);
        }
    }
    pub(super) fn video_settings(&self, bar: &Bar, m: Mapping, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let s = &self.studio;
        let o = self.recording;
        let (x, y, w, h) = place(bar, self.snap.scene.monitor(self.anchor), m, s.at, s.open);
        let k = w / 428.;
        let r = self.selection.chosen.unwrap_or(self.snap.scene.desktop);
        let active = o.pointer || o.clicks || o.keys;
        let chip = |i: usize,
                    x: f32,
                    y: f32,
                    width: f32,
                    label: &'static str,
                    selected: bool,
                    glyph: Option<Icon>| {
            let style = if selected { p.selected } else { p.secondary };
            let glyph = if selected && (2..=4).contains(&i) {
                Some(Icon::Check)
            } else {
                glyph
            };
            at(x * k, y, width * k, 34.)
                .id(label)
                .when(i == 0, |a| a.aria_expanded(s.open))
                .when((1..=4).contains(&i), |a| a.aria_toggled(selected.into()))
                .tooltip(move |_, cx| {
                    cx.new(|_| {
                        Tip(match i {
                            0 => "展开试用区 · 左右键试点，按键台试键",
                            1 => "开始后使用默认麦克风，录制时可静音",
                            2 => "将箭头指针写入视频",
                            3 => "点击反馈实时可见并写入视频",
                            4 => "仅在手动聚焦按键台时显示，其他窗口不接收",
                            5 => "交换左击与右击的颜色",
                            6 => "切换点击环大小",
                            _ => "切换键帽在上方或下方显示",
                        })
                    })
                    .into()
                })
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .text_size(px(if k < 0.85 { 12. } else { 14. }))
                .rounded(px(10.))
                .button(style)
                .when(s.slot == i + 1, |a| {
                    a.border_2().border_color(rgb(p.accent))
                })
                .when_some(glyph.filter(|_| k > 0.80), |a, icon_id| {
                    a.child(icon(icon_id, 16., style.fg))
                })
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.studio_toggle(i);
                    cx.notify()
                }))
        };
        let card = at(x, y, w, h)
            .rounded(px(17.))
            .bg(rgb(p.panel))
            .shadow_lg()
            .cursor_default()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_move(cx.listener(|this, e, _, cx| this.move_studio(e, cx)))
            .child(
                at(4., 4., 139. * k, 52.)
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .cursor(CursorStyle::OpenHand)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.studio.grab =
                                Some((f32::from(e.position.x) - x, f32::from(e.position.y) - y));
                            cx.stop_propagation()
                        }),
                    )
                    .child(icon(Icon::Grip, 18., p.muted))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .text_color(rgb(p.text))
                            .text_size(px(if k < 0.85 { 11. } else { 14. }))
                            .line_height(px(19.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(p.muted))
                                    .child("区域录制"),
                            )
                            .child(format!("{} × {}", r.width(), r.height())),
                    ),
            )
            .child(chip(
                1,
                142.,
                13.,
                79.,
                if o.microphone { "录音开" } else { "静音" },
                o.microphone,
                Some(Icon::Mic),
            ))
            .child(chip(
                0,
                228.,
                13.,
                77.,
                if s.open { "收起" } else { "效果" },
                s.open || active,
                Some(Icon::Tune),
            ))
            .child(
                at(313. * k, 11., 104. * k, 38.)
                    .id("start")
                    .rounded(px(12.))
                    .button(p.danger)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .when(s.slot == 9, |a| a.border_2().border_color(rgb(p.text)))
                    .child(div().size(px(10.)).rounded_full().bg(rgb(p.danger.fg)))
                    .child("开始录制")
                    .on_click(cx.listener(|this, _, w, cx| this.start_live(w, cx))),
            );
        if !s.open {
            return card;
        }
        let mut trial = at(14. * k, 112., 400. * k, 78.)
            .bg(rgb(p.stage))
            .rounded(px(10.))
            .overflow_hidden()
            .cursor_crosshair()
            .when_some(s.image.clone(), |a, image| {
                a.child(img(image).size_full().object_fit(ObjectFit::Fill))
            });
        let point = move |position: gpui::Point<gpui::Pixels>| {
            Point::new(
                ((f32::from(position.x) - x) / k - 14.) as i32,
                (f32::from(position.y) - y - 112.) as i32,
            )
        };
        for button in [MouseButton::Left, MouseButton::Right] {
            trial = trial
                .on_mouse_down(
                    button,
                    cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                        this.try_mouse(button, true, point(e.position), w, cx);
                        cx.stop_propagation()
                    }),
                )
                .on_mouse_up(
                    button,
                    cx.listener(move |this, e: &MouseUpEvent, w, cx| {
                        this.try_mouse(button, false, point(e.position), w, cx);
                        cx.stop_propagation()
                    }),
                )
                .on_mouse_up_out(
                    button,
                    cx.listener(move |this, e: &MouseUpEvent, w, cx| {
                        if this.studio.pointer.buttons.contains(&true) {
                            this.try_mouse(button, false, point(e.position), w, cx)
                        }
                    }),
                );
        }
        trial = trial.on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, _| {
            if this.studio.pointer.buttons.contains(&true) {
                this.studio.pointer.cursor = Some(point(e.position));
                let t = this.studio.time();
                this.studio.trial.mouse(this.studio.pointer, t);
            }
        }));
        card.child(chip(
            2,
            14.,
            69.,
            95.,
            "指针",
            o.pointer,
            Some(Icon::Select),
        ))
        .child(chip(3, 115., 69., 111., "点击环", o.clicks, None))
        .child(chip(
            4,
            232.,
            69.,
            182.,
            if o.keys {
                "按键台 · 会入片"
            } else {
                "开启按键演示"
            },
            o.keys,
            Some(Icon::Keys),
        ))
        .child(trial)
        .child(
            at(22. * k, 117., 370. * k, 24.)
                .text_size(px(12.))
                .text_color(rgb(p.muted))
                .child(if o.keys {
                    if s.example.is_some() {
                        "Ctrl + S 示例 · 点此试键，录制时仅按键台接收"
                    } else if s.pad.active() {
                        "请试按单键或组合键 · Esc 退出试键"
                    } else {
                        "点此试键 · 录制时仅按键台聚焦才显示键名"
                    }
                } else {
                    "左右键试点或拖动 · 仅预览"
                }),
        )
        .child(chip(
            5,
            14.,
            199.,
            123.,
            if o.warm {
                "左橙  右蓝"
            } else {
                "左蓝  右橙"
            },
            false,
            None,
        ))
        .child(chip(
            6,
            144.,
            199.,
            120.,
            if o.large { "大光环" } else { "细光环" },
            false,
            None,
        ))
        .child(chip(
            7,
            271.,
            199.,
            143.,
            if o.top {
                "键帽在上"
            } else {
                "键帽在下"
            },
            false,
            None,
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn studio_remains_on_screen() {
        for scale in [1., 1.25, 1.5, 2.] {
            let v = Rect::new(-840, -360, 0, 440);
            let m = Mapping { desktop: v, scale };
            let scene = Scene::new(v, vec![v], vec![]);
            for r in [
                Rect::new(-840, -360, -824, -344),
                Rect::new(-16, 424, 0, 440),
                v,
            ] {
                let bar = Bar::place(&scene, m, r, Point::new(r.x, r.y), false);
                for at in [None, Some((-350., -50.)), Some((1000., 600.))] {
                    for open in [true, false] {
                        let (x, y, w, h) = place(&bar, v, m, at, open);
                        assert!(
                            v.contains(m.physical(x, y)) && v.contains(m.physical(x + w, y + h))
                        );
                    }
                }
            }
        }
    }
}
