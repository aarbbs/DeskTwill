//! Published releases and local installs are distinct. Only the explicit
//! backfill action may use the network here, never opening or reading the log.
use super::*;

impl Launcher {
    fn complete_plugin_history(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.market.busy.is_some() {
            return;
        }
        let Some((plugin, _)) = self.market.depot.installed.get(id) else {
            return;
        };
        let plugin = plugin.clone();
        let id = plugin.id.clone();
        self.market.busy = Some(HISTORY_JOB.into());
        self.market.notice = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { plugin.history() })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.market.busy = None;
                let saved =
                    result.and_then(|notes| this.library.database()?.complete_history(&id, &notes));
                this.market.notice = Some(if saved.is_err() {
                    ("补齐失败，已有日志仍可查看，请稍后重试", true)
                } else if this.market.history.as_ref().is_some_and(|h| h.id == id)
                    && this.show_history(&id, cx).is_err()
                {
                    ("日志已保存，请重新打开日志页", true)
                } else {
                    ("已补齐当前版本及此前的更新日志", false)
                });
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn history_panel(
        &self,
        card: &Card<'_>,
        history: &History,
        cx: &Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let current = card
            .enabled
            .map(|_| card.upgrade_from.as_ref().unwrap_or(&card.version));
        let pending = current != Some(&card.version)
            && !history.releases.iter().any(|r| r.version == card.version);
        let can_complete = card.native.is_none()
            && current.is_some_and(|v| {
                !history
                    .releases
                    .iter()
                    .any(|r| &r.version == v && r.sequence.is_some())
            });
        let mut rows = div()
            .id(gpui::SharedString::from(format!("releases-{}", card.id)))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .rounded(px(13.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel));
        if pending {
            let label = if !card.compatible {
                "需新版主程序"
            } else if current.is_some() {
                "待更新"
            } else {
                "未安装"
            };
            rows = rows.child(release_row(
                &card.version,
                card.date,
                card.changes,
                label,
                None,
                p,
            ));
        }
        for release in &history.releases {
            let label = if current == Some(&release.version) {
                "当前版本"
            } else if !release.was_installed {
                "未安装过"
            } else if current.is_none() && release.version == card.version {
                "已卸载"
            } else if card.native.is_none() && release.installed_on.is_none() {
                "曾安装"
            } else {
                ""
            };
            rows = rows.child(release_row(
                &release.version,
                &release.published,
                &release.changes,
                label,
                release.installed_on.as_deref(),
                p,
            ));
        }
        if !pending && history.releases.is_empty() {
            rows = rows
                .items_center()
                .justify_center()
                .text_color(rgb(p.muted))
                .text_size(px(14.))
                .child("此插件暂无更新说明");
        }
        let (notice, error) = if self.market.busy.as_deref() == Some(HISTORY_JOB) {
            ("正在补齐更新日志…", false)
        } else if self.market.busy.as_deref() == Some(card.id) {
            ("正在校验插件包和版本日志…", false)
        } else {
            self.market.notice.unwrap_or((
                if can_complete {
                    "旧版记录可能不完整，点击「补齐日志」获取以前的发布说明。"
                } else if history.releases.is_empty() && card.native.is_none() {
                    "安装时将一并保存此前所有版本的更新日志。"
                } else {
                    "日志保存在本机，可离线查看。仅实际安装过的版本显示安装日期。"
                },
                false,
            ))
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .px(px(22.))
            .pt(px(8.))
            .pb(px(18.))
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .h(px(44.))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(21.))
                            .child("更新日志"),
                    )
                    .child(
                        div()
                            .id("history-back")
                            .aria_label("返回插件市场")
                            .tab_index(1)
                            .button(p.quiet)
                            .h(px(32.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(13.))
                            .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                            .child(icon(Icon::Back, 16., p.accent))
                            .child("返回市场")
                            .on_click(cx.listener(|this, _, w, cx| this.leave_history(w, cx))),
                    ),
            )
            .child(self.plugin_card(card, false, cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(28.))
                    .mt(px(4.))
                    .child(
                        div()
                            .text_size(px(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("版本记录"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .text_size(px(13.))
                            .text_color(rgb(p.muted))
                            .child(if card.native.is_some() {
                                "随主程序提供".to_owned()
                            } else {
                                format!("本机已保存 {} 条日志", history.releases.len())
                            })
                            .when(can_complete, |s| {
                                let id = card.id.to_owned();
                                s.child(
                                    div()
                                        .id("history-complete")
                                        .aria_label("补齐日志")
                                        .tab_index(2)
                                        .button(if self.market.busy.is_some() {
                                            p.disabled
                                        } else {
                                            p.selected
                                        })
                                        .px(px(10.))
                                        .h(px(28.))
                                        .flex()
                                        .items_center()
                                        .rounded(px(7.))
                                        .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                                        .child("补齐日志")
                                        .on_click(cx.listener(move |this, _, w, cx| {
                                            w.focus(&this.focus, cx);
                                            this.complete_plugin_history(&id, cx);
                                        })),
                                )
                            }),
                    ),
            )
            .child(rows)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(13.))
                    .text_color(rgb(if error { p.error } else { p.muted }))
                    .child(icon(Icon::History, 16., p.muted))
                    .child(notice),
            )
    }
}

fn release_row(
    version: &str,
    date: &str,
    changes: &str,
    status: &'static str,
    installed: Option<&str>,
    p: &Palette,
) -> Div {
    let current = status == "当前版本";
    let (fg, bg) = if status == "未安装过" {
        (p.muted, p.base)
    } else if current {
        (p.success, p.success_bg)
    } else {
        (p.selected.fg, p.stage)
    };
    div()
        .flex()
        .flex_none()
        .gap(px(14.))
        .px(px(20.))
        .py(px(16.))
        .border_b_1()
        .border_color(rgb(p.line))
        .child(
            div()
                .size(px(8.))
                .mt(px(7.))
                .rounded_full()
                .bg(rgb(if status.is_empty() { p.muted } else { fg })),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .text_size(px(12.))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_size(px(15.))
                                .child(format!("v{version}")),
                        )
                        .when(!status.is_empty(), |s| {
                            s.child(
                                div()
                                    .rounded(px(5.))
                                    .px(px(7.))
                                    .bg(rgb(bg))
                                    .text_color(rgb(fg))
                                    .child(status),
                            )
                        })
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_color(rgb(p.muted))
                                .child(format!("发布于 {date}")),
                        )
                        .when_some(installed, |s, day| {
                            s.child(
                                div()
                                    .text_color(rgb(p.muted))
                                    .child(format!("·  安装于 {day}")),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(21.))
                        .child(changes.to_owned()),
                ),
        )
}
