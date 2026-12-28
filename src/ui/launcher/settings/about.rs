use super::*;
use updates::State;

fn section(p: &Palette, rows: Vec<Div>) -> Div {
    div()
        .flex_none()
        .rounded(px(PANEL_RADIUS))
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(p.panel))
        .px(px(14.))
        .children(
            rows.into_iter()
                .enumerate()
                .map(|(i, row)| row.when(i != 0, |s| s.border_t_1().border_color(rgb(p.line)))),
        )
}

fn item(
    glyph: Icon,
    title: impl Into<String>,
    detail: impl Into<String>,
    control: impl IntoElement,
    p: &Palette,
) -> Div {
    div()
        .flex()
        .items_center()
        .py(px(10.))
        .gap(px(12.))
        .child(icon(glyph, 19., p.muted).flex_none())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(title.into()))
                .child(
                    div()
                        .text_color(rgb(p.muted))
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .child(detail.into()),
                ),
        )
        .child(control)
}

impl Settings {
    pub(super) fn about(
        &self,
        body: Div,
        app: &Launcher,
        proxy: Div,
        prefix: Option<Div>,
        cx: &Context<Launcher>,
    ) -> Div {
        let p = palette(cx);
        let prefs = &app.prefs;
        let btn = |title, op, style| {
            action(title, op, style, cx)
                .flex_none()
                .text_size(px(13.))
                .child(title)
        };
        let switch = |glyph, title, detail: &str, on: bool, op| {
            item(glyph, title, detail, switch_button(title, on, op, cx), p)
        };
        let segment = |choices: Vec<(&'static str, Op, bool)>, enabled| {
            prompts::segment_track(p)
                .flex_none()
                .children(choices.into_iter().map(|(label, op, active)| {
                    prompts::segment(active, p, |style| {
                        btn(label, op, p.available(style, enabled || active))
                    })
                    .w_auto()
                    .px(px(10.))
                    .min_w(px(54.))
                }))
        };
        let caption = |text: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .mt(px(6.))
                .text_size(px(13.))
                .text_color(rgb(p.muted))
                .child(text)
        };
        let status = match &app.update {
            State::Idle if app.checks.available.is_some() => {
                format!("发现新版本 {}", app.checks.available.as_ref().unwrap())
            }
            State::Idle if app.checks.app.failed() => "上次检查未完成".into(),
            State::Idle if app.checks.app.started() => "上次检查未发现更新".into(),
            _ => app.update.label(),
        };
        let draft = self.network_change(prefs);
        let unsaved = self.composing_network() || !matches!(draft, Ok(None));
        let can_save = !self.composing_network() && matches!(draft, Ok(Some(_)));
        let detail = match &app.update {
            _ if unsaved && !app.update.busy() && !matches!(app.update, State::Staged(..)) => {
                "下载与代理有更改，请先保存设置。".into()
            }
            State::Staged(_, package) => {
                format!("来自 {} · 已校验 SHA-256 和版本号", package.source)
            }
            State::Error(_) | State::DownloadFailed(..) | State::Idle
                if app.checks.app.failed() && (!prefs.auto_check || prefs.manual_only) =>
            {
                "可手动重试，当前版本已保留。".into()
            }
            _ => format!(
                "{} · GitHub Releases · {}",
                prefs.channel.label(),
                app.checks.app.status()
            ),
        };
        let (action, op, enabled) = match app.update {
            State::Staged(..) => ("安装更新", Op::Install, !app.busy),
            State::Found(_) => ("下载更新", Op::Download, !unsaved),
            _ => ("检查更新", Op::Check, !app.update.busy() && !unsaved),
        };
        let mut rows = vec![item(
            Icon::Save,
            status,
            detail,
            btn(action, op, p.available(p.primary, enabled)),
            p,
        )];
        if let Some(release) = app.update.release().filter(|r| !r.notes.is_empty()) {
            rows.push(
                div()
                    .py(px(10.))
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(format!("{} 更新内容", release.version)),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.muted))
                            .text_size(px(13.))
                            .line_height(px(20.))
                            .child(release.notes.clone()),
                    ),
            );
        }
        rows.extend([
            switch(
                Icon::History,
                "自动检查更新",
                if prefs.manual_only {
                    "仅手动联网已开启。检查、下载和安装都需手动操作。"
                } else if prefs.auto_check {
                    "每天检查一次。新版本在后台下载，安装前需手动确认。"
                } else {
                    "仅手动检查。发现新版本后在后台下载，安装前需手动确认。"
                },
                prefs.auto_check,
                Op::Auto,
            ),
            switch(
                Icon::Bell,
                "有新版本时发送通知",
                "窗口在后台或托盘时发送 Windows 通知，点击可查看更新内容。",
                prefs.notify_update,
                Op::Notify,
            ),
            switch(
                Icon::Note,
                "更新后显示更新内容",
                "重启后显示本版本更新日志。关闭后仅在窗口右下角提示。",
                prefs.show_changes,
                Op::Changes,
            ),
            item(
                Icon::Refresh,
                "更新通道",
                "测试版可提前体验新功能。切回稳定版后，只有更高版本才会更新。",
                segment(
                    vec![
                        (
                            "稳定版",
                            Op::Channel(Channel::Stable),
                            prefs.channel == Channel::Stable,
                        ),
                        (
                            "测试版",
                            Op::Channel(Channel::Beta),
                            prefs.channel == Channel::Beta,
                        ),
                    ],
                    !app.update.busy(),
                ),
                p,
            ),
        ]);
        let mut body = body
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(14.))
                    .py(px(6.))
                    .child(brand(50.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(10.))
                                    .child(
                                        div()
                                            .text_size(px(21.))
                                            .line_height(px(29.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("DeskTwill"),
                                    )
                                    .child(
                                        div().text_color(rgb(p.muted)).text_size(px(13.)).child(
                                            concat!(
                                                "v",
                                                env!("CARGO_PKG_VERSION"),
                                                "  ·  Windows x64"
                                            ),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(rgb(p.muted))
                                    .child("桌面工具箱，集成截图、便签、剪贴板和可扩展插件。"),
                            ),
                    )
                    .child(btn("查看本版本更新", Op::ViewChanges, p.secondary)),
            )
            .child(section(p, rows))
            .child(caption("下载与代理"));
        let d = &self.download;
        let source = match d.source {
            Source::Auto => "GitHub API → 发布页文件 → 加速代理。",
            Source::GitHub => "仅使用 GitHub API 和发布页下载地址，不使用加速代理。",
            Source::Accelerator => "安装包仅走选定的加速代理。版本和摘要仍从 GitHub 获取。",
        };
        let mut downloads = vec![
            item(
                Icon::Save,
                "主程序下载线路",
                source,
                segment(
                    vec![
                        (
                            "自动选择",
                            Op::Source(Source::Auto),
                            d.source == Source::Auto,
                        ),
                        (
                            "仅 GitHub",
                            Op::Source(Source::GitHub),
                            d.source == Source::GitHub,
                        ),
                        (
                            "仅加速代理",
                            Op::Source(Source::Accelerator),
                            d.source == Source::Accelerator,
                        ),
                    ],
                    true,
                ),
                p,
            )
            .py(px(8.)),
        ];
        if d.source != Source::GitHub {
            downloads.push(
                item(
                    Icon::Network,
                    "加速代理",
                    if d.source == Source::Auto {
                        "先用所选地址，失败后尝试其余内置代理。"
                    } else {
                        "连接失败时不会切换到其他地址。"
                    },
                    segment(
                        vec![
                            (
                                "gh-proxy.com",
                                Op::Accelerator(Accelerator::Com),
                                d.accelerator == Accelerator::Com,
                            ),
                            (
                                "gh-proxy.org",
                                Op::Accelerator(Accelerator::Org),
                                d.accelerator == Accelerator::Org,
                            ),
                            (
                                "自定义",
                                Op::Accelerator(Accelerator::Custom),
                                d.accelerator == Accelerator::Custom,
                            ),
                        ],
                        true,
                    ),
                    p,
                )
                .py(px(8.)),
            );
            if let Some(prefix) = prefix {
                downloads.push(
                    div()
                        .py(px(10.))
                        .flex()
                        .gap(px(12.))
                        .items_center()
                        .child("HTTPS 前缀")
                        .child(div().flex_1().min_w_0().h(px(42.)).child(prefix)),
                );
            }
            downloads.push(div().py(px(8.)).text_size(px(12.)).line_height(px(18.)).text_color(rgb(p.muted)).child("加速服务商可看到你的 IP 和下载地址。程序会核对 GitHub 提供的 SHA-256 摘要和安装包版本。"));
        }
        let description = match self.route {
            Route::Auto => "系统代理 → 指定代理 → 环境代理 → 直连。",
            Route::Manual => "只使用指定代理，连接失败时不会切换到直连。",
            Route::Direct => "忽略系统、指定和环境代理。下载来源由上方线路决定。",
        };
        let network = vec![
            item(
                Icon::Network,
                "网络代理 · 主程序与插件市场",
                description,
                segment(
                    vec![
                        ("自动", Op::Route(Route::Auto), self.route == Route::Auto),
                        (
                            "仅指定代理",
                            Op::Route(Route::Manual),
                            self.route == Route::Manual,
                        ),
                        (
                            "仅直连",
                            Op::Route(Route::Direct),
                            self.route == Route::Direct,
                        ),
                    ],
                    true,
                ),
                p,
            )
            .py(px(8.)),
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .py(px(9.))
                .child("指定代理")
                .child(div().flex_1().min_w_0().h(px(42.)).child(proxy)),
            switch(
                Icon::Shield,
                "仅手动联网",
                "暂停主程序和插件市场的自动检查。已发出的请求可能继续完成。",
                prefs.manual_only,
                Op::ManualOnly,
            ),
        ];
        let error = self
            .notice
            .clone()
            .or_else(|| draft.err().map(|e| e.to_string()));
        body = body.child(section(p, downloads)).child(section(p, network));
        body.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.))
                        .text_color(rgb(if error.is_some() { p.error } else { p.muted }))
                        .child(error.unwrap_or_else(|| {
                            "支持 HTTP、HTTPS 和 SOCKS5。保存后，线路和代理对后续请求生效。".into()
                        })),
                )
                .child(btn(
                    "保存设置",
                    Op::SaveNetwork,
                    p.available(p.primary, can_save),
                )),
        )
    }
}
