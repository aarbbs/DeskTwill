use super::super::text_field::{Field, Kind};
use super::super::theme::Button;
use super::*;
use crate::hotkey::{self, DEFAULTS, LABELS};
use crate::store::{Impact, MAX_HISTORY, MIB, Store, Usage};
use anyhow::{Context as _, Result, ensure};
use gpui::Stateful;
use updates::{Accelerator, Channel, Download, Network, Route, Source};
mod about;
mod privacy;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    General,
    Keys,
    Capture,
    Privacy,
    About,
    Sidebar,
}
const MAIN_PAGES: &[(Page, &str, Icon)] = &[
    (Page::General, "常规", Icon::Tune),
    (Page::Sidebar, "侧栏", Icon::Sidebar),
    (Page::About, "更新与关于", Icon::Refresh),
];
fn plugin_pages(section: Section) -> &'static [(Page, &'static str, Icon)] {
    match section {
        Section::Capture => &[
            (Page::Capture, "截图与录屏", Icon::Capture),
            (Page::Keys, "快捷键", Icon::Keys),
        ],
        Section::History => &[
            (Page::Privacy, "记录与隐私", Icon::Shield),
            (Page::Keys, "快捷键", Icon::Keys),
        ],
        Section::Notes => &[(Page::Keys, "快捷键", Icon::Keys)],
        _ => &[],
    }
}

fn key_slots(section: Section) -> std::ops::Range<usize> {
    match section {
        Section::Capture => 0..4,
        Section::History => 4..5,
        Section::Notes => 5..6,
        _ => 0..0,
    }
}

#[derive(Clone, Copy)]
enum Op {
    Page(Page),
    Listen(usize),
    Reset,
    Theme(Preference),
    Login,
    Close(Closing),
    Double,
    Pointer,
    Language(u8),
    Record(bool),
    Limit {
        image: bool,
        keep: i64,
        approved: Impact,
    },
    ApplyCount(bool),
    ManualOnly,
    Clear,
    Check,
    Auto,
    Notify,
    Changes,
    ViewChanges,
    Channel(Channel),
    Download,
    Connections,
    Source(Source),
    Accelerator(Accelerator),
    Route(Route),
    SaveNetwork,
    Install,
    Cancel,
    Confirm,
}
#[derive(Default)]
pub(super) struct Settings {
    pub(super) visible: bool,
    pub(super) sidebar: navigation::Sidebar,
    page: Page,
    main_page: Page,
    plugin: Option<Section>,
    pub(super) listening: Option<usize>,
    pub(super) notice: Option<String>,
    confirm: Option<Op>,
    route: Route,
    download: Download,
    // The two editors are proxy/prefix or text count/image count, respectively.
    input: Field,
    secondary: Field,
    editing_secondary: bool,
    scroll: gpui::ScrollHandle,
    bar: super::super::text_field::Scrollbar,
    usage: [Usage; 2],
    show_progress: bool,
    pub(super) input_active: bool,
}
impl Launcher {
    pub(super) fn open_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.prompt.is_some()
            || self.library.confirming()
            || self.settings.is_main()
            || !self.save_before_close(cx)
        {
            return;
        }
        self.login = desktop::login();
        self.settings = Settings {
            visible: true,
            page: self.settings.main_page,
            input: Field::new(&self.prefs.network.proxy),
            route: self.prefs.network.route,
            download: self.prefs.download.clone(),
            secondary: Field::new(&self.prefs.download.prefix),
            main_page: self.settings.main_page,
            ..Default::default()
        };
        if self.library.section == Section::Home {
            self.library.searching = false;
        }
        w.focus(&self.focus, cx);
        cx.notify()
    }
    pub(super) fn open_updates(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.prompt.is_some() || self.busy || self.library.composing() {
            return;
        }
        if !self.settings.is_main() {
            self.open_settings(w, cx);
        }
        if self.settings.is_main() {
            self.settings_action(Op::Page(Page::About), w, cx);
        }
    }
    pub(super) fn open_plugin_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let section = self.library.section;
        let Some(&(page, _, _)) = plugin_pages(section).first() else {
            return;
        };
        if self.busy
            || self.prompt.is_some()
            || self.library.confirming()
            || self.library.composing()
            || !self.save_before_close(cx)
        {
            return;
        }
        self.settings = Settings {
            visible: true,
            page,
            plugin: Some(section),
            main_page: self.settings.main_page,
            ..Default::default()
        };
        if section == Section::History {
            self.settings.open_history(self.library.database().ok());
        }
        w.focus(&self.focus, cx);
        cx.notify();
    }
    pub(super) fn open_sidebar_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(w, cx);
        if self.settings.visible {
            self.settings.page = Page::Sidebar;
            self.settings.main_page = Page::Sidebar;
        }
    }
    pub(super) fn leave_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.settings = Settings {
            main_page: self.settings.main_page,
            ..Default::default()
        };
        w.focus(&self.focus, cx);
        cx.notify()
    }
    pub(in crate::ui) fn ready(&mut self, hidden: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !hidden {
            self.tray.install();
        }
        if !hidden || !self.tray.hide() {
            if hidden {
                desktop::show(native::hwnd(w))
            }
            self.track_version(cx);
            self.reveal_welcome(w, cx);
        }
        if !desktop::isolated() {
            cx.spawn(async move |view, cx| {
                let mut initial = true;
                loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(60))
                        .await;
                    if view
                        .update(cx, |this, cx| {
                            if this.busy || this.prompt.is_some() || this.prefs.manual_only {
                                return;
                            }
                            this.checks.detect_change(&this.prefs.network);
                            if this.prefs.auto_check && this.checks.app.app_due() {
                                this.check_update(false, cx);
                            }
                            if !initial {
                                this.check_market(cx);
                            }
                            initial = false;
                            if this.settings.visible || this.library.section == Section::Market {
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach()
        }
    }
}

impl Library {
    pub(super) fn change_history(
        &mut self,
        change: Option<(bool, i64, Impact)>,
        cx: &mut Context<Launcher>,
    ) -> Result<()> {
        if self.capacity_busy {
            return Ok(());
        }
        let dir = self.dir.clone().context("本地数据不可用")?;
        self.capacity_busy = true;
        cx.spawn(async move |view, cx| {
            // Most writes finish within a frame. Only show progress for a slow
            // write, and cancel the timer before the next operation can start.
            let progress = cx.spawn({
                let view = view.clone();
                async move |cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(200))
                        .await;
                    let _ = view.update(cx, |app, cx| {
                        if app.settings.visible && app.settings.page == Page::Privacy {
                            app.settings.show_progress = true;
                            cx.notify();
                        }
                    });
                }
            });
            let outcome = cx
                .background_executor()
                .spawn(async move {
                    let mut db = Store::open(&dir)?;
                    let change = if let Some((image, keep, approved)) = change {
                        db.set_category_limit(image, keep, approved)?
                    } else {
                        db.clear()?;
                        Ok(0)
                    };
                    // A separate writer may have inserted rows since the page opened.
                    // Refresh both totals even when we still need confirmation.
                    Ok::<_, anyhow::Error>((change, Settings::history_usage(&db).ok()))
                })
                .await;
            drop(progress);
            let _ = view.update(cx, |app, cx| {
                app.library.capacity_busy = false;
                app.settings.show_progress = false;
                let previous = app.settings.usage;
                let in_history =
                    app.settings.visible && app.settings.plugin == Some(Section::History);
                let visible = in_history && app.settings.page == Page::Privacy;
                if in_history && let Ok((_, Some(usage))) = &outcome {
                    app.settings.usage = *usage;
                }
                match outcome {
                    Ok((Ok(removed), _)) => {
                        if removed > 0 || change.is_none() {
                            app.library.after_trim(change.is_none(), cx);
                            if !visible
                                && change.is_none()
                                && app.library.section == Section::History
                            {
                                app.library.notice = Some(("已清空剪贴板历史", false));
                            }
                        }
                        if in_history
                            && let Some((image, keep, _)) = change
                            && keep != previous[usize::from(image)].limit
                            && !(app.settings.input_active
                                && app.settings.editing_secondary == image)
                        {
                            app.settings.reset_count(image);
                        }
                    }
                    Ok((Err(approved), _)) => {
                        if visible
                            && app.prompt.is_none()
                            && let Some((image, keep, _)) = change
                        {
                            app.settings.confirm = Some(Op::Limit {
                                image,
                                keep,
                                approved,
                            });
                            app.prompt = Some(Prompt::Confirm);
                        }
                    }
                    Err(_) if visible => {
                        app.settings.notice = Some("调整失败，请检查数据目录后重试".into())
                    }
                    Err(_) => app.library.notice = Some(("历史记录调整失败", true)),
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }
}

impl Launcher {
    fn setting(&mut self, op: Op, cx: &mut Context<Self>) -> Result<()> {
        let mut p = self.prefs.clone();
        match op {
            Op::Theme(which) => {
                Theme::select(which, cx)
                    .map_err(|_| anyhow::anyhow!("主题已切换，无法保存到本机"))?;
            }
            Op::Login => {
                desktop::set_login(!self.login)?;
                self.login = !self.login
            }
            Op::Close(how) => p.closing = how,
            Op::Double => p.capture.double = !p.capture.double,
            Op::Pointer => p.capture.pointer = !p.capture.pointer,
            Op::Language(i) => p.capture.language = i,
            Op::Record(on) if plugins::CLIPS.enabled(&p) => self.library.set_recording(on, cx)?,
            Op::Clear => self.library.change_history(None, cx)?,
            Op::Limit {
                image,
                keep,
                approved,
            } => {
                let current = self.settings.usage[usize::from(image)];
                if keep != current.limit {
                    self.library
                        .change_history(Some((image, keep, approved)), cx)?;
                }
            }
            Op::ManualOnly => p.manual_only = !p.manual_only,
            Op::Reset => {
                let slots = key_slots(self.settings.plugin.unwrap_or_default());
                ensure!(
                    !slots.is_empty()
                        && !slots.clone().any(|i| p
                            .keys
                            .iter()
                            .enumerate()
                            .any(|(j, key)| !slots.contains(&j) && key == DEFAULTS[i])),
                    "默认快捷键已分配给其他插件，请先修改冲突的快捷键"
                );
                for i in slots {
                    p.keys[i] = DEFAULTS[i].into();
                }
            }
            Op::Route(route) => self.settings.route = route,
            Op::Source(source) => {
                self.settings.download.source = source;
                if source == Source::GitHub {
                    self.settings.download.accelerator = p.download.accelerator;
                    self.settings.download.prefix = p.download.prefix.clone();
                }
            }
            // Keep the selected route under the pointer when the custom
            // prefix editor expands just below it.
            Op::Accelerator(which) => self.settings.download.accelerator = which,
            Op::Connections => self.settings.scroll.scroll_to_bottom(),
            Op::SaveNetwork => {
                let Some((network, download)) = self.settings.network_change(&p)? else {
                    return Ok(());
                };
                p.network = network;
                p.download = download;
                self.apply_options(p, cx)?;
                self.settings.input = Field::new(&self.prefs.network.proxy);
                self.settings.secondary = Field::new(&self.prefs.download.prefix);
                self.settings.download = self.prefs.download.clone();
                self.checks.detect_change(&self.prefs.network);
                if !desktop::isolated() && !self.prefs.manual_only {
                    if self.prefs.auto_check && self.checks.app.app_due() {
                        self.check_update(false, cx);
                    }
                    if self.checks.market.started() {
                        self.check_market(cx);
                    }
                }
                return Ok(());
            }
            Op::Auto => p.auto_check = !p.auto_check,
            Op::Notify => p.notify_update = !p.notify_update,
            Op::Changes => p.show_changes = !p.show_changes,
            Op::Channel(channel) => {
                if channel == p.channel || self.update.busy() {
                    return Ok(());
                }
                p.channel = channel;
                self.apply_options(p, cx)?;
                self.update = updates::State::Idle;
                self.checks.available = None;
                self.checks.app = Default::default();
                self.checks.save(self.library.database().ok());
                if !desktop::isolated() && self.prefs.auto_check && !self.prefs.manual_only {
                    self.check_update(false, cx);
                }
                return Ok(());
            }
            Op::Check => self.check_update(true, cx),
            Op::Download => self.download_update(cx),
            Op::Install => self.install_update(cx),
            _ => return Ok(()),
        }
        if matches!(
            op,
            Op::Close(_)
                | Op::Double
                | Op::Pointer
                | Op::Language(_)
                | Op::Reset
                | Op::Auto
                | Op::Changes
                | Op::Notify
                | Op::ManualOnly
        ) {
            self.apply_options(p, cx)?;
            if matches!(op, Op::Auto) && self.prefs.auto_check && !self.prefs.manual_only {
                self.check_update(false, cx)
            }
        }
        Ok(())
    }
}
impl Launcher {
    pub(super) fn resolve_setting(&mut self, accept: bool, w: &mut Window, cx: &mut Context<Self>) {
        self.settings_action(if accept { Op::Confirm } else { Op::Cancel }, w, cx);
    }
    fn settings_action(&mut self, action: Op, w: &mut Window, cx: &mut Context<Self>) {
        if self.library.capacity_busy
            && matches!(action, Op::ApplyCount(_) | Op::Limit { .. } | Op::Clear)
        {
            return;
        }
        let action = match action {
            Op::ApplyCount(image) => {
                let Some(limit) = self.settings.count_change(image) else {
                    return;
                };
                limit
            }
            Op::Limit { image, keep, .. }
                if self.settings.usage[usize::from(image)].limit == keep =>
            {
                return;
            }
            Op::Check | Op::Download
                if self.settings.composing_network()
                    || !matches!(self.settings.network_change(&self.prefs), Ok(None)) =>
            {
                return;
            }
            Op::Install if !matches!(self.update, updates::State::Staged(..)) => return,
            Op::SaveNetwork
                if self.settings.composing_network()
                    || !matches!(self.settings.network_change(&self.prefs), Ok(Some(_))) =>
            {
                return;
            }
            Op::Theme(t) if t == cx.global::<Theme>().preference => return,
            Op::Close(mode) if mode == self.prefs.closing => return,
            Op::Language(i) if i == self.prefs.capture.language => return,
            other => other,
        };
        // Keep keyboard focus on in-place choices. Navigation, key capture
        // and confirmations (including an asynchronous trim) take it back.
        if matches!(
            action,
            Op::Page(_)
                | Op::Listen(_)
                | Op::Confirm
                | Op::Cancel
                | Op::Connections
                | Op::Install
                | Op::Record(true)
                | Op::Reset
                | Op::Clear
                | Op::Limit { .. }
        ) || self.settings.input_active
            || self.settings.listening.is_some()
        {
            w.focus(&self.focus, cx);
        }
        self.settings.listening = None;
        self.settings.input_active = false;
        self.settings.notice = None;
        match action {
            Op::ViewChanges => self.show_changes(w, cx),
            Op::Page(page) => {
                self.settings.scroll = Default::default();
                self.settings.sidebar = Default::default();
                self.settings.confirm = None;
                self.settings.page = page;
                if self.settings.plugin.is_none() {
                    self.settings.main_page = page;
                }
            }
            Op::Cancel => self.settings.confirm = None,
            Op::Listen(i) => self.settings.listening = Some(i),
            Op::Record(true) if !self.library.recording => self.settings.confirm = Some(action),
            Op::Clear | Op::Reset | Op::Install => self.settings.confirm = Some(action),
            _ => {
                let op = if matches!(action, Op::Confirm) {
                    self.settings.confirm.take().unwrap_or(Op::Cancel)
                } else {
                    action
                };
                if let Err(e) = self.setting(op, cx) {
                    self.settings.notice = Some(format!("未能应用设置 · {e}"))
                }
            }
        }
        if self.settings.confirm.is_some() {
            self.prompt = Some(Prompt::Confirm);
        }
        cx.notify()
    }
    pub(super) fn settings_key(
        &mut self,
        e: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if e.is_held {
            return;
        }
        let key = e.keystroke.key.as_str();
        #[cfg(all(test, feature = "visual-tests"))]
        if key == "f9" && self.settings.page == Page::Privacy {
            // A key event suppresses GPUI hover. Replay the test window's own
            // pointer position after dispatch, then render in pointer mode.
            let position = w.mouse_position();
            w.on_next_frame(move |w, cx| {
                w.simulate_mouse_move(position, cx);
                w.draw(cx).clear(cx);
                w.render_to_image()
                    .unwrap()
                    .save(".local/previews/settings-privacy-hover.png")
                    .unwrap();
            });
            return;
        }
        #[cfg(all(test, feature = "visual-tests"))]
        if key == "f10" {
            let frame = w.render_to_image().unwrap();
            assert_eq!(
                frame.width() * super::super::MAIN_HEIGHT,
                frame.height() * super::super::MAIN_WIDTH
            );
            frame
                .save(match self.settings.page {
                    Page::General => ".local/previews/settings.png",
                    Page::Keys if self.settings.plugin == Some(Section::Notes) => {
                        ".local/previews/settings-notes.png"
                    }
                    Page::Keys => ".local/previews/settings-keys.png",
                    Page::Privacy if cx.global::<Theme>().preference == Preference::Dark => {
                        ".local/previews/settings-privacy-dark.png"
                    }
                    Page::Privacy => ".local/previews/settings-privacy.png",
                    Page::Capture => ".local/previews/settings-capture.png",
                    Page::Sidebar if self.settings.sidebar.dragging() => {
                        ".local/previews/sidebar-drag.png"
                    }
                    Page::Sidebar => ".local/previews/settings-sidebar.png",
                    Page::About if self.settings.scroll.offset().y < px(-50.) => {
                        ".local/previews/settings-network.png"
                    }
                    Page::About => ".local/previews/settings-update.png",
                })
                .unwrap();
            return;
        }
        if self.settings.input_active {
            if key == "escape" || key == "tab" || (key == "left" && e.keystroke.modifiers.alt) {
                self.settings.input_active = false;
                if key == "escape" {
                    cx.notify();
                    return;
                }
            } else {
                if key == "enter" {
                    if self.settings.active_input().buffer.marked.is_none() {
                        self.settings_action(
                            if self.settings.page == Page::Privacy {
                                Op::ApplyCount(self.settings.editing_secondary)
                            } else {
                                Op::SaveNetwork
                            },
                            w,
                            cx,
                        );
                    }
                } else if self.settings.active_input().buffer.marked.is_none() {
                    match self.settings.active_input_mut().edit_key(e, true, w, cx) {
                        Ok(true) => self.editor_changed(w, cx),
                        Ok(false) => (),
                        Err(msg) => {
                            self.settings.notice = Some(msg.into());
                            cx.notify();
                        }
                    }
                }
                return;
            }
        }
        if self.settings.sidebar.dragging() {
            if key == "escape" {
                self.finish_drag(false, w, cx);
            }
            return;
        }
        if key == "escape" || (key == "left" && e.keystroke.modifiers.alt) {
            if self.settings.listening.is_some() || self.settings.confirm.is_some() {
                self.settings_action(Op::Cancel, w, cx)
            } else {
                self.leave_settings(w, cx)
            }
        } else if key == "tab" {
            if self.settings.listening.take().is_some() {
                self.settings.notice = None;
                cx.notify();
            }
            if e.keystroke.modifiers.shift {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
        } else if let Some(i) = self.settings.listening {
            let result = self.assign_key(i, hotkey::event(e), cx);
            self.settings.notice = result.err().map(|e| e.to_string());
            if self.settings.notice.is_none() {
                self.settings.listening = None;
            }
            cx.notify()
        }
    }
    fn assign_key(&mut self, i: usize, next: String, cx: &mut Context<Self>) -> Result<()> {
        ensure!(
            next != "Ctrl + Shift + Z" && next != "Ctrl + Y",
            "该组合键已用于重做"
        );
        ensure!(
            hotkey::valid(&next, i == 0),
            "请使用 Ctrl 或 Alt 组合键，应用内也可用功能键"
        );
        let mut prefs = self.prefs.clone();
        ensure!(
            !prefs
                .keys
                .iter()
                .enumerate()
                .any(|(n, k)| n != i && k == &next)
                && !(i != 0 && self.key.label.as_ref() == Some(&next)),
            "该组合键已分配给其他操作"
        );
        prefs.keys[i] = next;
        self.apply_options(prefs, cx)
    }
}

fn action(title: &'static str, op: Op, style: Button, cx: &Context<Launcher>) -> Stateful<Div> {
    div()
        .id(title)
        .aria_label(title)
        .action_button(
            style,
            1,
            cx.listener(move |this, _, w, cx| this.settings_action(op, w, cx)),
        )
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .h(px(COMPACT))
        .px(px(11.))
        .gap(px(8.))
}
fn switch_button(title: &'static str, on: bool, op: Op, cx: &Context<Launcher>) -> Stateful<Div> {
    let p = palette(cx);
    action(title, op, p.quiet, cx)
        .group("switch")
        .aria_toggled(on.into())
        .flex_none()
        .w(px(60.))
        .h(px(38.))
        .px_0()
        .rounded_full()
        .child(prompts::toggle(on, p))
}
pub(super) fn space(bytes: i64) -> String {
    if bytes >= MIB {
        format!("{:.1} MiB", bytes as f64 / MIB as f64)
    } else if bytes >= 1024 {
        format!("{} KiB", (bytes + 1023) / 1024)
    } else {
        format!("{bytes} B")
    }
}
fn group(label: &'static str, p: &Palette, rows: Vec<Div>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .mb(px(16.))
        .child(
            div()
                .text_size(px(13.))
                .text_color(rgb(p.muted))
                .child(label),
        )
        .child(
            div()
                .rounded(px(12.))
                .bg(rgb(p.panel))
                .border_1()
                .border_color(rgb(p.line))
                .px(px(14.))
                .children(rows),
        )
}
fn row(
    title: &'static str,
    desc: impl Into<String>,
    control: impl IntoElement,
    p: &Palette,
) -> Div {
    let desc = desc.into();
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(48.))
        .py(px(if desc.is_empty() { 6. } else { 12. }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .when(!desc.is_empty(), |s| {
                    s.child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(p.muted))
                            .line_height(px(19.))
                            .child(desc),
                    )
                }),
        )
        .child(control)
}
impl Settings {
    pub(super) fn confirmation(&self, update: &updates::State) -> prompts::Confirmation {
        let confirm = self.confirm.expect("pending setting");
        let impact;
        let (title, desc, ok, danger) = match confirm {
            Op::Clear => (
                "清空全部剪贴板历史？",
                "将删除所有文字和图片记录，保留便签和系统剪贴板。删除后无法撤销。",
                "确认清空",
                true,
            ),
            Op::Limit {
                image,
                keep,
                approved,
            } => {
                impact = format!(
                    "{}保留上限调整为 {keep} 条，将删除最早的 {} 条记录（约 {}）。此操作无法撤销，便签不受影响。",
                    if image { "图片" } else { "文字" },
                    approved.count,
                    space(approved.bytes)
                );
                ("减少历史保留上限？", impact.as_str(), "确认调整", true)
            }
            Op::Install => {
                impact = match update {
                    updates::State::Staged(r, _) => r.installation_details(),
                    _ => "请重新检查更新。".into(),
                };
                ("安装新版本？", impact.as_str(), "安装更新", false)
            }
            Op::Reset => (
                "恢复默认快捷键？",
                "仅还原此插件的快捷键，其他插件保持不变。",
                "恢复默认",
                false,
            ),
            _ => (
                "开启剪贴板历史？",
                plugins::HISTORY.detail,
                "开启记录",
                false,
            ),
        };
        let label = match confirm {
            Op::Limit { approved, .. } => format!("删除 {} 条记录", approved.count),
            _ => ok.to_owned(),
        };
        (title.into(), desc.into(), label, danger)
    }
    fn network_change(&self, prefs: &Options) -> Result<Option<(Network, Download)>> {
        let net = Network::normalized(self.route, self.input.buffer.value())?;
        let mut download = self.download.clone();
        if download.source != Source::GitHub && download.accelerator == Accelerator::Custom {
            download.prefix = self.secondary.buffer.value().into();
        }
        let download = download.normalized()?;
        Ok((net != prefs.network || download != prefs.download).then_some((net, download)))
    }
    fn composing_network(&self) -> bool {
        self.input.buffer.marked.is_some() || self.secondary.buffer.marked.is_some()
    }
    fn secondary_field(kind: Kind) -> bool {
        matches!(kind, Kind::Prefix | Kind::ImageCount)
    }
    pub(super) fn focus_input(&mut self, kind: Kind) -> bool {
        if self.active_input().buffer.marked.is_some() {
            return false;
        }
        self.editing_secondary = Self::secondary_field(kind);
        self.input_active = true;
        true
    }
    pub(super) fn active_input(&self) -> &Field {
        if self.editing_secondary {
            &self.secondary
        } else {
            &self.input
        }
    }
    pub(super) fn active_input_mut(&mut self) -> &mut Field {
        if self.editing_secondary {
            &mut self.secondary
        } else {
            &mut self.input
        }
    }
    #[cfg(not(test))]
    pub(super) fn refresh_usage(&mut self, db: &Store) {
        if self.visible
            && self.page == Page::Privacy
            && let Ok(usage) = Self::history_usage(db)
        {
            self.usage = usage;
        }
    }
    pub(super) fn settings_input(
        &mut self,
        focus: &FocusHandle,
        cx: &mut Context<Launcher>,
    ) -> (Option<Div>, Option<Div>) {
        let active = self.input_active;
        let editing = self.editing_secondary;
        let mut render = |field: &mut Field, kind: Kind| {
            let secondary = Self::secondary_field(kind);
            field
                .render(kind, active && editing == secondary, focus, cx)
                .on_mouse_down_out(cx.listener(move |app, _, _, cx| {
                    if app.settings.input_active
                        && app.settings.editing_secondary == secondary
                        && app.settings.active_input().buffer.marked.is_none()
                    {
                        app.settings.input_active = false;
                        cx.notify();
                    }
                }))
        };
        match self.page {
            Page::Privacy => (
                Some(render(&mut self.input, Kind::TextCount)),
                Some(render(&mut self.secondary, Kind::ImageCount)),
            ),
            Page::About => (
                Some(render(&mut self.input, Kind::Proxy)),
                (self.download.accelerator == Accelerator::Custom)
                    .then(|| render(&mut self.secondary, Kind::Prefix)),
            ),
            _ => (None, None),
        }
    }
    pub(super) fn has_input(&self) -> bool {
        self.visible && matches!(self.page, Page::About | Page::Privacy)
    }
    fn body(
        &self,
        app: &Launcher,
        (first, second): (Option<Div>, Option<Div>),
        cx: &Context<Launcher>,
    ) -> Div {
        let p = palette(cx);
        let prefs = &app.prefs;
        let capture = prefs.capture;
        let btn = |t, op, style| action(t, op, style, cx).child(t);
        let sw = |t, d: &str, on, op| row(t, d, switch_button(t, on, op, cx), p);
        let seg = |opts: Vec<(&'static str, Op, bool)>| {
            prompts::segment_track(p).children(opts.into_iter().map(|(title, cmd, on)| {
                prompts::segment(on, p, |style| btn(title, cmd, style))
                    .w_auto()
                    .min_w(px(62.))
                    .px(px(13.))
            }))
        };
        let note = |msg: &'static str| div().text_size(px(13.)).text_color(rgb(p.muted)).child(msg);
        let body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .px(px(PAGE_INSET))
            .pt(px(if self.page == Page::About { 6. } else { 16. }))
            .pb(px(EDGE));
        let body = match self.page {
            Page::General => {
                let theme = cx.global::<Theme>().preference;
                body.child(group(
                    "外观",
                    p,
                    vec![row(
                        "主题",
                        "",
                        seg(vec![
                            (
                                "跟随系统",
                                Op::Theme(Preference::System),
                                theme == Preference::System,
                            ),
                            (
                                "浅色",
                                Op::Theme(Preference::Light),
                                theme == Preference::Light,
                            ),
                            (
                                "深色",
                                Op::Theme(Preference::Dark),
                                theme == Preference::Dark,
                            ),
                        ]),
                        p,
                    )],
                ))
                .child(group(
                    "启动与关闭",
                    p,
                    vec![
                        sw(
                            "登录 Windows 时启动",
                            "登录后静默启动到系统托盘，不显示主窗口。",
                            app.login,
                            Op::Login,
                        ),
                        row(
                            "关闭主窗口时",
                            "",
                            seg(vec![
                                (
                                    "每次询问",
                                    Op::Close(Closing::Ask),
                                    prefs.closing == Closing::Ask,
                                ),
                                (
                                    "最小化到托盘",
                                    Op::Close(Closing::Tray),
                                    prefs.closing == Closing::Tray,
                                ),
                                (
                                    "退出程序",
                                    Op::Close(Closing::Exit),
                                    prefs.closing == Closing::Exit,
                                ),
                            ]),
                            p,
                        ),
                    ],
                ))
                .child(note("单击托盘图标恢复主窗口，右键打开快捷菜单。"))
            }
            Page::Keys => {
                let keyrow = |i: usize| {
                    let label = LABELS[i];
                    let listening = self.listening == Some(i);
                    let key = action(
                        label,
                        Op::Listen(i),
                        if listening { p.selected } else { p.secondary },
                        cx,
                    )
                    .when_else(
                        listening,
                        |b| b.child("按下新组合键…"),
                        |b| {
                            b.aria_keyshortcuts(spoken_keys(&prefs.keys[i]))
                                .child(key_group(&prefs.keys[i], p))
                        },
                    );
                    row(label, "", key, p)
                };
                let capture = self.plugin == Some(Section::Capture);
                let local = key_slots(self.plugin.unwrap_or_default())
                    .filter(|&i| i != 0)
                    .map(keyrow)
                    .collect();
                body.when(self.plugin == Some(Section::Notes), |s| {
                    s.child(group(
                        "保存与存储",
                        p,
                        vec![row(
                            "自动保存",
                            "停止输入约 0.65 秒后保存到本机，也可以按 Ctrl + S。",
                            note("已开启"),
                            p,
                        )],
                    ))
                })
                .when(capture, |s| {
                    s.child(group("全局快捷键", p, vec![keyrow(0)]))
                })
                .child(group("应用内快捷键", p, local))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(if self.notice.is_some() {
                                    p.error
                                } else {
                                    p.muted
                                }))
                                .truncate()
                                .child(self.notice.clone().unwrap_or_else(|| {
                                    if capture {
                                        "点击按键修改 · Esc 取消 · 选区内保留 F1–F4"
                                    } else {
                                        "点击按键修改 · Esc 取消"
                                    }
                                    .into()
                                })),
                        )
                        .child(btn(
                            "恢复默认",
                            Op::Reset,
                            p.available(
                                p.quiet,
                                key_slots(self.plugin.unwrap_or_default())
                                    .any(|i| prefs.keys[i] != DEFAULTS[i]),
                            ),
                        )),
                )
            }
            Page::Capture => body
                .child(group(
                    "截图",
                    p,
                    vec![sw(
                        "双击选区复制",
                        "也可以按 Enter 复制截图。",
                        capture.double,
                        Op::Double,
                    )],
                ))
                .child(group(
                    "录屏",
                    p,
                    vec![sw(
                        "默认显示鼠标指针",
                        "麦克风与按键演示仍需在录制前手动开启。",
                        capture.pointer,
                        Op::Pointer,
                    )],
                ))
                .child(group(
                    "提取文字",
                    p,
                    vec![row(
                        "优先识别语言",
                        "使用本机语言包。",
                        seg(vec![
                            ("自动", Op::Language(0), capture.language == 0),
                            ("中文", Op::Language(1), capture.language == 1),
                            ("英文", Op::Language(2), capture.language == 2),
                        ]),
                        p,
                    )],
                )),
            Page::Privacy => self.privacy(
                body,
                app,
                first.expect("text count"),
                second.expect("image count"),
                cx,
            ),
            Page::Sidebar => body.min_h_0().child(app.sidebar_settings(cx)),
            Page::About => self.about(body, app, first.expect("network editor"), second, cx),
        };
        body.when_some(
            self.notice
                .clone()
                .filter(|_| !matches!(self.page, Page::Keys | Page::About | Page::Privacy)),
            |s, n| s.child(div().text_color(rgb(p.error)).truncate().child(n)),
        )
    }
}
impl Settings {
    pub(super) fn available(section: Section) -> bool {
        !plugin_pages(section).is_empty()
    }

    pub(super) fn is_main(&self) -> bool {
        self.visible && self.plugin.is_none()
    }

    pub(super) fn panel(
        &self,
        app: &Launcher,
        proxy: (Option<Div>, Option<Div>),
        cx: &Context<Launcher>,
    ) -> Div {
        let p = palette(cx);
        const NAV: f32 = 154.;
        let mut nav = div()
            .w(px(NAV))
            .flex_none()
            .px(px(12.))
            .pt(px(8.))
            .mb(px(16.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .border_r_1()
            .border_color(rgb(p.line));
        let pages = self.plugin.map_or(MAIN_PAGES, plugin_pages);
        for &(page, name, glyph) in pages {
            let on = self.page == page;
            nav = nav.child(
                action(
                    name,
                    Op::Page(page),
                    if on { p.selected } else { p.segment },
                    cx,
                )
                .aria_selected(on)
                .justify_start()
                .border_2()
                .border_color(rgba(0))
                .px(px(9.))
                .gap(px(8.))
                .h(px(REGULAR))
                .when(on, |s| {
                    s.relative().child(
                        div()
                            .absolute()
                            .left_0()
                            .top(px(8.))
                            .w(px(3.))
                            .h(px(16.))
                            .rounded_full()
                            .bg(rgb(p.accent)),
                    )
                })
                .child(icon(glyph, 18., if on { p.accent } else { p.muted }))
                .child(name),
            );
        }
        let title = match self.plugin {
            Some(Section::Notes) => "便签设置",
            Some(Section::History) => "剪贴板设置",
            Some(Section::Capture) => "截图设置",
            _ => "设置",
        };
        let section = pages
            .iter()
            .find(|(page, _, _)| *page == self.page)
            .map(|(_, name, _)| *name)
            .unwrap_or_default();
        let back = match app.library.section {
            Section::Home => "返回首页",
            Section::Market => "返回市场",
            _ => "返回插件",
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .mt(px(16.))
                    .mb(px(8.))
                    .h(px(REGULAR))
                    .px(px(PAGE_INSET))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .w(px(NAV - 10.))
                            .child(
                                back_button("settings-back", back, p).on_click(
                                    cx.listener(|this, _, w, cx| this.leave_settings(w, cx)),
                                ),
                            )
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(20.))
                                    .child(title),
                            ),
                    )
                    .when(self.is_main(), |s| {
                        s.child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(18.))
                                .child(section),
                        )
                    })
                    .child(div().flex_1())
                    .when_else(
                        self.page == Page::About,
                        |s| {
                            s.child(
                                action("下载与代理", Op::Connections, p.secondary, cx)
                                    .child(icon(Icon::Network, 16., p.muted))
                                    .text_size(px(13.))
                                    .child("下载与代理"),
                            )
                        },
                        |s| {
                            if self.page == Page::Privacy {
                                return s.child(self.history_status(p));
                            }
                            s.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_color(rgb(p.muted))
                                    .text_size(px(12.))
                                    .child(icon(Icon::Check, 15., p.success))
                                    .child("更改自动保存"),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .when(pages.len() > 1, |s| s.child(nav))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .child(
                                div()
                                    .id(("settings-pane", self.page as usize))
                                    .when_else(
                                        self.page == Page::Sidebar,
                                        |s| s.flex().flex_col().min_h_0(),
                                        |s| s.overflow_y_scroll().track_scroll(&self.scroll),
                                    )
                                    .flex_1()
                                    .min_w_0()
                                    .child(self.body(app, proxy, cx)),
                            )
                            .when(self.page != Page::Sidebar, |s| {
                                s.child(self.bar.render(self.scroll.clone(), p))
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_prefix_and_transport_are_validated_and_saved_together() -> Result<()> {
        let mut prefs = Options::default();
        let mut form = Settings::default();
        assert!(form.network_change(&prefs)?.is_none());
        form.download.accelerator = Accelerator::Custom;
        form.route = Route::Manual;
        form.input = Field::new("127.0.0.1:7890");
        form.secondary = Field::new("http://cdn.example");
        assert!(form.network_change(&prefs).is_err());
        form.secondary = Field::new("https://cdn.example/path");
        (prefs.network, prefs.download) = form.network_change(&prefs)?.unwrap();
        assert_eq!(prefs.network.proxy, "http://127.0.0.1:7890");
        assert_eq!(prefs.download.prefix, "https://cdn.example/path/");
        assert!(form.network_change(&prefs)?.is_none());
        form.download = prefs.download.clone();
        form.download.source = Source::GitHub;
        form.secondary = Field::new("invalid hidden draft");
        let (_, download) = form.network_change(&prefs)?.unwrap();
        assert_eq!(download.source, Source::GitHub);
        assert_eq!(download.prefix, prefs.download.prefix);
        Ok(())
    }

    #[test]
    fn main_settings_and_plugin_shortcuts_are_disjoint() {
        let mut slots = Vec::new();
        for plugin in plugins::CATALOG {
            let pages = plugin_pages(plugin.section);
            for (page, _, _) in pages {
                assert!(!MAIN_PAGES.iter().any(|(host, _, _)| page == host));
            }
            let keys = key_slots(plugin.section);
            assert_eq!(
                !keys.is_empty(),
                pages.iter().any(|(p, _, _)| *p == Page::Keys)
            );
            if let Some((i, _)) = plugin.shortcut {
                assert!(keys.contains(&i));
            }
            slots.extend(keys);
        }
        slots.sort_unstable();
        assert_eq!(slots, (0..DEFAULTS.len()).collect::<Vec<_>>());
    }
}
