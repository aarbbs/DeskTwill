//! A range-anchored strip with a collapsible, local rehearsal surface.
use super::*;
use crate::demo::{Effects as SceneEffects, Mouse, pad::Pad};
use crate::video::Rate;
use std::time::Instant;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum Drawer {
    #[default]
    Closed,
    Effects,
    Rates,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Control {
    Start,
    Mic,
    Pointer,
    Clicks,
    Keys,
    Effects,
    Color,
    Size,
    Position,
    Rates,
    Rate(Rate),
}
use Control::*;

pub(super) fn toggle_icon(glyph: Icon, enabled: bool, p: &Palette) -> Div {
    div()
        .relative()
        .size(px(21.))
        .flex_none()
        .child(icon(
            glyph,
            21.,
            if enabled { p.selected.fg } else { p.muted },
        ))
        .when(!enabled, |v| {
            v.child(icon(Icon::Slash, 21., p.error).absolute().top_0().left_0())
        })
}

#[derive(Default)]
pub(super) struct Studio {
    pub drawer: Drawer,
    pub image: Option<Arc<RenderImage>>,
    pub grab: Option<(f32, f32)>,
    pub at: Option<(f32, f32)>,
    pub pad: Arc<Pad>,
    trial: SceneEffects,
    born: Option<Instant>,
    example: Option<Instant>,
    sample_wave: bool,
    animate_until: u64,
    pointer: Mouse,
    pub slot: Option<Control>,
}
impl Studio {
    pub fn advance(&mut self, reverse: bool) {
        let mut order = vec![Mic, Pointer, Clicks, Keys, Effects, Rates];
        match self.drawer {
            Drawer::Closed => {}
            Drawer::Effects => order.extend([Color, Size, Position]),
            Drawer::Rates => order.extend(crate::video::Rate::ALL.map(Control::Rate)),
        }
        order.push(Start);
        let index = order
            .iter()
            .position(|item| Some(*item) == self.slot)
            .unwrap_or(order.len() - 1);
        let step = if reverse { order.len() - 1 } else { 1 };
        self.slot = Some(order[(index + step) % order.len()]);
    }

    pub fn height(&self, keys: bool) -> f32 {
        match self.drawer {
            Drawer::Closed if keys => 84.,
            Drawer::Closed => 60.,
            Drawer::Effects => 220.,
            Drawer::Rates => 108.,
        }
    }

    pub fn reset(&mut self) {
        self.pad.clear();
        self.trial = SceneEffects::default();
        self.pointer = Mouse::default();
        self.drawer = Drawer::Closed;
        self.at = None;
        self.grab = None;
        self.example = None;
        self.slot = None;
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
    h: f32,
) -> (f32, f32, f32, f32) {
    let w = (viewer.width() as f32 / m.scale - 16.).min(428.);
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
        let o = self.recording;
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
            self.studio.trial = SceneEffects::default();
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
    pub(super) fn studio_toggle(&mut self, control: Control) {
        self.studio.pad.clear();
        self.error = None;
        let time = self.studio.time();
        self.studio.animate_until = time + 1850;
        let o = &mut self.recording;
        let drawer = &mut self.studio.drawer;
        match control {
            Start => return,
            Effects => {
                *drawer = if *drawer == Drawer::Effects {
                    Drawer::Closed
                } else {
                    Drawer::Effects
                }
            }
            Rates => {
                *drawer = if *drawer == Drawer::Rates {
                    Drawer::Closed
                } else {
                    Drawer::Rates
                }
            }
            Rate(rate) => {
                o.rate = rate;
                *drawer = Drawer::Closed;
                self.studio.slot = None;
            }
            Mic => o.microphone = !o.microphone,
            Pointer => o.pointer = !o.pointer,
            Clicks => o.clicks = !o.clicks,
            Keys => o.keys = !o.keys,
            Color => o.warm = !o.warm,
            Size => o.large = !o.large,
            Position => o.top = !o.top,
        }
        if matches!(control, Keys | Position | Effects) {
            self.studio.example = Some(Instant::now());
        }
        if matches!(control, Clicks | Color | Size | Effects) {
            self.studio.sample_wave = true;
            self.studio.trial = SceneEffects::default();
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
        let (x, y, w, h) = place(
            bar,
            self.snap.scene.monitor(self.anchor),
            m,
            s.at,
            s.height(o.keys),
        );
        let k = w / 428.;
        let button =
            |control: Control, x: f32, y: f32, width: f32, title: &'static str, active: bool| {
                let style = if active { p.selected } else { p.secondary };
                at(x * k, y, width * k, 36.)
                    .id(title)
                    .aria_label(title)
                    .when(matches!(control, Effects | Rates), |v| {
                        v.aria_expanded(active)
                    })
                    .when(!matches!(control, Effects | Rates), |v| {
                        v.aria_toggled(active.into())
                    })
                    .when(
                        matches!(control, Mic | Pointer | Clicks | Keys | Effects),
                        |v| v.help_tip(title),
                    )
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.))
                    .rounded(px(9.))
                    .text_size(px(if k < 0.85 { 12. } else { 14. }))
                    .button(style)
                    .when(s.slot == Some(control), |v| {
                        v.border_2().border_color(rgb(p.accent))
                    })
                    .on_click(cx.listener(move |this, _, _w, cx| {
                        #[cfg(all(test, feature = "visual-tests"))]
                        if matches!(control, Mic | Rate(_)) {
                            _w.render_to_image()
                                .unwrap()
                                .save(if control == Mic {
                                    ".local/previews/modes-default.png"
                                } else {
                                    ".local/previews/recording-rates.png"
                                })
                                .unwrap();
                        }
                        this.studio.slot = None;
                        this.studio_toggle(control);
                        cx.notify();
                    }))
            };
        let mut card = at(x, y, w, h)
            .rounded(px(15.))
            .bg(rgb(p.panel))
            .shadow_lg()
            .cursor_default()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_move(cx.listener(|this, e, _, cx| this.move_studio(e, cx)))
            .child(
                at(2., 4., 25. * k, 52.)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(CursorStyle::OpenHand)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.studio.grab =
                                Some((f32::from(e.position.x) - x, f32::from(e.position.y) - y));
                            cx.stop_propagation()
                        }),
                    )
                    .child(icon(Icon::Grip, 18., p.muted)),
            );
        for (index, (control, glyph, active, tip)) in [
            (
                Mic,
                Icon::Mic,
                o.microphone,
                if o.microphone {
                    "关闭麦克风"
                } else {
                    "录制默认麦克风"
                },
            ),
            (Pointer, Icon::Select, o.pointer, "将鼠标指针录入视频"),
            (Clicks, Icon::Click, o.clicks, "显示并录制鼠标点击环"),
            (
                Keys,
                Icon::Keys,
                o.keys,
                "显示并录制选区内应用的快捷键，普通输入除外",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            card = card.child(
                button(control, 28. + index as f32 * 42., 12., 37., tip, active)
                    .child(toggle_icon(glyph, active, p)),
            );
        }
        let effects = s.drawer == Drawer::Effects;
        let rates = s.drawer == Drawer::Rates;
        card = card
            .child(
                button(Effects, 196., 12., 37., "效果样式与试用", effects).child(icon(
                    Icon::Tune,
                    19.,
                    if effects { p.selected.fg } else { p.text },
                )),
            )
            .child(
                button(Rates, 239., 12., 74., "选择录制帧率", rates)
                    .child(format!("{} fps", o.rate.fps()))
                    .when(k > 0.85, |v| {
                        v.child(icon(
                            if rates { Icon::Up } else { Icon::Down },
                            14.,
                            p.muted,
                        ))
                    }),
            )
            .child(
                at(320. * k, 11., 98. * k, 38.)
                    .id("start")
                    .aria_label("开始录制")
                    .rounded(px(10.))
                    .button(p.danger)
                    .when(s.slot == Some(Start), |v| {
                        v.border_2().border_color(rgb(p.text))
                    })
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .child(div().size(px(10.)).rounded_full().bg(rgb(p.danger.fg)))
                    .child(if k < 0.86 { "开始" } else { "开始录制" })
                    .on_click(cx.listener(|this, _, w, cx| this.start_live(w, cx))),
            );
        let hint = |label: &'static str| {
            at(14. * k, 54., 400. * k, 24.)
                .text_size(px(12.))
                .text_color(rgb(p.muted))
                .flex()
                .items_center()
                .justify_center()
                .child(label)
        };
        if rates {
            for (i, (rate, name)) in crate::video::Rate::ALL
                .into_iter()
                .zip(["15 fps", "24 fps", "30 fps", "60 fps"])
                .enumerate()
            {
                card = card.child(
                    button(
                        Rate(rate),
                        12. + i as f32 * 102.,
                        60.,
                        96.,
                        name,
                        o.rate == rate,
                    )
                    .child(name),
                );
            }
            return card;
        }
        if !effects {
            return card.when(o.keys, |v| {
                v.child(hint("选区内的快捷键会写入视频，普通输入除外"))
            });
        }
        card = card.child(hint(if s.pad.active() {
            "请试按单键或组合键 · Esc 退出试键"
        } else if o.keys {
            "快捷键会写入视频 · 点击下方试键"
        } else if o.clicks {
            "在下方试点鼠标左右键或拖动"
        } else {
            "点击上方图标开启点击环或按键显示"
        }));
        let mut trial = at(14. * k, 81., 400. * k, 78.)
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
                (f32::from(position.y) - y - 81.) as i32,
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
        card.child(trial)
            .child(
                button(Color, 14., 170., 130., "交换左右键颜色", o.warm).child(if o.warm {
                    "左橙 · 右蓝"
                } else {
                    "左蓝 · 右橙"
                }),
            )
            .child(
                button(Size, 150., 170., 128., "切换点击环大小", o.large).child(if o.large {
                    "大光环"
                } else {
                    "细光环"
                }),
            )
            .child(
                button(Position, 284., 170., 130., "切换键帽位置", o.top).child(if o.top {
                    "键帽在上"
                } else {
                    "键帽在下"
                }),
            )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tab_only_visits_visible_controls() {
        let mut studio = Studio::default();
        studio.advance(false);
        assert!(studio.slot == Some(Mic));
        studio.advance(true);
        assert!(studio.slot == Some(Start));
        studio.advance(true);
        assert!(studio.slot == Some(Rates));
        studio.drawer = Drawer::Rates;
        for rate in crate::video::Rate::ALL {
            studio.advance(false);
            assert!(studio.slot == Some(Rate(rate)));
        }
        studio.advance(false);
        assert!(studio.slot == Some(Start));
        studio.drawer = Drawer::Effects;
        studio.advance(true);
        assert!(studio.slot == Some(Position));
    }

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
                let bar = Bar::place(&scene, m, r, Point::new(r.x, r.y), false, Mode::Video);
                for at in [None, Some((-350., -50.)), Some((1000., 600.))] {
                    for height in [60., 84., 108., 220.] {
                        let (x, y, w, h) = place(&bar, v, m, at, height);
                        assert!(
                            v.contains(m.physical(x, y)) && v.contains(m.physical(x + w, y + h))
                        );
                    }
                }
            }
        }
    }
}
