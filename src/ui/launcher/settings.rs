use super::super::theme::Button;
use super::*;
use crate::hotkey::{self, DEFAULTS, LABELS};
use anyhow::{Result, ensure};
use gpui::Stateful;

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
const PAGES: [(Page, &str, Icon); 6] = [
    (Page::General, "常规", Icon::Tune),
    (Page::Keys, "快捷键", Icon::Keys),
    (Page::Capture, "截图与录屏", Icon::Capture),
    (Page::Privacy, "内容与隐私", Icon::Shield),
    (Page::Sidebar, "侧栏", Icon::Pin),
    (Page::About, "更新与关于", Icon::Refresh),
];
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
    Limit { keep: i64, remove: i64 },
    Clear,
    Check,
    Auto,
    Install,
    Cancel,
    Confirm,
}
#[derive(Default)]
pub(super) struct Settings {
    pub(super) visible: bool,
    page: Page,
    pub(super) listening: Option<usize>,
    pub(super) notice: Option<String>,
    confirm: Option<Op>,
}
impl Launcher {
    pub(super) fn open_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.prompt.is_some()
            || self.library.confirming()
            || self.settings.visible
            || !self.save_before_close(cx)
        {
            return;
        }
        self.login = desktop::login();
        self.settings.visible = true;
        w.focus(&self.focus, cx);
        cx.notify()
    }
    pub(super) fn open_sidebar_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.open_settings(w, cx);
        if self.settings.visible {
            self.settings.page = Page::Sidebar;
        }
    }
    pub(super) fn leave_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.settings = Settings {
            page: self.settings.page,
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
            self.reveal_welcome(w, cx);
        }
        if !desktop::isolated() {
            cx.spawn(async move |view, cx| {
                loop {
                    if view
                        .update(cx, |this, cx| {
                            if this.prefs.auto_update
                                && !this.busy
                                && this.prompt.is_none()
                                && !matches!(this.update, updates::State::Ready)
                            {
                                this.check_update(true, cx)
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                    cx.background_executor()
                        .timer(Duration::from_secs(12 * 3600))
                        .await;
                }
            })
            .detach()
        }
    }
    fn check_update(&mut self, auto: bool, cx: &mut Context<Self>) {
        if desktop::isolated() {
            self.update = updates::State::Error("隔离桌面不访问网络");
            cx.notify();
            return;
        }
        if matches!(
            self.update,
            updates::State::Checking | updates::State::Downloading | updates::State::Ready
        ) {
            return;
        }
        self.update = updates::State::Checking;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let res = cx
                .background_executor()
                .spawn(async { updates::check() })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.update = match res {
                    Ok(Some(r)) => updates::State::Found(r),
                    Ok(None) => updates::State::Current,
                    Err(_) => updates::State::Error("检查失败，请检查网络或发布包"),
                };
                if auto && this.prefs.auto_update && !this.busy {
                    this.install_update(true, cx)
                }
                cx.notify()
            });
        })
        .detach()
    }
    fn install_update(&mut self, auto: bool, cx: &mut Context<Self>) {
        let updates::State::Found(release) = &self.update else {
            return;
        };
        let release = release.clone();
        self.update = updates::State::Downloading;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let package = release.clone();
            let download = cx
                .background_executor()
                .spawn(async move { updates::download(package) })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.update = if this.busy || (auto && !this.prefs.auto_update) {
                    updates::State::Found(release)
                } else {
                    match download {
                        Err(_) => updates::State::Error("下载或校验失败，已保留当前版本"),
                        Ok(path) => {
                            if updates::install(path).is_ok() {
                                updates::State::Ready
                            } else {
                                updates::State::Error("安装失败，请检查程序目录权限")
                            }
                        }
                    }
                };
                cx.notify()
            });
        })
        .detach()
    }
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
            Op::Clear => self.library.clear_history(cx)?,
            Op::Limit { keep, remove } => {
                if let LimitChange::NeedsConfirmation(remove) =
                    self.library.set_limit(keep, remove, cx)?
                {
                    self.settings.confirm = Some(Op::Limit { keep, remove });
                }
            }
            Op::Reset => p.keys = DEFAULTS.map(String::from),
            Op::Auto => p.auto_update = !p.auto_update,
            Op::Check => self.check_update(false, cx),
            Op::Install => self.install_update(false, cx),
            _ => return Ok(()),
        }
        if matches!(
            op,
            Op::Close(_) | Op::Double | Op::Pointer | Op::Language(_) | Op::Reset | Op::Auto
        ) {
            self.apply_options(p, cx)?;
            if matches!(op, Op::Auto) && self.prefs.auto_update {
                self.check_update(true, cx)
            }
        }
        cx.notify();
        Ok(())
    }
}
impl Launcher {
    fn settings_action(&mut self, action: Op, w: &mut Window, cx: &mut Context<Self>) {
        w.focus(&self.focus, cx);
        self.settings.listening = None;
        self.settings.notice = None;
        match action {
            Op::Page(page) => {
                self.settings.confirm = None;
                self.settings.page = page;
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
        if key == "f10" {
            let frame = w.render_to_image().unwrap();
            assert_eq!(
                frame.width() * super::super::MAIN_HEIGHT,
                frame.height() * super::super::MAIN_WIDTH
            );
            frame
                .save(match self.settings.page {
                    Page::General => ".local/previews/settings.png",
                    Page::Keys => ".local/previews/settings-keys.png",
                    Page::Privacy if matches!(self.settings.confirm, Some(Op::Limit { .. })) => {
                        ".local/previews/limit-confirm.png"
                    }
                    Page::Privacy => ".local/previews/settings-privacy.png",
                    Page::Capture => ".local/previews/settings-capture.png",
                    Page::Sidebar => ".local/previews/settings-sidebar.png",
                    Page::About => ".local/previews/settings-update.png",
                })
                .unwrap();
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
    let p = palette(cx);
    div()
        .id(title)
        .aria_label(title)
        .tab_index(1)
        .button(style)
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .h(px(32.))
        .px(px(11.))
        .gap(px(7.))
        .focus_visible(|s| s.border_2().border_color(rgb(p.text)))
        .on_click(cx.listener(move |this, _, w, cx| this.settings_action(op, w, cx)))
}
fn group(label: &'static str, p: &Palette, rows: Vec<Div>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .mb(px(15.))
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
        .gap(px(7.))
        .min_h(px(46.))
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
    fn body(&self, app: &Launcher, cx: &Context<Launcher>) -> Div {
        let p = palette(cx);
        let prefs = &app.prefs;
        let capture = prefs.capture;
        let btn = |t, op, style| action(t, op, style, cx).child(t);
        let sw = |t, d: &str, on: bool, op| {
            row(
                t,
                d,
                action(t, op, p.quiet, cx)
                    .group("switch")
                    .aria_toggled(on.into())
                    .w(px(60.))
                    .h(px(38.))
                    .px_0()
                    .rounded_full()
                    .child(prompts::toggle(on, p)),
                p,
            )
        };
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
            .px(px(22.))
            .py(px(16.));
        if let Some(confirm) = self.confirm {
            let impact;
            let (title, desc, ok, danger) = match confirm {
                Op::Clear => (
                    "清空全部剪贴板历史？",
                    "将删除所有文字和图片记录，保留便签和系统剪贴板。删除后无法撤销。",
                    "确认清空",
                    true,
                ),
                Op::Limit { keep, remove } => {
                    impact = format!(
                        "改为保留 {keep} 条后，将立即删除最早的 {remove} 条记录。此操作无法撤销，便签不受影响。"
                    );
                    ("减少历史保留条数？", impact.as_str(), "确认调整", true)
                }
                Op::Install => (
                    "安装新版本？",
                    "从项目发布页下载并校验程序。下次启动时使用新版本，个人数据保留。",
                    "安装更新",
                    false,
                ),
                Op::Reset => (
                    "恢复默认快捷键？",
                    "将还原全部快捷键设置。",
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
            return body.h_full().justify_center().child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .p(px(22.))
                    .bg(rgb(p.panel))
                    .rounded(px(14.))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(18.))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(p.muted))
                            .child(desc.to_owned()),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(btn("取消", Op::Cancel, p.secondary))
                            .child(btn(
                                ok,
                                Op::Confirm,
                                if danger { p.danger } else { p.primary },
                            )),
                    ),
            );
        }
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
                let keyrow = |i: usize, enabled: bool| {
                    let label = LABELS[i];
                    let listening = self.listening == Some(i);
                    let key = action(
                        label,
                        Op::Listen(i),
                        if listening { p.selected } else { p.secondary },
                        cx,
                    )
                    .child(if listening {
                        "按下新组合键…".into()
                    } else {
                        prefs.keys[i].clone()
                    });
                    row(
                        label,
                        "",
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .when(!enabled, |s| s.child(note("插件已停用")))
                            .child(key),
                        p,
                    )
                };
                let local = (1..4)
                    .map(|i| keyrow(i, true))
                    .chain(plugins::CATALOG.into_iter().filter_map(|plugin| {
                        let (i, _) = plugin.shortcut?;
                        Some(keyrow(i, plugin.enabled(prefs)))
                    }))
                    .collect();
                body.child(group("全局快捷键", p, vec![keyrow(0, true)]))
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
                                        "点击按键修改 · Esc 取消 · 选区内保留 F1–F4".into()
                                    })),
                            )
                            .child(btn("恢复默认", Op::Reset, p.quiet)),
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
            Page::Privacy => {
                let n = app.library.limit();
                body.child(group(
                    "剪贴板历史",
                    p,
                    vec![
                        if plugins::CLIPS.enabled(prefs) {
                            sw(
                                "记录剪贴板历史",
                                "暂停后仍可查看已有记录。",
                                app.library.recording,
                                Op::Record(!app.library.recording),
                            )
                        } else {
                            row(
                                "记录剪贴板历史",
                                "请先在插件市场启用剪贴板。",
                                note("已停用"),
                                p,
                            )
                        },
                        row(
                            "最多保留",
                            "同时受 128 MiB 上限约束。",
                            prompts::segment_track(p).children(prompts::LIMITS.map(
                                |(count, label)| {
                                    prompts::segment(n == count, p, |style| {
                                        btn(
                                            label,
                                            Op::Limit {
                                                keep: count,
                                                remove: 0,
                                            },
                                            style,
                                        )
                                    })
                                },
                            )),
                            p,
                        ),
                        row(
                            "清空历史",
                            "仅清理 DeskTwill 的剪贴板历史。",
                            btn("清空历史", Op::Clear, p.dismiss),
                            p,
                        ),
                    ],
                ))
                .child(group(
                    "便签",
                    p,
                    vec![row(
                        "自动保存",
                        "停止输入约 0.65 秒后保存，也可以按 Ctrl + S。",
                        note(if plugins::NOTES.enabled(prefs) {
                            "已开启"
                        } else {
                            "已停用"
                        }),
                        p,
                    )],
                ))
                .child(note("内容保存在本机。复制密码或验证码前，请先暂停记录。"))
            }
            Page::Sidebar => body.child(app.sidebar_settings(cx)),
            Page::About => {
                let control = match app.update {
                    updates::State::Found(_) => {
                        btn("安装更新", Op::Install, p.primary).into_any_element()
                    }
                    updates::State::Downloading
                    | updates::State::Checking
                    | updates::State::Ready => div().into_any_element(),
                    _ => btn("检查更新", Op::Check, p.primary).into_any_element(),
                };
                body.child(group(
                    "DeskTwill",
                    p,
                    vec![row(
                        "当前版本",
                        format!("{} · Windows x64", env!("CARGO_PKG_VERSION")),
                        icon(Icon::Mark, 27., p.accent),
                        p,
                    )],
                ))
                .child(group(
                    "版本更新",
                    p,
                    vec![
                        row("检查新版本", app.update.label(), control, p),
                        sw(
                            "自动更新",
                            "空闲时检查并安装，下一次启动时生效。",
                            prefs.auto_update,
                            Op::Auto,
                        ),
                    ],
                ))
                .child(note("发布渠道 · github.com/aarbbs/DeskTwill/releases"))
            }
        };
        body.when_some(
            self.notice.clone().filter(|_| self.page != Page::Keys),
            |s, n| s.child(div().text_color(rgb(p.error)).truncate().child(n)),
        )
    }
}
impl Settings {
    pub(super) fn panel(&self, app: &Launcher, cx: &Context<Launcher>) -> Div {
        let p = palette(cx);
        let mut nav = div()
            .w(px(154.))
            .flex_none()
            .px(px(12.))
            .pt(px(8.))
            .mb(px(16.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .border_r_1()
            .border_color(rgb(p.line));
        for (page, name, glyph) in PAGES {
            let on = self.page == page;
            nav = nav.child(
                action(
                    name,
                    Op::Page(page),
                    if on { p.selected } else { p.quiet },
                    cx,
                )
                .aria_selected(on)
                .justify_start()
                .gap(px(9.))
                .h(px(39.))
                .child(icon(glyph, 18., if on { p.accent } else { p.muted }))
                .child(name),
            );
        }
        div().flex().flex_1().min_w_0().min_h_0().child(nav).child(
            div()
                .id(("settings-pane", self.page as usize))
                .overflow_y_scroll()
                .flex_1()
                .min_w_0()
                .child(self.body(app, cx)),
        )
    }
}
