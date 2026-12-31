mod editor;
mod library;
mod market;
mod navigation;
pub(super) mod plugins;
mod prompts;
mod settings;
mod updater;

use super::{
    Finish, Retry, Services, desktop,
    icons::{Icon, icon},
    options::{Closing, Options},
    overlay::{Mode, Overlay, TOOLS},
    placement::Placement,
    theme::{ButtonStyle, HoverHelp, Palette, Preference, Theme, clipped_text, palette},
    title, ui_font, updates,
};
use crate::{
    hotkey::Hotkey,
    native,
    store::{Filter, LimitChange},
};
use gpui::{
    Context, Div, FocusHandle, FontWeight, KeyDownEvent, Render, Task, Window, WindowControlArea,
    WindowKind, WindowOptions, div, prelude::*, px, rgb, rgba, svg,
};
use library::{Command, Library};
use prompts::Prompt;
use settings::Settings;
use std::time::Duration;

const PANEL_RADIUS: f32 = 10.;
const PAGE_INSET: f32 = 20.;
const EDGE: f32 = 16.;
const STATUS_HEIGHT: f32 = 32.;
const COMPACT: f32 = 32.;
const REGULAR: f32 = 36.;
const CONTROL_RADIUS: f32 = 6.;
const RAIL_WIDTH: f32 = 80.;
const EXPANDED_RAIL: f32 = 184.;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Section {
    #[default]
    Home,
    Notes,
    History,
    Market,
    Capture,
    Viewer,
}
impl Section {
    fn is_library(self) -> bool {
        matches!(self, Self::Notes | Self::History)
    }
}

pub(super) struct Launcher {
    prefs: Options,
    tray: desktop::Tray,
    settings: Settings,
    prompt: Option<Prompt>,
    prompt_focus: [FocusHandle; 9],
    welcome_visible: bool,
    deferred_prompt: Option<Prompt>,
    prompt_error: Option<String>,
    update: updates::State,
    version_pending: bool,
    just_updated: bool,
    checks: updates::Checks,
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
    market: market::Market,
    viewer: plugins::Viewer,
    incoming_image: Option<std::path::PathBuf>,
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
        cx.observe_window_activation(window, |this, w, cx| {
            if !w.is_window_active() {
                this.library.conceal();
                cx.notify();
            }
            if !w.is_window_active() && this.settings.sidebar.dragging() {
                this.finish_drag(false, w, cx);
            }
        })
        .detach();
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |w, cx| {
            let _ = weak.update(cx, |this, cx| this.request_close(w, cx));
            false
        });
        let (tray, commands) = desktop::Tray::new(native::hwnd(window));
        tray.set_plugins(
            plugins::NOTES.enabled(&prefs),
            plugins::CLIPS.enabled(&prefs),
        );
        cx.spawn_in(window, async move |view, cx| {
            while let Ok(cmd) = commands.recv().await {
                if view
                    .update_in(cx, |app, w, cx| {
                        if matches!(cmd, desktop::Action::HidePrivate) {
                            app.library.conceal();
                            app.library.schedule_expiry(cx);
                            app.library.refresh(cx);
                            cx.notify();
                            return;
                        }
                        if matches!(cmd, desktop::Action::RememberPlacement) {
                            app.remember_placement(w, cx);
                            return;
                        }
                        if let desktop::Action::Image(path) = cmd {
                            app.queue_image(path, cx);
                            if !app.busy {
                                app.tray.restore(w);
                                app.reveal_welcome(w, cx);
                            }
                            return;
                        }
                        if app.busy {
                            return;
                        }
                        if matches!(cmd, desktop::Action::Quit) {
                            if !matches!(app.update, updates::State::Installing)
                                && app.save_before_close(cx)
                            {
                                app.remember_placement(w, cx);
                                cx.quit()
                            } else {
                                app.tray.restore(w)
                            }
                            return;
                        }
                        app.tray.restore(w);
                        if matches!(cmd, desktop::Action::Show) {
                            app.track_version(cx);
                        }
                        if app.prompt.is_some() {
                            app.reveal_welcome(w, cx);
                            return;
                        }
                        match cmd {
                            desktop::Action::Notes => {
                                app.library_command(Command::Go(Section::Notes), w, cx)
                            }
                            desktop::Action::History => {
                                app.library_command(Command::Go(Section::History), w, cx)
                            }
                            desktop::Action::Settings => app.open_settings(w, cx),
                            desktop::Action::Update => app.open_updates(w, cx),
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
        let library = Library::new(data_dir, &prefs, cx);
        let checks = updates::Checks::load(library.database().ok(), &prefs.network);
        let login = desktop::login();
        let prompt =
            (!prefs.onboarded || plugins::pending(&prefs).is_some()).then(|| Prompt::Welcome {
                viewer: false,
                login,
                record: plugins::pending(&prefs).is_some_and(|p| (p.current)(&library)),
                limit: library.limit(),
                remove: 0,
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
            version_pending: true,
            just_updated: false,
            checks,
            key,
            services,
            focus,
            busy: false,
            message: None,
            failed: false,
            retry: None,
            guide: false,
            library,
            market: market::Market::default(),
            viewer: Default::default(),
            incoming_image: None,
            clear_message: None,
        }
    }

    fn remember_placement(&self, w: &Window, cx: &Context<Self>) {
        if desktop::foreground_check() || w.is_fullscreen() {
            return;
        }
        let Some(maximized) = self.tray.maximized_if_visible() else {
            return;
        };
        if let Ok(db) = self.library.database()
            && let Some(placement) = Placement::capture(w, maximized, cx)
            && Placement::load(db).as_ref() != Some(&placement)
            && let Err(error) = placement.save(db)
        {
            eprintln!("无法保存主窗口位置和大小：{error}");
        }
    }

    pub(super) fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() {
            self.tray.restore(window);
            self.reveal_welcome(window, cx);
            return;
        }
        if self.settings.listening.is_some() {
            return;
        }
        self.start_mode(Mode::Shot, window, cx)
    }

    fn start_mode(&mut self, mode: Mode, window: &mut Window, cx: &mut Context<Self>) {
        if !plugins::CAPTURE.enabled(&self.prefs)
            || desktop::foreground_check()
            || self.busy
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
                        if view.library.section == Section::Home {
                            view.library.section = Section::Capture;
                            view.library.searching = false;
                        }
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

    fn status_bar(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let enabled = plugins::active(&self.prefs).count();
        let total = plugins::CATALOG.len();
        let clips = plugins::CLIPS.enabled(&self.prefs);
        let recording = clips && self.library.recording;
        let update = match &self.update {
            updates::State::Staged(r, _) => format!("{} 待安装", r.version),
            updates::State::Found(_)
            | updates::State::Downloading(_)
            | updates::State::Ready
            | updates::State::Checking
            | updates::State::Installing => self.update.label(),
            updates::State::DownloadFailed(..) => "下载未完成".into(),
            updates::State::Error(_) if self.checks.available.is_some() => "更新未完成".into(),
            _ if self.checks.available.is_some() => "有新版本".into(),
            _ if self.just_updated => format!("已更新至 {}", env!("CARGO_PKG_VERSION")),
            _ if self.prefs.manual_only => "仅手动联网".into(),
            _ => self.prefs.channel.label().into(),
        };
        let button = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .aria_label(label)
                .keyboard_button(p.quiet, 20)
                .h(px(23.))
                .px(px(8.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .gap(px(6.))
        };
        div()
            .flex_none()
            .h(px(STATUS_HEIGHT))
            .flex()
            .items_center()
            .gap(px(16.))
            .border_t_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.rail))
            .px(px(EDGE))
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(rgb(p.muted))
            .child(
                button("host-version", "查看本版本更新")
                    .bg(rgb(p.base))
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(concat!("v", env!("CARGO_PKG_VERSION")))
                    .on_click(cx.listener(|this, _, w, cx| this.show_changes(w, cx))),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .items_center()
                    .child(icon(Icon::Grid, 14., p.muted))
                    .child(format!("已启用 {enabled} / {total} 个工具")),
            )
            .when(clips, |s| {
                s.child(div().w(px(1.)).h(px(12.)).bg(rgb(p.line))).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(div().size(px(6.)).rounded_full().bg(rgb(if recording {
                            p.success
                        } else {
                            p.muted
                        })))
                        .child(if recording {
                            "剪贴板正在记录"
                        } else {
                            "剪贴板记录已关闭"
                        }),
                )
            })
            .child(div().flex_1())
            .child(
                button("host-updates", "更新与关于")
                    .text_color(rgb(
                        if self.checks.available.is_some() || self.just_updated {
                            p.accent
                        } else {
                            p.muted
                        },
                    ))
                    .child(icon(Icon::Refresh, 14., p.muted))
                    .child(update)
                    .on_click(cx.listener(|this, _, w, cx| this.open_updates(w, cx))),
            )
    }

    fn header(&self, window: &Window, height: f32, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let (glyph, label) = if window.is_maximized() {
            (Icon::Restore, "还原")
        } else {
            (Icon::Maximize, "最大化")
        };
        let control = |glyph, name: &'static str, close| {
            div()
                .id(name)
                .aria_label(name)
                .flex()
                .items_center()
                .justify_center()
                .size(px(34.))
                .rounded(px(CONTROL_RADIUS))
                .button(if close { p.dismiss } else { p.quiet })
                .child(icon(glyph, 17., p.muted))
        };
        div()
            .flex()
            .items_center()
            .h(px(height))
            .flex_none()
            .border_b_1()
            .border_color(rgb(p.line))
            .px(px(EDGE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h_full()
                    .flex_1()
                    .window_control_area(WindowControlArea::Drag)
                    .child(brand(32.))
                    .child(
                        div()
                            .font_family("Segoe UI")
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(20.))
                            .line_height(px(28.))
                            .child("DeskTwill"),
                    )
                    .when(super::inspection_dir().is_some(), |s| {
                        s.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(p.muted))
                                .child("自查 · 独立测试数据"),
                        )
                    }),
            )
            .child(control(Icon::Minimize, "最小化", false).on_click(|_, w, _| w.minimize_window()))
            .child(control(glyph, label, false).on_click(|_, w, _| native::toggle_maximize(w)))
            .child(
                control(Icon::Close, "关闭", true)
                    .on_click(cx.listener(|this, _, w, cx| this.request_close(w, cx))),
            )
    }

    fn plugin_frame(
        &self,
        plugin: &plugins::Plugin,
        actions: impl IntoElement,
        cx: &Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let back = if self.library.return_to == Section::Market {
            "返回市场"
        } else {
            "返回首页"
        };
        let name = plugin.title;
        let version = plugin.version;
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .px(px(PAGE_INSET))
            .pt(px(16.))
            .pb(px(EDGE))
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_none()
                    .gap(px(10.))
                    .h(px(REGULAR))
                    .child(back_button("plugin-back", back, p).on_click(cx.listener(
                        |this, _, w, cx| this.library_command(Command::ExitPlugin, w, cx),
                    )))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(20.))
                            .line_height(px(30.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name.to_owned()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_family("Segoe UI")
                            .text_size(px(13.))
                            .text_color(rgb(p.muted))
                            .child(format!("v{version}")),
                    )
                    .child(div().flex_1())
                    .child(actions)
                    .when(!plugin.pages.is_empty(), |s| {
                        s.child(
                            div()
                                .id("plugin-settings")
                                .aria_label(format!("{name}设置"))
                                .keyboard_button(p.quiet, 8)
                                .rounded(px(CONTROL_RADIUS))
                                .h(px(COMPACT))
                                .px(px(9.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(13.))
                                .child(icon(Icon::Tune, 16., p.muted))
                                .child("插件设置")
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.open_plugin_settings(w, cx)),
                                ),
                        )
                    }),
            )
    }

    fn capture_button(&self, cx: &Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let resume = self.retry.is_some();
        let title = if resume {
            "重截原区域"
        } else {
            "开始截图"
        };
        let keys = self.key.label.as_deref().unwrap_or("Enter");
        let shortcut = key_group(keys, p);
        div()
            .id("capture")
            .aria_label(title)
            .aria_keyshortcuts(spoken_keys(keys))
            .tab_index(1)
            .overflow_hidden()
            .px(px(32.))
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .gap(px(18.))
            .rounded(px(PANEL_RADIUS))
            .button(p.capture)
            .border_1()
            .border_color(rgb(p.line))
            .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
            .on_click(cx.listener(|this, _, w, cx| this.start(w, cx)))
            .when(resume, |s| s.child(icon(Icon::Refresh, 24., p.accent)))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(26.))
                            .line_height(px(34.))
                            .child(title),
                    )
                    .child(shortcut),
            )
            .child(
                svg()
                    .data(include_bytes!("../../assets/capture.svg"))
                    .w(px(208.))
                    .h(px(120.))
                    .text_color(rgb(p.accent)),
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
            .h(px(if self.retry.is_some() { 150. } else { 120. }))
            .flex_none()
            .flex()
            .gap(px(14.));
        if let Some(retry) = &self.retry {
            return row
                .items_center()
                .justify_between()
                .px(px(16.))
                .bg(rgb(p.panel))
                .rounded(px(PANEL_RADIUS))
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
                        .rounded(px(CONTROL_RADIUS))
                        .px(px(10.))
                        .py(px(6.))
                        .button(p.secondary)
                        .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                        .on_click(cx.listener(|this, _, w, cx| this.clear_retry(w, cx)))
                        .child("放弃重截  Esc"),
                );
        }
        for (i, (mode, glyph, label, tip)) in [
            (Mode::Scroll, Icon::Roll, "滚动长图", "自动或手动滚动拼接"),
            (Mode::Video, Icon::Film, "录屏", "录制选区并导出视频"),
            (Mode::Ocr, Icon::Scan, "提取文字", "在本机识别选区文字"),
        ]
        .into_iter()
        .enumerate()
        {
            let key = self.prefs.keys[i + 1].replace(" + ", "+");
            row = row.child(
                div()
                    .id(label)
                    .aria_label(label)
                    .aria_keyshortcuts(spoken_keys(&key))
                    .tab_index(2 + i as isize)
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(8.))
                    .px(px(18.))
                    .rounded(px(PANEL_RADIUS))
                    .button(p.quiet.with_fill(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .focus_visible(|s| s.border_color(rgb(p.accent)).border_2())
                    .on_click(cx.listener(move |this, _, w, cx| this.start_mode(mode, w, cx)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(icon(glyph, 24., p.accent))
                            .child(compact_keycap(&key, p)),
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
                "框选后按 V 调整选区。调整大小时，左上角保持不动。",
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
                "已保留选区和标注，重新截图后请核对画面",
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
                p.quiet.fg,
                Icon::Move,
            )
        };
        let (icon_id, name, key) = if self.guide {
            (Icon::Back, "返回", "Esc")
        } else {
            (Icon::Keys, "快捷键", "?")
        };
        div()
            .h(px(44.))
            .flex_none()
            .border_t_1()
            .border_color(rgb(p.line))
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(1.))
            .text_size(px(14.))
            .line_height(px(20.))
            .child(icon(glyph, 18., color).flex_none())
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
                    .aria_keyshortcuts(if self.guide { "Escape" } else { "?" })
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(px(CONTROL_RADIUS))
                    .px(px(8.))
                    .h(px(34.))
                    .text_size(px(13.))
                    .button(p.quiet.with_fill(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                    .on_click(cx.listener(|this, _, w, cx| this.toggle_guide(w, cx)))
                    .child(icon(icon_id, 18., p.muted))
                    .child(name)
                    .child(keycap(key, p)),
            )
    }
}

fn brand(size: f32) -> Div {
    use std::sync::{Arc, OnceLock};
    static LOGO: OnceLock<Arc<gpui::Image>> = OnceLock::new();
    let logo = LOGO.get_or_init(|| {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Svg,
            include_bytes!("../../assets/mark.svg").to_vec(),
        ))
    });
    div()
        .flex_none()
        .size(px(size))
        .child(gpui::img(logo.clone()).size_full())
}

fn back_button(id: &'static str, label: &'static str, p: &Palette) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .aria_label(label)
        .keyboard_button(p.quiet, 9)
        .size(px(COMPACT))
        .flex_none()
        .rounded(px(CONTROL_RADIUS))
        .flex()
        .items_center()
        .justify_center()
        .child(icon(Icon::Back, 20., p.text))
}

fn spoken_keys(key: &str) -> String {
    key.split('+')
        .map(|k| match k.trim() {
            "Ctrl" => "Control",
            "Esc" => "Escape",
            k => k,
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn key_group(keys: &str, p: &Palette) -> Div {
    let mut group = div().flex().flex_none().items_center().gap(px(4.));
    for key in keys.split('+').map(str::trim) {
        group = group.child(keycap(key, p));
    }
    group
}

fn keycap(key: &str, p: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .px(px(6.))
        .h(px(22.))
        .min_w(px(24.))
        .bg(rgb(p.base))
        .border_1()
        .border_color(rgb(p.line))
        .rounded(px(4.))
        .font_family("Segoe UI")
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(px(12.))
        .text_color(rgb(p.quiet.fg))
        .child(key.to_owned())
}

fn compact_keycap(key: &str, p: &Palette) -> Div {
    keycap(&key.replace(" + ", "+"), p)
        .flex_none()
        .when(key.len() > 10, |k| k.text_size(px(11.)).px(px(3.)))
}

fn shortcut_guide(p: &Palette) -> Div {
    let heading = |title: &'static str| {
        div()
            .mb(px(3.))
            .text_color(rgb(p.accent))
            .font_weight(FontWeight::SEMIBOLD)
            .child(title)
    };
    let column = |title| {
        div()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(heading(title))
    };
    let row = |label: &'static str, key| {
        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(24.))
            .child(label)
            .child(key_group(key, p))
    };
    let adjustment = |label, single, ten| {
        div()
            .mt(px(8.))
            .pt(px(12.))
            .border_t_1()
            .border_color(rgb(p.line))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(heading(label))
            .child(row("每次 1 像素", single))
            .child(row("每次 10 像素", ten))
    };
    let mut common = column("截图操作");
    for (label, key) in [
        ("切换模式", "F1 – F4"),
        ("重试截图", "F5"),
        ("移动工具栏", "Tab"),
        ("智能裁剪 / 恢复原框", "I"),
        ("另存为", "Ctrl + S"),
        ("复制截图", "Enter"),
        ("复制颜色", "Ctrl + C"),
        ("撤销", "Ctrl + Z"),
        ("重做", "Ctrl + Y"),
    ] {
        common = common.child(row(label, key));
    }
    let mut tools = column("选区标注");
    for (_, _, label, key, _) in TOOLS {
        tools = tools.child(row(label, key));
    }
    tools = tools
        .child(row("完成文字输入", "Ctrl + Enter"))
        .child(row("切换 HEX / RGB", "Shift"));
    common = common.child(adjustment("移动选区", "方向键", "Shift + 方向键"));
    tools = tools.child(adjustment(
        "调整选区大小",
        "Ctrl + 方向键",
        "Ctrl + Shift + 方向键",
    ));
    div()
        .flex_1()
        .px(px(32.))
        .flex()
        .items_center()
        .gap(px(32.))
        .bg(rgb(p.panel))
        .rounded(px(PANEL_RADIUS))
        .border_1()
        .border_color(rgb(p.line))
        .child(common)
        .child(div().w(px(1.)).h(px(326.)).bg(rgb(p.line)))
        .child(tools)
}

impl Launcher {
    fn rail(&self, height: f32, width: f32, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let shortcuts = self
            .entries()
            .into_iter()
            .filter(|e| !self.prefs.sidebar_hidden.contains(e.id))
            .take(navigation::SLOTS)
            .collect::<Vec<_>>();

        let wide = width == EXPANDED_RAIL;
        let count = (shortcuts.len() + 3) as f32;
        let row_height = ((height - 20.) / count - 4.)
            .floor()
            .clamp(28., if wide { 42. } else { 60. });
        let show_icons = wide || row_height >= 44.;
        let overflow = !shortcuts.iter().any(|e| e.section == self.library.section);
        let item = |id: &str, title: &str, glyph, selected, slot: usize| {
            let fg = if selected {
                p.accent
            } else if wide {
                p.quiet.fg
            } else {
                p.muted
            };
            let tint = rgb(if selected { p.accent } else { p.text });
            div()
                .id(gpui::SharedString::from(id.to_owned()))
                .role(gpui::Role::Button)
                .cursor_pointer()
                .tab_index(11 + slot as isize)
                .aria_selected(selected)
                .flex()
                .flex_none()
                .when_else(
                    wide,
                    |s| s.px(px(13.)).gap(px(12.)),
                    |s| s.flex_col().justify_center().gap(px(4.)),
                )
                .w_full()
                .h(px(row_height))
                .items_center()
                .rounded(px(7.))
                .border_1()
                .border_color(rgba(0))
                .when(selected, |s| {
                    s.bg(tint.opacity(0.11)).font_weight(FontWeight::SEMIBOLD)
                })
                .hover(|s| s.bg(tint.opacity(if selected { 0.1 } else { 0.05 })))
                .active(|s| s.bg(tint.opacity(if selected { 0.14 } else { 0.09 })))
                .focus_visible(|s| s.border_color(rgb(p.accent)))
                .when(show_icons, |s| s.child(icon(glyph, 20., fg)))
                .child(
                    div()
                        .when_else(
                            wide,
                            |s| s.flex_1().min_w_0().text_size(px(14.)),
                            |s| s.w(px(60.)).text_center().text_size(px(12.)),
                        )
                        .truncate()
                        .line_height(px(16.))
                        .text_color(rgb(fg))
                        .child(clipped_text("rail-title", title.to_owned())),
                )
        };
        let nav = |title: &'static str, glyph, section, index| {
            let outside_rail = section == Section::Home
                && overflow
                && plugins::for_section(self.library.section).is_some();
            let selected =
                !self.settings.is_main() && (self.library.section == section || outside_rail);
            item(title, title, glyph, selected, index)
                .aria_label(title)
                .on_click(cx.listener(move |this, _, w, cx| {
                    if !this.library.confirming() {
                        this.library_command(Command::Go(section), w, cx)
                    }
                }))
        };
        let mut rail = div()
            .flex()
            .flex_col()
            .items_center()
            .w(px(width))
            .px(px(if wide { 12. } else { 8. }))
            .gap(px(4.))
            .py(px(10.))
            .flex_none()
            .bg(rgb(p.rail))
            .border_r_1()
            .border_color(rgb(p.line))
            .child(nav("首页", Icon::Home, Section::Home, 0))
            .when(wide && !shortcuts.is_empty() && height >= 380., |s| {
                s.child(
                    div()
                        .w_full()
                        .pl(px(14.))
                        .pt(px(18.))
                        .pb(px(5.))
                        .text_size(px(12.))
                        .text_color(rgb(p.muted))
                        .child("常用工具"),
                )
            });
        for (i, entry) in shortcuts.into_iter().enumerate() {
            let selected = !self.settings.is_main() && self.library.section == entry.section;
            let label = if entry.id == plugins::CLIPS.id {
                "剪贴板历史"
            } else {
                entry.title
            };
            rail = rail.child(
                item(entry.title, entry.title, entry.icon, selected, 1 + i)
                    .aria_label(label)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.open_entry(entry, Section::Home, w, cx)
                    })),
            );
        }
        let index = 1 + navigation::SLOTS;
        rail.child(div().flex_1())
            .child(nav("插件市场", Icon::Grid, Section::Market, index))
            .child(
                item(
                    "settings",
                    "设置",
                    Icon::Settings,
                    self.settings.is_main(),
                    index + 1,
                )
                .when(
                    self.checks.available.is_some()
                        && !matches!(self.update, updates::State::Ready),
                    |s| {
                        s.relative().child(
                            div()
                                .absolute()
                                .right(px(10.))
                                .top(px(8.))
                                .size(px(7.))
                                .rounded_full()
                                .bg(rgb(p.accent)),
                        )
                    },
                )
                .aria_label("设置")
                .aria_keyshortcuts("Control+,")
                .on_click(cx.listener(|this, _, w, cx| this.open_settings(w, cx))),
            )
    }
}
impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.dispatch_image(window, cx);
        #[cfg(test)]
        super::smoke::VIEWER_WIDTH.store(
            self.viewer.picture_width(),
            std::sync::atomic::Ordering::SeqCst,
        );
        self.library.privacy_check(
            self.prompt.is_some()
                || self.settings.visible
                || self.busy
                || !window.is_window_active(),
        );
        let p = palette(cx);
        let resume = self.retry.is_some();
        let viewport = window.viewport_size();
        let root = div()
            .size_full()
            .flex_none()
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
                        _ if w.viewport_size().width < px(810.) => {
                            ".local/previews/launcher-compact.png"
                        }
                        _ if w.viewport_size().width > px(1100.) => {
                            ".local/previews/launcher-wide.png"
                        }
                        _ if matches!(this.prompt, Some(Prompt::Welcome { .. })) => {
                            ".local/previews/welcome.png"
                        }
                        _ if matches!(this.prompt, Some(Prompt::Changes)) => {
                            ".local/previews/release-notes.png"
                        }
                        _ if matches!(this.prompt, Some(Prompt::Close { .. })) => {
                            ".local/previews/close.png"
                        }
                        _ if matches!(this.prompt, Some(Prompt::Confirm)) => {
                            if this.settings.visible {
                                ".local/previews/limit-confirm.png"
                            } else {
                                ".local/previews/confirm.png"
                            }
                        }
                        _ if this.library.scrolling_notes() => ".local/previews/notes-scroll.png",
                        _ if this.library.draft.is_some() => ".local/previews/note-edit.png",
                        _ if this.library.has_clip_selection() => {
                            ".local/previews/clip-selection.png"
                        }
                        _ if this.library.masked_preview() => ".local/previews/clip-private.png",
                        _ if this.library.previewing() => ".local/previews/clip-preview.png",
                        _ if this.library.section == Section::Home
                            && !this.library.tool_query.buffer.value().is_empty() =>
                        {
                            ".local/previews/home-search.png"
                        }
                        _ if this.library.section == Section::Market
                            && this.market.viewing_history() =>
                        {
                            ".local/previews/plugin-history.png"
                        }
                        _ if this.library.section == Section::Market => {
                            ".local/previews/market.png"
                        }
                        _ if this.library.section == Section::Viewer => this.viewer.preview_path(),
                        _ if this.library.section == Section::Notes => ".local/previews/notes.png",
                        _ if this.library.section == Section::History => {
                            ".local/previews/history.png"
                        }
                        _ if this.guide => ".local/previews/shortcuts.png",
                        _ if this.library.section == Section::Capture => {
                            ".local/previews/capture.png"
                        }
                        _ if this.entries().len() > navigation::SLOTS => {
                            ".local/previews/home-overflow.png"
                        }
                        Preference::Light => ".local/previews/launcher-light.png",
                        Preference::Dark => ".local/previews/launcher-dark.png",
                        Preference::System => ".local/previews/launcher.png",
                    };
                    let frame = w.render_to_image().unwrap();
                    let [r, g, b, _] = frame.get_pixel(8, 8).0;
                    frame.save(path).unwrap();
                    super::smoke::assert_frame_size(w, &frame);
                    let shaded = matches!(
                        this.prompt,
                        Some(Prompt::Close { .. } | Prompt::Confirm | Prompt::Changes)
                    ) || (this.prompt.is_some() && this.welcome_visible);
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
                            1..=3
                                if this.retry.is_none()
                                    && plugins::CAPTURE.enabled(&this.prefs) =>
                            {
                                this.start_mode(
                                    [Mode::Scroll, Mode::Video, Mode::Ocr][idx - 1],
                                    w,
                                    cx,
                                )
                            }
                            _ => {
                                let shortcut = plugins::active(&this.prefs)
                                    .filter_map(|p| p.shortcut)
                                    .find(|(i, _)| *i == idx);
                                if let Some((_, command)) = shortcut {
                                    this.library_command(command, w, cx)
                                }
                            }
                        }
                        return;
                    }
                }
                if this.library.section == Section::Viewer && this.viewer_key(e, w, cx) {
                    return;
                }
                if this.library.section != Section::Capture {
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
                    "escape" => this.library_command(Command::Back, w, cx),
                    _ => {}
                }
            }));
        // Keep window controls and navigation reachable. Only the active page
        // needs overflow when the work area is smaller than its usable layout.
        let fullscreen = window.is_fullscreen()
            && !self.settings.visible
            && self.library.section == Section::Viewer;
        if window.is_fullscreen() && !fullscreen {
            window.toggle_fullscreen();
        }
        self.viewer.fullscreen = fullscreen;
        let header = if viewport.height < px(550.) { 48. } else { 60. };
        let rail_width = if viewport.width >= px(940.) {
            EXPANDED_RAIL
        } else {
            RAIL_WIDTH
        };
        let available_width = f32::from(viewport.width) - if fullscreen { 0. } else { rail_width };
        let available_height = f32::from(viewport.height)
            - if fullscreen {
                0.
            } else {
                header + STATUS_HEIGHT
            };
        let home = !self.settings.visible && self.library.section == Section::Home;
        let capture = !self.settings.visible && self.library.section == Section::Capture;
        let width = available_width.max(if home {
            520.
        } else {
            super::MIN_WIDTH - RAIL_WIDTH
        });
        let height = available_height.max(if home {
            232.
        } else if capture && self.guide {
            488.
        } else if capture {
            436.
        } else {
            320.
        });
        let root = root
            .relative()
            .when(!fullscreen, |s| s.child(self.header(window, header, cx)));
        let page = if self.settings.visible {
            self.tick_sidebar(window, cx);
            let proxy = self.settings.settings_input(&self.focus, cx);
            self.settings.panel(self, proxy, cx)
        } else if home {
            self.home_panel(width, height, cx)
        } else if self.library.section == Section::Market {
            self.market_panel(cx)
        } else {
            self.viewer.scale_factor = window.scale_factor();
            let plugin =
                plugins::for_section(self.library.section).expect("registered plugin page");
            let panel = (plugin.render)(self, plugin, gpui::size(px(width), px(height)), cx);
            #[cfg(all(test, feature = "visual-tests"))]
            if self.library.section == Section::Viewer {
                self.viewer.bench_frame(window);
            }
            panel
        };
        let scroll = &self.library.workspace_scroll;
        let workspace = div()
            .relative()
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .id("workspace")
                    .size_full()
                    .track_scroll(scroll)
                    .overflow_scroll()
                    .child(div().flex().w(px(width)).h(px(height)).child(page)),
            )
            .when(height > available_height, |s| {
                s.child(self.library.workspace_bar.render(scroll.clone(), p))
            })
            .when(width > available_width, |s| {
                s.child(self.library.workspace_horizontal_bar.render_axis(
                    scroll.clone(),
                    p,
                    gpui::Axis::Horizontal,
                ))
            });
        let shell = div()
            .flex()
            .flex_1()
            .min_h_0()
            .when(!fullscreen, |s| {
                s.child(self.rail(available_height, rail_width, cx))
            })
            .child(workspace);
        let root = root
            .child(shell)
            .when(!fullscreen, |s| s.child(self.status_bar(cx)));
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
                    .id("dialog-viewport")
                    .overflow_scroll()
                    .bg(rgba(0x09182070))
                    .child(self.prompt_view(prompt, cx).flex_none().m_auto()),
            )
        } else {
            root
        }
    }
}
