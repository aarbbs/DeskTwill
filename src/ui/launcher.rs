mod editor;
mod library;
mod plugins;
mod prompts;
mod settings;

use super::{
    Finish, Retry, Services, desktop,
    icons::{Icon, icon},
    options::{Closing, Options},
    overlay::{Mode, Overlay, TOOLS},
    theme::{ButtonStyle, Palette, Preference, Theme, Tip, palette},
    title, ui_font, updates,
};
use crate::{hotkey::Hotkey, native, store::Filter};
use gpui::{
    Context, Div, FocusHandle, FontWeight, KeyDownEvent, Render, RenderImage, Task, Window,
    WindowControlArea, WindowKind, WindowOptions, div, img, linear_color_stop, linear_gradient,
    prelude::*, px, rgb, rgba,
};
use library::{Command, Library};
use prompts::Prompt;
use settings::Settings;
use std::{sync::Arc, time::Duration};

pub(super) struct Launcher {
    prefs: Options,
    tray: desktop::Tray,
    settings: Settings,
    prompt: Option<Prompt>,
    prompt_focus: [FocusHandle; 7],
    welcome_visible: bool,
    deferred_prompt: Option<Prompt>,
    prompt_error: Option<String>,
    update: updates::State,
    login: bool,
    key: Hotkey,
    services: Services,
    focus: FocusHandle,
    busy: bool,
    message: Option<String>,
    failed: bool,
    retry: Option<Box<Retry>>,
    guide: bool,
    library: Library,
    artwork: Option<Arc<RenderImage>>,
    clear_message: Option<Task<()>>,
}

impl Launcher {
    pub(super) fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        services: Services,
        key: Hotkey,
        data_dir: Option<std::path::PathBuf>,
        prefs: Options,
    ) -> Self {
        #[cfg(test)]
        services.observe(window, cx, "launcher");
        Theme::watch(window, cx);
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |w, cx| {
            let _ = weak.update(cx, |this, cx| this.request_close(w, cx));
            false
        });
        let (tray, commands) = desktop::Tray::new(native::hwnd(window));
        cx.spawn_in(window, async move |view, cx| {
            while let Ok(cmd) = commands.recv().await {
                if view
                    .update_in(cx, |app, w, cx| {
                        if app.busy {
                            return;
                        }
                        if matches!(cmd, desktop::Action::Quit) {
                            if app.save_before_close(cx) {
                                cx.quit()
                            } else {
                                desktop::show(native::hwnd(w))
                            }
                            return;
                        }
                        desktop::show(native::hwnd(w));
                        if app.prompt.is_some() {
                            app.reveal_welcome(w, cx);
                            return;
                        }
                        match cmd {
                            desktop::Action::Notes => {
                                app.library_command(Command::Enter(&plugins::NOTES), w, cx)
                            }
                            desktop::Action::History => {
                                app.library_command(Command::Enter(&plugins::CLIPS), w, cx)
                            }
                            desktop::Action::Settings => app.open_settings(w, cx),
                            _ => {}
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let library = Library::new(data_dir, cx);
        let login = desktop::login();
        let prompt =
            (!prefs.onboarded || plugins::pending(&prefs).is_some()).then(|| Prompt::Welcome {
                login,
                record: plugins::pending(&prefs).is_some_and(|p| (p.current)(&library)),
                limit: library.limit(),
            });
        Self {
            tray,
            prefs,
            settings: Settings::default(),
            prompt,
            prompt_focus: std::array::from_fn(|_| cx.focus_handle()),
            welcome_visible: false,
            prompt_error: None,
            deferred_prompt: None,
            login,
            update: updates::State::Idle,
            key,
            services,
            focus,
            busy: false,
            message: None,
            failed: false,
            retry: None,
            guide: false,
            library,
            artwork: cx
                .svg_renderer()
                .render_single_frame(include_bytes!("../../assets/capture.svg"), 2.)
                .ok(),
            clear_message: None,
        }
    }

    pub(super) fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() {
            self.tray.restore();
            self.reveal_welcome(window, cx);
            return;
        }
        if self.settings.listening.is_some() {
            return;
        }
        self.start_mode(Mode::Shot, window, cx)
    }

    fn start_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.prompt.is_some()
            || self.library.confirming()
            || !self.save_before_close(cx)
        {
            return;
        }
        #[cfg(all(test, feature = "visual-tests"))]
        if self.retry.is_some() {
            window
                .render_to_image()
                .unwrap()
                .save(".local/previews/retry.png")
                .unwrap();
        }
        self.guide = false;
        self.clear_message = None;
        window.focus(&self.focus, cx);
        self.busy = true;
        let services = self.services;
        let owner = native::hwnd(window);
        cx.spawn(async move |view, cx| {
            let result = async {
                let _hidden = native::Hidden::hide(owner)?;
                let snapshot = cx
                    .background_executor()
                    .spawn(async move { (services.capture)() })
                    .await?;
                let desktop = snapshot.scene.desktop;
                let retry = view.update(cx, |view, _| view.retry.take())?;
                let (done, wait) = async_channel::bounded(1);
                let opening = cx.update(|cx| {
                    cx.open_window(
                        WindowOptions {
                            titlebar: title("DeskTwill · 截图"),
                            kind: WindowKind::PopUp,
                            show: false,
                            focus: false,
                            is_movable: false,
                            is_resizable: false,
                            is_minimizable: false,
                            ..Default::default()
                        },
                        move |window, cx| {
                            cx.new(|cx| {
                                Overlay::new(window, cx, snapshot, services, done, mode, retry)
                            })
                        },
                    )
                });
                let popup = opening.await?;
                let hwnd = popup.update(cx, |_, w, _| native::hwnd(w))?;
                if let Err(e) = native::show_overlay(hwnd, desktop) {
                    let _ = popup.update(cx, |_, w, _| w.remove_window());
                    return Err(e);
                }
                // Includes Alt+F4 and OS close. The last sender belongs to the overlay.
                Ok(wait.recv().await.ok())
            }
            .await;
            let _ = view.update(cx, |view, cx| {
                view.busy = false;
                view.failed = result.is_err();
                view.message = match result {
                    Ok(Some(Finish::Message(text))) => Some(text.to_owned()),
                    Ok(Some(Finish::Retry(retry))) => {
                        view.retry = Some(retry);
                        None
                    }
                    Ok(None) => None,
                    Err(e) => Some(e.to_string()),
                };
                if !view.failed && view.message.is_some() {
                    // Dropping this task on the next capture protects newer messages.
                    view.clear_message = Some(cx.spawn(async move |launcher, cx| {
                        cx.background_executor().timer(Duration::from_secs(4)).await;
                        let _ = launcher.update(cx, |view, cx| {
                            view.message = None;
                            cx.notify();
                        });
                    }));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn header(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let control = |glyph, name: &'static str, close| {
            div()
                .id(name)
                .aria_label(name)
                .flex()
                .items_center()
                .justify_center()
                .size(px(34.))
                .rounded(px(8.))
                .button(if close { p.dismiss } else { p.quiet })
                .tooltip(move |_, cx| cx.new(|_| Tip(name)).into())
                .child(icon(glyph, 17., p.muted))
        };
        div()
            .flex()
            .items_center()
            .h(px(60.))
            .pl(px(20.))
            .pr(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h_full()
                    .flex_1()
                    .window_control_area(WindowControlArea::Drag)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(30.))
                            .rounded(px(9.))
                            .bg(gradient(0x7065ff, 0x4136c4))
                            .child(icon(Icon::Mark, 22., 0xffffff)),
                    )
                    .child(
                        div()
                            .font_family("Segoe UI")
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(19.))
                            .line_height(px(28.))
                            .child("DeskTwill"),
                    )
                    .when(self.settings.visible, |s| {
                        s.child(icon(Icon::Next, 15., p.muted))
                            .child(div().text_color(rgb(p.muted)).child("设置"))
                            .child(icon(Icon::Next, 15., p.muted))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(self.settings.title()),
                            )
                    }),
            )
            .child(control(Icon::Minimize, "最小化", false).on_click(|_, w, _| w.minimize_window()))
            .child(
                control(Icon::Close, "关闭", true)
                    .on_click(cx.listener(|this, _, w, cx| this.request_close(w, cx))),
            )
    }

    fn capture_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let resume = self.retry.is_some();
        let title = if resume {
            "重截原区域"
        } else {
            "开始截图"
        };
        let keys = self.key.label.as_deref().unwrap_or("Enter");
        let mut shortcut = div().flex().items_center().gap(px(6.));
        for (i, key) in keys.split(" + ").enumerate() {
            if i > 0 {
                shortcut = shortcut.child(div().text_color(rgba(0xffffffc0)).child("+"));
            }
            shortcut = shortcut.child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(28.))
                    .min_w(px(30.))
                    .px(px(9.))
                    .rounded(px(6.))
                    .bg(rgba(0x17145538))
                    .border_1()
                    .border_color(rgba(0xffffff52))
                    .font_family("Segoe UI")
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(13.))
                    .child(key.to_owned()),
            );
        }
        div()
            .id("capture")
            .role(gpui::Role::Button)
            .aria_label(title)
            .aria_keyshortcuts(keys.replace(" + ", "+").replace("Ctrl", "Control"))
            .tab_index(1)
            .relative()
            .overflow_hidden()
            .mx(px(22.))
            .mt(px(8.))
            .flex_1()
            .min_h_0()
            .rounded(px(16.))
            .bg(gradient(0x463bcb, 0x6966f9))
            .text_color(rgb(0xffffff))
            .cursor_pointer()
            .hover(|s| s.bg(gradient(0x3930b8, 0x6156ee)))
            .active(|s| s.bg(gradient(0x3026a2, 0x554cdc)))
            .focus_visible(|s| s.border_2().border_color(rgb(palette(cx).text)))
            .on_click(cx.listener(|this, _, w, cx| this.start(w, cx)))
            .when_some(self.artwork.clone(), |s, artwork| {
                s.child(
                    img(artwork)
                        .absolute()
                        .right_0()
                        .bottom_0()
                        .rounded(px(16.))
                        .w(px(410.))
                        .h(px(186.)),
                )
            })
            .child(
                div()
                    .absolute()
                    .left(px(36.))
                    .top_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(20.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(11.))
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(28.))
                            .line_height(px(39.))
                            .child(icon(
                                if resume { Icon::Refresh } else { Icon::Capture },
                                32.,
                                0xffffff,
                            ))
                            .child(title),
                    )
                    .child(shortcut),
            )
    }

    fn clear_retry(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.retry = None;
        self.failed = false;
        self.message = None;
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn modes(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let mut row = div()
            .mx(px(22.))
            .mt(px(16.))
            .h(px(150.))
            .flex()
            .gap(px(14.));
        if let Some(retry) = &self.retry {
            return row
                .items_center()
                .justify_between()
                .px(px(16.))
                .bg(rgb(p.panel))
                .rounded(px(13.))
                .border_1()
                .border_color(rgb(p.line))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon(Icon::Move, 20., p.accent))
                        .child(format!(
                            "保留选区  {} × {} px",
                            retry.area.width(),
                            retry.area.height()
                        )),
                )
                .child(
                    div()
                        .id("reset")
                        .tab_index(2)
                        .rounded(px(8.))
                        .px(px(10.))
                        .py(px(6.))
                        .button(p.secondary)
                        .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                        .on_click(cx.listener(|this, _, w, cx| this.clear_retry(w, cx)))
                        .child("放弃重截  Esc"),
                );
        }
        for (i, (mode, glyph, label, color, tip)) in [
            (
                Mode::Scroll,
                Icon::Roll,
                "滚动长图",
                p.success,
                "自动或手动滚动拼接",
            ),
            (
                Mode::Video,
                Icon::Film,
                "录屏",
                p.error,
                "录制选区并保存为 MP4",
            ),
            (
                Mode::Ocr,
                Icon::Scan,
                "提取文字",
                p.accent,
                "在本机识别选区文字",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let key = self.prefs.keys[i + 1].replace(" + ", "+");
            row = row.child(
                div()
                    .id(label)
                    .aria_label(label)
                    .aria_keyshortcuts(key.clone())
                    .tab_index(2 + i as isize)
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(19.))
                    .px(px(20.))
                    .rounded(px(13.))
                    .button(p.quiet)
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .focus_visible(|s| s.border_color(rgb(p.accent)).border_2())
                    .on_click(cx.listener(move |this, _, w, cx| this.start_mode(mode, w, cx)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(icon(glyph, 30., color))
                            .child(
                                keycap(&key, p)
                                    .when(key.len() > 10, |k| k.text_size(px(11.)).px(px(3.))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_color(rgb(p.text))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(17.))
                                    .line_height(px(24.))
                                    .child(label),
                            )
                            .child(div().text_size(px(13.)).text_color(rgb(p.muted)).child(tip)),
                    ),
            );
        }
        row
    }

    fn toggle_guide(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.guide = !self.guide;
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn footer(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let (notice, color, glyph) = if self.guide {
            (
                "按住 Shift 每次调整 10 像素  ·  Esc 返回",
                p.muted,
                Icon::Keys,
            )
        } else if self.failed {
            (
                self.message.as_deref().unwrap_or_default(),
                p.error,
                Icon::Shield,
            )
        } else if self.retry.is_some() {
            (
                "请在原应用临时允许截图，截完记得恢复保护",
                p.warning,
                Icon::Shield,
            )
        } else if let Some(text) = &self.message {
            (text.as_str(), p.accent, Icon::Check)
        } else if self.key.label.is_none() {
            (
                "全局快捷键不可用，可单击截图或按 Enter",
                p.warning,
                Icon::Keys,
            )
        } else if self.key.conflict() {
            (
                "已设快捷键被占用，请用上方备用组合键",
                p.warning,
                Icon::Keys,
            )
        } else {
            (
                if self.prefs.capture.double {
                    "单击选窗口  ·  拖动框选  ·  双击复制"
                } else {
                    "单击选窗口  ·  拖动框选  ·  Enter 复制"
                },
                p.muted,
                Icon::Move,
            )
        };
        let (icon_id, name) = if self.guide {
            (Icon::Back, "返回")
        } else {
            (Icon::Keys, "快捷键")
        };
        div()
            .h(px(62.))
            .mx(px(22.))
            .mt(px(18.))
            .border_t_1()
            .border_color(rgb(p.line))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(1.))
            .text_size(px(13.))
            .line_height(px(18.))
            .child(icon(glyph, 17., color).flex_none())
            .child(
                div()
                    .flex_1()
                    .text_color(rgb(color))
                    .child(notice.to_owned()),
            )
            .child(
                div()
                    .id("shortcuts")
                    .tab_index(10)
                    .aria_label(name)
                    .aria_expanded(self.guide)
                    .aria_keyshortcuts("?")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(8.))
                    .px(px(8.))
                    .h(px(32.))
                    .button(p.quiet)
                    .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                    .tooltip(|_, cx| cx.new(|_| Tip("显示或隐藏快捷键 · ?")).into())
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_guide(w, cx)))
                    .child(icon(icon_id, 17., p.muted))
                    .child(name),
            )
    }
}

fn gradient(from: u32, to: u32) -> gpui::Background {
    linear_gradient(
        105.,
        linear_color_stop(rgb(from), 0.),
        linear_color_stop(rgb(to), 1.),
    )
}

fn keycap(key: &str, p: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .px(px(6.))
        .h(px(21.))
        .min_w(px(23.))
        .bg(rgb(p.base))
        .border_1()
        .border_color(rgb(p.line))
        .rounded(px(5.))
        .font_family("Segoe UI")
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(12.))
        .text_color(rgb(p.muted))
        .child(key.to_owned())
}

fn shortcut_guide(p: &Palette) -> Div {
    let column = |title: &'static str| {
        div().flex_1().flex().flex_col().gap(px(6.)).child(
            div()
                .mb(px(3.))
                .text_color(rgb(p.accent))
                .font_weight(FontWeight::BOLD)
                .child(title),
        )
    };
    let row = |label: &'static str, key| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(32.))
            .child(label)
            .child(keycap(key, p))
    };
    let mut common = column("截图操作");
    for (label, key) in [
        ("切换模式", "F1 – F4"),
        ("重试截图", "F5"),
        ("移动工具栏", "Tab"),
        ("移动选区", "方向键"),
        ("调整大小", "Ctrl + 方向键"),
        ("另存为", "Ctrl + S"),
        ("复制截图", "Enter"),
    ] {
        common = common.child(row(label, key));
    }
    let mut tools = column("选区标注");
    for (_, _, label, key, _) in TOOLS {
        tools = tools.child(row(label, key));
    }
    tools = tools.child(row("撤销", "Ctrl + Z"));
    div()
        .mx(px(22.))
        .mt(px(8.))
        .flex_1()
        .px(px(32.))
        .flex()
        .items_center()
        .gap(px(32.))
        .bg(rgb(p.panel))
        .rounded(px(15.))
        .border_1()
        .border_color(rgb(p.line))
        .child(common)
        .child(div().w(px(1.)).h(px(285.)).bg(rgb(p.line)))
        .child(tools)
}

impl Launcher {
    fn rail(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let item = |id: &'static str, title: &'static str, glyph, selected, index| {
            div()
                .id(id)
                .tab_index(index)
                .aria_label(if title == "剪贴板" {
                    "剪贴板历史"
                } else {
                    title
                })
                .aria_selected(selected)
                .flex()
                .flex_col()
                .gap(px(4.))
                .w(px(56.))
                .h(px(60.))
                .rounded(px(11.))
                .items_center()
                .justify_center()
                .button(if selected { p.selected } else { p.quiet })
                .focus_visible(|d| d.border_2().border_color(rgb(p.accent)))
                .text_size(px(12.))
                .text_color(rgb(if selected { p.accent } else { p.muted }))
                .child(icon(glyph, 21., if selected { p.accent } else { p.muted }))
                .child(title)
                .when(title == "剪贴板", |s| {
                    s.tooltip(|_, cx| cx.new(|_| Tip("剪贴板历史")).into())
                })
        };
        let nav = |title, glyph, cmd: Command, selected, index| {
            item(title, title, glyph, selected, index).on_click(cx.listener(
                move |this, _, w, cx| {
                    if this.library.confirming() {
                        return;
                    }
                    this.library_command(cmd, w, cx)
                },
            ))
        };
        let mut rail = div()
            .flex()
            .flex_col()
            .items_center()
            .w(px(72.))
            .pt(px(8.))
            .flex_none()
            .mb(px(16.))
            .gap(px(6.))
            .border_r_1()
            .border_color(rgb(p.line))
            .child(nav(
                "工具",
                Icon::Grid,
                Command::Tools,
                !self.library.open && !self.settings.visible,
                11,
            ));
        for (i, m) in plugins::DEFAULTS.into_iter().enumerate() {
            let notes = m.view == Filter::Notes;
            rail = rail.child(nav(
                m.title,
                m.icon,
                Command::Enter(m),
                !self.settings.visible
                    && self.library.open
                    && (self.library.filter == Filter::Notes) == notes,
                12 + i as isize,
            ))
        }
        rail.child(div().flex_1()).child(
            item(
                "settings",
                "设置",
                Icon::Settings,
                self.settings.visible,
                12 + plugins::DEFAULTS.len() as isize,
            )
            .aria_keyshortcuts("Control+,")
            .tooltip(|_, cx| cx.new(|_| Tip("设置 · Ctrl + ,")).into())
            .on_click(cx.listener(|this, _, w, cx| this.open_settings(w, cx))),
        )
    }
}
impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let resume = self.retry.is_some();
        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .font(ui_font())
            .text_size(px(14.))
            .line_height(px(21.))
            .bg(rgb(p.base))
            .text_color(rgb(p.text))
            .track_focus(&self.focus)
            .tab_group()
            .tab_stop(false)
            .on_key_down(cx.listener(move |this, e: &KeyDownEvent, w, cx| {
                if this.settings.visible && this.prompt.is_none() {
                    this.settings_key(e, w, cx);
                    return;
                }
                #[cfg(all(test, feature = "visual-tests"))]
                if e.keystroke.key == "f10" {
                    let path = match cx.global::<Theme>().preference {
                        _ if matches!(this.prompt, Some(Prompt::Welcome { .. })) => {
                            ".local/previews/welcome.png"
                        }
                        _ if matches!(this.prompt, Some(Prompt::Close { .. })) => {
                            ".local/previews/close.png"
                        }
                        _ if this.library.draft.is_some() => ".local/previews/note-edit.png",
                        _ if this.library.previewing() => ".local/previews/clip-preview.png",
                        _ if this.library.open && this.library.filter == Filter::Notes => {
                            ".local/previews/notes.png"
                        }
                        _ if this.library.open => ".local/previews/history.png",
                        _ if this.guide => ".local/previews/shortcuts.png",
                        Preference::Light => ".local/previews/launcher-light.png",
                        Preference::Dark => ".local/previews/launcher-dark.png",
                        Preference::System => ".local/previews/launcher.png",
                    };
                    let frame = w.render_to_image().unwrap();
                    let [r, g, b, _] = frame.get_pixel(8, 8).0;
                    frame.save(path).unwrap();
                    assert_eq!(
                        frame.width() * super::MAIN_HEIGHT,
                        frame.height() * super::MAIN_WIDTH
                    );
                    let shaded = matches!(this.prompt, Some(Prompt::Close { .. }))
                        || (this.prompt.is_some() && this.welcome_visible);
                    assert_eq!(u32::from_be_bytes([0, r, g, b]) != palette(cx).base, shaded);
                    return;
                }
                if this.prompt.is_some() {
                    this.prompt_key(e, w, cx);
                    return;
                }
                if !e.is_held && !this.library.composing() && !this.library.confirming() {
                    if e.keystroke.modifiers.control && e.keystroke.key == "," {
                        this.open_settings(w, cx);
                        return;
                    }
                    let key = crate::hotkey::event(e);
                    if let Some(idx) = this.prefs.keys.iter().position(|k| k == &key) {
                        match idx {
                            1..=3 if this.retry.is_none() => this.start_mode(
                                [Mode::Scroll, Mode::Video, Mode::Ocr][idx - 1],
                                w,
                                cx,
                            ),
                            _ => {
                                if let Some(plugin) =
                                    plugins::DEFAULTS.into_iter().find(|p| p.shortcut == idx)
                                {
                                    this.library_command((plugin.quick)(), w, cx)
                                }
                            }
                        }
                        return;
                    }
                }
                if this.library.open {
                    this.library_key(e, w, cx);
                    return;
                }
                if e.is_held {
                    return;
                }
                match e.keystroke.key.as_str() {
                    "tab" if e.keystroke.modifiers.shift => w.focus_prev(cx),
                    "tab" => w.focus_next(cx),
                    "enter" | "space" if this.focus.is_focused(w) => {
                        if this.guide {
                            this.toggle_guide(w, cx);
                        } else {
                            this.start(w, cx);
                        }
                    }
                    "f1" => this.start(w, cx),
                    "escape" if this.guide => this.toggle_guide(w, cx),
                    "escape" if resume => this.clear_retry(w, cx),
                    "?" | "/"
                        if !e.keystroke.modifiers.control
                            && (e.keystroke.key == "?" || e.keystroke.modifiers.shift) =>
                    {
                        this.toggle_guide(w, cx)
                    }
                    "escape" => w.focus(&this.focus, cx),
                    _ => {}
                }
            }));
        let root = root.relative().child(self.header(cx));
        let shell = div().flex().flex_1().min_h_0().child(self.rail(cx));
        let shell = if self.settings.visible {
            shell.child(self.settings.panel(self, cx))
        } else if self.library.open {
            shell.child(self.library_panel(window.viewport_size(), cx))
        } else {
            shell.child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .when_else(
                        self.guide,
                        |s| s.child(shortcut_guide(p)),
                        |s| s.child(self.capture_button(cx)).child(self.modes(cx)),
                    )
                    .child(self.footer(cx)),
            )
        };
        let root = root.child(shell);
        if let Some(prompt) = self.prompt {
            let backdrop = div().absolute().top_0().left_0().size_full().occlude();
            #[cfg(test)]
            if matches!(prompt, Prompt::Welcome { .. }) {
                super::smoke::welcome_frame(self.welcome_visible);
            }
            // Keep the actual view mounted. No input may reach it while a prompt is up.
            if matches!(prompt, Prompt::Welcome { .. }) && !self.welcome_visible {
                return root.child(backdrop);
            }
            root.child(
                backdrop
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgba(0x10152e66))
                    .child(self.prompt_view(prompt, cx)),
            )
        } else {
            root
        }
    }
}
