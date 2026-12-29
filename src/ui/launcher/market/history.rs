//! Release history for each bundled plugin.
use super::*;

impl Launcher {
    pub(super) fn history_panel(&self, history: &History, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let plugin = history.plugin;
        let mut rows = div()
            .id(gpui::SharedString::from(format!("releases-{}", plugin.id)))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .rounded(px(PANEL_RADIUS))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel));
        let pending = plugin
            .change
            .as_ref()
            .filter(|_| !history.releases.iter().any(|r| r.version == plugin.version));
        if let Some(change) = pending {
            rows = rows.child(release_row(
                plugin.version,
                change.published,
                change.summary,
                true,
                p,
            ));
        }
        for release in &history.releases {
            rows = rows.child(release_row(
                &release.version,
                &release.published,
                &release.changes,
                release.version == plugin.version,
                p,
            ));
        }
        if pending.is_none() && history.releases.is_empty() {
            rows = rows
                .items_center()
                .justify_center()
                .text_color(rgb(p.muted))
                .text_size(px(14.))
                .child("此插件暂无更新说明");
        }
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .px(px(PAGE_INSET))
            .pt(px(8.))
            .pb(px(EDGE))
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(44.))
                    .child(
                        back_button("history-back", "返回市场", p)
                            .on_click(cx.listener(|this, _, w, cx| this.leave_history(w, cx))),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(20.))
                            .child("更新日志"),
                    ),
            )
            .child(self.plugin_card(plugin, false, cx))
            .child(
                div().flex().items_center().h(px(28.)).mt(px(4.)).child(
                    div()
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("版本记录"),
                ),
            )
            .when_some(self.market.error, |s, message| {
                s.child(
                    div()
                        .text_color(rgb(p.error))
                        .text_size(px(13.))
                        .child(message),
                )
            })
            .child(rows)
    }
}

fn release_row(version: &str, date: &str, changes: &str, current: bool, p: &Palette) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(px(16.))
        .px(px(20.))
        .py(px(16.))
        .border_b_1()
        .border_color(rgb(p.line))
        .child(
            div()
                .size(px(8.))
                .mt(px(7.))
                .rounded_full()
                .bg(rgb(if current { p.success } else { p.muted })),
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
                        .when(current, |s| {
                            s.child(
                                div()
                                    .rounded(px(5.))
                                    .px(px(7.))
                                    .bg(rgb(p.success_bg))
                                    .text_color(rgb(p.success))
                                    .child("当前版本"),
                            )
                        })
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_color(rgb(p.muted))
                                .child(format!("发布于 {date}")),
                        ),
                )
                .child(
                    div()
                        .text_size(px(14.))
                        .line_height(px(21.))
                        .child(changes.to_owned()),
                ),
        )
}
