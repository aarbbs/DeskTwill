use super::super::theme::Button;
use super::*;
use anyhow::{Result, ensure};
use gpui::{AnimationExt, SpringAnimation, SpringConfig};

#[derive(Clone, Copy)]
pub(super) enum Prompt {
    Welcome {
        login: bool,
        record: bool,
        limit: i64,
        remove: i64,
    },
    Close {
        remember: bool,
    },
}
#[derive(Clone, Copy)]
enum Choice {
    Login,
    Record,
    Limit(i64),
    Accept,
    Later,
    Remember,
    Exit,
    Tray,
    Cancel,
}

pub(super) fn toggle(on: bool, p: &Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .w(px(44.))
        .h(px(24.))
        .px(px(3.))
        .rounded_full()
        .bg(rgb(if on { p.accent } else { p.stage }))
        .border_1()
        .border_color(rgb(if on { p.accent } else { p.muted }))
        .group_hover("switch", |s| s.border_color(rgb(p.accent)))
        .child(
            div()
                .id("switch-thumb")
                .size(px(16.))
                .rounded_full()
                .bg(rgb(if on { p.panel } else { p.muted }))
                .shadow_sm()
                .group_hover("switch", |s| s.bg(rgb(if on { p.panel } else { p.accent })))
                .group_active("switch", |s| s.shadow(Vec::new()).opacity(0.82))
                .relative()
                .with_spring(
                    "switch-position",
                    SpringAnimation::new(SpringConfig::new(1600., 80., 1.))
                        .to(px(if on { 20. } else { 0. }))
                        .with_epsilon(0.2),
                    |thumb, left| thumb.left(left),
                ),
        )
}
pub(super) const LIMITS: [(i64, &str); 3] = [(25, "25 条"), (50, "50 条"), (100, "100 条")];

pub(super) fn segment_track(p: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .p(px(3.))
        .gap(px(2.))
        .rounded(px(10.))
        .bg(rgb(p.stage))
}
pub(super) fn segment(
    selected: bool,
    p: &Palette,
    make_button: impl FnOnce(Button) -> gpui::Stateful<Div>,
) -> gpui::Stateful<Div> {
    // Each control must register its hover and pressed styles only once.
    make_button(if selected { p.primary } else { p.quiet })
        .w(px(64.))
        .px_0()
        .h(px(30.))
        .rounded(px(7.))
        .aria_selected(selected)
        .text_size(px(13.))
        .when(selected, |b| {
            b.shadow_sm().font_weight(FontWeight::SEMIBOLD)
        })
}

impl Launcher {
    // The underlying page remains mounted, so modal controls have a separate
    // focus order. Tab and Shift+Tab must never enter the editor behind it.
    fn item(
        &self,
        label: &'static str,
        style: Button,
        action: Choice,
        cx: &Context<Launcher>,
    ) -> gpui::Stateful<Div> {
        let p = palette(cx);
        let slot = match action {
            Choice::Login | Choice::Remember => 0,
            Choice::Record | Choice::Exit => 1,
            Choice::Limit(n) => 2 + LIMITS.iter().position(|(limit, _)| *limit == n).unwrap(),
            Choice::Later => 5,
            Choice::Accept => 6,
            Choice::Tray => 2,
            Choice::Cancel => 3,
        };
        div()
            .id(label)
            .track_focus(&self.prompt_focus[slot])
            .aria_label(label)
            .tab_index(1)
            .button(style)
            .flex()
            .items_center()
            .justify_center()
            .h(px(34.))
            .px(px(15.))
            .rounded(px(8.))
            .focus_visible(|x| x.border_2().border_color(rgb(p.text)))
            .on_click(cx.listener(move |this, _, w, cx| this.choose(action, w, cx)))
    }
    pub(super) fn reveal_welcome(&self, w: &mut Window, cx: &mut Context<Self>) {
        if self.welcome_visible || !matches!(self.prompt, Some(Prompt::Welcome { .. })) {
            return;
        }
        cx.on_next_frame(w, |_, w, cx| {
            cx.spawn_in(w, async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(330))
                    .await;
                let _ = view.update(cx, |app, cx| {
                    app.welcome_visible = true;
                    cx.notify();
                });
            })
            .detach()
        });
        cx.notify();
    }
    pub(super) fn apply_options(&mut self, next: Options, cx: &mut Context<Self>) -> Result<()> {
        let changed = self.prefs.keys[0] != next.keys[0];
        if changed {
            ensure!(
                self.key.change(&next.keys[0]),
                "全局快捷键已被占用，请换一组按键"
            )
        }
        if self
            .library
            .database()
            .and_then(|db| next.save(db))
            .is_err()
        {
            if changed {
                self.key.change(&self.prefs.keys[0]);
            }
            anyhow::bail!("无法保存设置，请检查本地数据目录")
        }
        cx.set_global(next.capture);
        self.prefs = next;
        cx.notify();
        Ok(())
    }
    fn finish_setup(
        &mut self,
        login: bool,
        record: bool,
        limit: i64,
        remove: i64,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if login != self.login {
            desktop::set_login(login)
                .map_err(|_| anyhow::anyhow!("无法修改 Windows 登录项，请检查权限"))?;
            self.login = login;
        }
        let mut prefs = self.prefs.clone();
        prefs.onboarded = true;
        if let Some(consent) = plugins::pending(&prefs) {
            if consent.scope == plugins::HISTORY.scope
                && self.library.limit() != limit
                && let LimitChange::NeedsConfirmation(count) =
                    self.library.set_limit(limit, remove, cx)?
            {
                if let Some(Prompt::Welcome { remove, .. }) = &mut self.prompt {
                    *remove = count;
                }
                anyhow::bail!("历史记录数量已变化，请重新确认保留上限");
            }
            (consent.apply)(&mut self.library, record, cx)
                .map_err(|_| anyhow::anyhow!("无法更改插件权限，请检查本地数据目录"))?;
            prefs.reviewed.push(consent.scope.to_owned());
        }
        self.apply_options(prefs, cx)?;
        self.prompt = plugins::pending(&self.prefs).map(|p| Prompt::Welcome {
            login,
            record: (p.current)(&self.library),
            limit,
            remove: 0,
        });
        Ok(())
    }
    pub(super) fn request_close(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || matches!(self.prompt, Some(Prompt::Close { .. }))
            || !self.save_before_close(cx)
        {
            return;
        }
        self.settings.listening = None;
        self.prompt_error = None;
        match self.prefs.closing {
            Closing::Ask => {
                self.deferred_prompt = self.prompt.take();
                self.prompt = Some(Prompt::Close { remember: false });
                w.focus(&self.focus, cx);
                cx.notify()
            }
            choice => self.finish_close(choice, false, cx),
        }
    }
    fn finish_close(&mut self, choice: Closing, remember: bool, cx: &mut Context<Self>) {
        if !self.save_before_close(cx) {
            return;
        }
        if choice == Closing::Tray && !self.tray.hide() {
            self.prompt = Some(Prompt::Close { remember: false });
            self.prompt_error = Some("托盘不可用，窗口已保留。可选择退出程序。".into());
            cx.notify();
            return;
        }
        if remember
            && self
                .apply_options(
                    Options {
                        closing: choice,
                        ..self.prefs.clone()
                    },
                    cx,
                )
                .is_err()
        {
            self.prompt_error = Some("无法记住选择，请检查本地数据目录".into());
            self.prompt = Some(Prompt::Close { remember: false });
            self.tray.restore();
            cx.notify();
            return;
        }
        self.prompt = self.deferred_prompt.take();
        if choice == Closing::Exit {
            cx.quit()
        } else {
            cx.notify()
        }
    }
    fn choose(&mut self, choice: Choice, w: &mut Window, cx: &mut Context<Self>) {
        self.prompt_error = None;
        match (&mut self.prompt, choice) {
            (Some(Prompt::Welcome { login, .. }), Choice::Login) => *login = !*login,
            (Some(Prompt::Welcome { record, .. }), Choice::Record) => *record = !*record,
            (Some(Prompt::Welcome { limit, remove, .. }), Choice::Limit(n)) => {
                match self.library.database().and_then(|db| db.excess(n)) {
                    Ok(count) => {
                        *limit = n;
                        *remove = count;
                    }
                    Err(_) => self.prompt_error = Some("无法读取剪贴板历史，请重试".into()),
                }
            }
            (
                Some(Prompt::Welcome {
                    login,
                    record,
                    limit,
                    remove,
                }),
                Choice::Accept,
            ) => {
                let values = (*login, *record, *limit, *remove);
                if let Err(e) = self.finish_setup(values.0, values.1, values.2, values.3, cx) {
                    self.prompt_error = Some(e.to_string())
                }
            }
            (Some(Prompt::Close { remember }), Choice::Remember) => *remember = !*remember,
            (Some(Prompt::Close { remember }), Choice::Exit | Choice::Tray) => {
                let r = *remember;
                self.finish_close(
                    if matches!(choice, Choice::Exit) {
                        Closing::Exit
                    } else {
                        Closing::Tray
                    },
                    r,
                    cx,
                );
                return;
            }
            (_, Choice::Later | Choice::Cancel) => self.prompt = self.deferred_prompt.take(),
            _ => {}
        }
        if self.prompt.is_none() || matches!(choice, Choice::Cancel | Choice::Accept) {
            w.focus(&self.focus, cx);
        }
        cx.notify()
    }
    pub(super) fn prompt_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if e.is_held {
            return;
        }
        if matches!(self.prompt, Some(Prompt::Welcome { .. })) && !self.welcome_visible {
            return;
        }
        let m = e.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        match e.keystroke.key.as_str() {
            "escape" => self.choose(Choice::Cancel, w, cx),
            "tab" => {
                let order: &[usize] = match (self.prompt, plugins::pending(&self.prefs)) {
                    (Some(Prompt::Close { .. }), _) => &[0, 1, 2, 3],
                    (_, None) => &[0, 5, 6],
                    (_, Some(p)) if p.scope != plugins::HISTORY.scope => &[0, 1, 5, 6],
                    _ => &[0, 1, 2, 3, 4, 5, 6],
                };
                let active = order
                    .iter()
                    .position(|&slot| self.prompt_focus[slot].is_focused(w));
                let next = if m.shift {
                    active
                        .unwrap_or(0)
                        .checked_sub(1)
                        .unwrap_or(order.len() - 1)
                } else {
                    active.map_or(0, |i| (i + 1) % order.len())
                };
                w.focus(&self.prompt_focus[order[next]], cx)
            }
            "x" if matches!(self.prompt, Some(Prompt::Close { .. })) => {
                self.choose(Choice::Exit, w, cx)
            }
            "t" if matches!(self.prompt, Some(Prompt::Close { .. })) => {
                self.choose(Choice::Tray, w, cx)
            }
            "enter"
                if self.focus.is_focused(w)
                    && matches!(self.prompt, Some(Prompt::Welcome { .. })) =>
            {
                self.choose(Choice::Accept, w, cx)
            }
            _ => {}
        }
    }
    pub(super) fn prompt_view(&self, prompt: Prompt, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let button = |text, choice, style| self.item(text, style, choice, cx).child(text);
        let card = div()
            .flex()
            .flex_col()
            .bg(rgb(p.panel))
            .text_color(rgb(p.text))
            .border_1()
            .border_color(rgb(p.line))
            .rounded(px(16.))
            .shadow_lg();
        let row = |title: &'static str, subtitle: &'static str, on: bool, action| {
            self.item(title, p.quiet, action, cx)
                .h(px(65.))
                .px(px(8.))
                .w_full()
                .justify_between()
                .group("switch")
                .aria_toggled(on.into())
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .text_color(rgb(p.text))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title),
                        )
                        .child(
                            div()
                                .text_color(rgb(p.muted))
                                .text_size(px(12.))
                                .line_height(px(18.))
                                .child(subtitle),
                        ),
                )
                .child(toggle(on, p))
        };
        let line = || div().h(px(1.)).mx(px(8.)).bg(rgb(p.line));
        let error = |message: String| {
            div()
                .text_size(px(12.))
                .text_color(rgb(p.error))
                .child(message)
        };
        match prompt {
            Prompt::Welcome {
                login,
                record,
                limit,
                remove,
            } => {
                let permission = plugins::pending(&self.prefs);
                let history = permission.is_some_and(|c| c.scope == plugins::HISTORY.scope);
                let trimming = history && remove > 0;
                let mut counts = segment_track(p);
                for (n, t) in LIMITS {
                    counts = counts.child(segment(n == limit, p, |style| {
                        button(t, Choice::Limit(n), style)
                    }));
                }
                card.w(px(462.))
                    .px(px(24.))
                    .py(px(22.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(13.))
                            .mb(px(16.))
                            .child(
                                div()
                                    .size(px(40.))
                                    .rounded(px(12.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(gradient(0x7065ff, 0x4136c4))
                                    .child(icon(Icon::Mark, 29., 0xffffff)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::BOLD)
                                            .text_size(px(20.))
                                            .line_height(px(27.))
                                            .child("欢迎使用 DeskTwill"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .text_color(rgb(if trimming {
                                                p.warning
                                            } else {
                                                p.muted
                                            }))
                                            .child(if trimming {
                                                format!("确认后将删除最早的 {remove} 条历史记录，便签不受影响。")
                                            } else {
                                                "选择启动和记录偏好，之后可在设置中更改。".into()
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .mx(px(-8.))
                            .flex()
                            .flex_col()
                            .child(line())
                            .child(row(
                                "登录 Windows 时启动",
                                "登录后静默启动到系统托盘，不打开主窗口。",
                                login,
                                Choice::Login,
                            ))
                            .when_some(permission, |g, permission| {
                                g.child(line()).child(row(
                                    permission.title,
                                    permission.detail,
                                    record,
                                    Choice::Record,
                                ))
                            })
                            .when(history, |g| {
                                g.child(
                                    div()
                                        .h(px(43.))
                                        .px(px(8.))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(13.))
                                                .text_color(rgb(p.muted))
                                                .child("历史保留上限"),
                                        )
                                        .child(counts),
                                )
                            }),
                    )
                    .when_some(self.prompt_error.clone(), |s, e| {
                        s.child(error(e).mt(px(8.)))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(10.))
                            .mt(px(21.))
                            .child(button("稍后设置", Choice::Later, p.quiet))
                            .child(button("确认并开始", Choice::Accept, p.primary)),
                    )
            }
            Prompt::Close { remember } => {
                let check = div()
                    .size(px(16.))
                    .rounded(px(4.))
                    .border_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_color(rgb(if remember { p.accent } else { p.muted }))
                    .when(remember, |c| {
                        c.bg(rgb(p.accent)).child(icon(Icon::Check, 13., p.panel))
                    });
                card.w(px(384.))
                    .px(px(20.))
                    .py(px(17.))
                    .rounded(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_weight(FontWeight::BOLD)
                                    .text_size(px(17.))
                                    .line_height(px(25.))
                                    .child("关闭 DeskTwill？"),
                            )
                            .child(
                                self.item("取消", p.dismiss, Choice::Cancel, cx)
                                    .size(px(26.))
                                    .px_0()
                                    .tooltip(|_, cx| cx.new(|_| Tip("取消 · Esc")).into())
                                    .child(icon(Icon::Close, 16., p.muted)),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(6.))
                            .text_color(rgb(p.muted))
                            .text_size(px(13.))
                            .child(if self.library.recording {
                                "最小化到托盘后，快捷键和剪贴板记录仍可用。"
                            } else {
                                "最小化到托盘后，仍可使用全局截图快捷键。"
                            }),
                    )
                    .when_some(self.prompt_error.clone(), |s, e| {
                        s.child(error(e).mt(px(6.)))
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .mt(px(21.))
                            .gap(px(8.))
                            .text_size(px(13.))
                            .child(
                                self.item("记住我的选择", p.quiet, Choice::Remember, cx)
                                    .px(px(5.))
                                    .ml(px(-5.))
                                    .gap(px(7.))
                                    .aria_selected(remember)
                                    .tooltip(|_, cx| {
                                        cx.new(|_| Tip("可在「设置 · 常规」中更改")).into()
                                    })
                                    .child(check)
                                    .child("记住我的选择"),
                            )
                            .child(div().flex_1())
                            .child(
                                button("退出程序", Choice::Exit, p.secondary)
                                    .px(px(13.))
                                    .aria_keyshortcuts("X")
                                    .tooltip(|_, cx| cx.new(|_| Tip("退出程序 · X")).into()),
                            )
                            .child(
                                button("最小化到托盘", Choice::Tray, p.primary)
                                    .px(px(13.))
                                    .aria_keyshortcuts("T")
                                    .tooltip(|_, cx| cx.new(|_| Tip("最小化到托盘 · T")).into()),
                            ),
                    )
            }
        }
    }
}
