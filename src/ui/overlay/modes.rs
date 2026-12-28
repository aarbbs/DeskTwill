use super::*;

pub(super) const DOCK_WIDTH: f32 = 410.;
const MODES: [(Mode, &str, f32); 4] = [
    (Mode::Shot, "截图", 70.),
    (Mode::Scroll, "长图", 70.),
    (Mode::Video, "录屏", 70.),
    (Mode::Ocr, "提取文字", 98.),
];

impl Overlay {
    pub(super) fn switch(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.busy || self.editor.dragging() || self.editor.composing() {
            return;
        }
        if self.mode == mode {
            return;
        }
        self.editor.finish();
        self.editor.tool = Tool::Select;
        self.studio.reset();
        self.recording = crate::demo::Options {
            pointer: self.prefs.pointer,
            ..Default::default()
        };
        self.mode = mode;
        self.error = None;
        cx.notify();
    }
    pub(super) fn position_dock(&self, m: Mapping) -> (f32, f32, f32) {
        let screen = self.snap.scene.monitor(self.dock_anchor);
        let k = ((screen.width() as f32 / m.scale - 12.) / DOCK_WIDTH).clamp(0.5, 1.);
        let (left, right, top, bottom) = (
            m.x(screen.x) + 6.,
            m.x(screen.right) - 6.,
            m.y(screen.y) + 6.,
            m.y(screen.bottom) - 6.,
        );
        let (x, mut y) = self
            .dock
            .unwrap_or(((left + right - DOCK_WIDTH * k) / 2., top + 8.));
        // Keep the mode switcher out of the action rows at either screen edge.
        if self.handle_offset.is_none()
            && let Some(r) = self.selection.chosen
        {
            let bar = Bar::place(&self.snap.scene, m, r, self.anchor, self.flipped);
            let (a, b) = bar.occupied(
                self.mode == Mode::Video
                    || (self.mode == Mode::Shot && self.editor.tool != Tool::Select),
            );
            let (bx, a, bw, b) = if self.mode == Mode::Video {
                let (bx, y, w, h) = studio::place(
                    &bar,
                    self.snap.scene.monitor(self.anchor),
                    m,
                    self.studio.at,
                    self.studio.open,
                );
                (bx, y, w, y + h)
            } else {
                (bar.x, a, bar.width, b)
            };
            if x < bx + bw && x + DOCK_WIDTH * k > bx && y < b + 6. && y + 52. > a {
                y = if b + 58. <= bottom && (a - 52. < top || y <= top + 56.) {
                    b + 6.
                } else {
                    a - 52.
                };
            }
        }
        (
            x.clamp(left, (right - DOCK_WIDTH * k).max(left)),
            y.clamp(top, (bottom - 46.).max(top)),
            k,
        )
    }
    pub(super) fn move_dock(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((dx, dy)) = self.handle_offset {
            self.dock_anchor = self.point(w, e.position);
            if self.mode == Mode::Shot {
                self.selection.pointer = self.dock_anchor;
            }
            self.dock = Some((f32::from(e.position.x) - dx, f32::from(e.position.y) - dy));
            cx.notify();
        }
    }
    pub(super) fn mode_strip(&self, m: Mapping, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let (x, y, k) = self.position_dock(m);
        let grip = div()
            .flex()
            .flex_col()
            .gap(px(3.))
            .w(px(28. * k))
            .h_full()
            .items_center()
            .justify_center()
            .cursor(if self.handle_offset.is_some() {
                CursorStyle::ClosedHand
            } else {
                CursorStyle::OpenHand
            })
            .hover(|s| s.bg(rgb(p.stage)))
            .rounded(px(7.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.handle_offset =
                        Some((f32::from(e.position.x) - x, f32::from(e.position.y) - y));
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        let grip = grip.child(icon(Icon::Grip, 20., p.muted));
        let mut panel = at(x, y, DOCK_WIDTH * k, 46.)
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(14.))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_md()
            .gap(px(4. * k))
            .py(px(6.))
            .occlude()
            .cursor_default()
            .when_else(
                self.mode == Mode::Shot,
                |s| s.on_mouse_move(cx.listener(Self::motion)),
                |s| s.on_mouse_move(cx.listener(Self::move_dock)),
            )
            .on_mouse_up(MouseButton::Left, cx.listener(Self::up))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(grip);
        for (mode, text, width) in MODES {
            let active = mode == self.mode;
            let enabled = !self.busy && !self.editor.composing();
            let style = if !enabled {
                p.disabled.unfilled()
            } else if active {
                p.primary
            } else {
                p.quiet
            };
            panel = panel.child(
                div()
                    .id(("mode", mode as usize))
                    .aria_label(text)
                    .aria_selected(active)
                    .tooltip(move |_, cx| {
                        cx.new(|_| {
                            Tip(match mode {
                                Mode::Shot => "截图与标注 · F1　重试 · F5",
                                Mode::Scroll => "滚动截图 · F2",
                                Mode::Video => "录制选区 · F3",
                                Mode::Ocr => "本机提取文字 · F4",
                            })
                        })
                        .into()
                    })
                    .w(px(width * k))
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(9.))
                    .text_size(px((14. * k).max(11.)))
                    .button(style)
                    .when(active, |s| s.font_weight(FontWeight::SEMIBOLD))
                    .when(enabled, |s| {
                        s.on_click(cx.listener(move |this, _, _, cx| this.switch(mode, cx)))
                    })
                    .gap(px(6.))
                    .when(k > 0.8, |s| {
                        s.child(icon(
                            match mode {
                                Mode::Shot => Icon::Capture,
                                Mode::Video => Icon::Film,
                                Mode::Ocr => Icon::Scan,
                                Mode::Scroll => Icon::Roll,
                            },
                            17.,
                            style.fg,
                        ))
                    })
                    .child(text),
            );
        }
        panel.child(self.close_button(32. * k, cx))
    }

    pub(super) fn mode_actions(
        &self,
        bar: &Bar,
        blocked: bool,
        m: Mapping,
        cx: &mut Context<Self>,
    ) -> Div {
        if self.mode == Mode::Video {
            return self.video_settings(bar, m, cx);
        }
        let p = palette(cx);
        let enabled = !blocked && !self.busy;
        let ocr = self.mode == Mode::Ocr;
        let width = 244.;
        let title = if self.busy {
            "处理中…"
        } else {
            match self.mode {
                Mode::Scroll => "自动滚动",
                Mode::Video => "开始录屏",
                Mode::Ocr => "提取文字",
                _ => unreachable!(),
            }
        };

        let button = |s: &'static str| {
            div()
                .id(s)
                .h(px(32.))
                .px(px(9.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .text_size(px(13.))
                .child(s)
        };
        let mut row = at(bar.x + bar.width - width, bar.y, width, 46.)
            .rounded(px(12.))
            .shadow_md()
            .bg(rgb(p.panel))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(5.))
            .cursor_default()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                button("取消")
                    .button(p.dismiss)
                    .on_click(cx.listener(|this, _, w, cx| this.command(Action::Cancel, w, cx))),
            );
        if ocr {
            row = row.child(
                button(self.language.label())
                    .tooltip(|_, cx| cx.new(|_| Tip("切换识别语言")).into())
                    .button(if self.busy { p.disabled } else { p.secondary })
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.busy {
                            this.language = this.language.next();
                            cx.notify();
                        }
                    })),
            );
        } else {
            row = row.child(
                button("手动滚动")
                    .button(if enabled { p.secondary } else { p.disabled })
                    .when(enabled, |s| {
                        s.on_click(cx.listener(|this, _, w, cx| this.start_live(w, cx)))
                    }),
            );
        }
        row.child(
            button(title)
                .button(if enabled { p.primary } else { p.disabled })
                .when(enabled, |s| {
                    s.on_click(cx.listener(|this, _, w, cx| {
                        if this.mode == Mode::Ocr {
                            this.start_ocr(w, cx)
                        } else {
                            this.start_capture(true, w, cx)
                        }
                    }))
                }),
        )
    }
}
