//! A single list of bundled Rust plugins, each with its own switch.
mod history;

use super::{plugins::Plugin, *};
use anyhow::Result;
use gpui::Stateful;

#[derive(Default)]
pub(super) struct Market {
    scroll: gpui::ScrollHandle,
    bar: super::super::text_field::Scrollbar,
    history: Option<History>,
    error: Option<&'static str>,
}

struct History {
    plugin: &'static Plugin,
    releases: Vec<crate::store::PluginRelease>,
}

impl Plugin {
    fn unread(&self, prefs: &Options) -> bool {
        self.change.is_some()
            && prefs.plugin_seen.get(self.id).map(String::as_str) != Some(self.version)
    }
}

impl Market {
    pub(super) fn image_error(&mut self, message: Option<&'static str>) {
        self.error = message;
    }
    pub(super) fn news(&self, prefs: &Options) -> Option<String> {
        let unread = plugins::CATALOG.iter().filter(|p| p.unread(prefs)).count();
        (unread > 0).then(|| format!("{unread} 项插件动态"))
    }

    pub(super) fn viewing_history(&self) -> bool {
        self.history.is_some()
    }
}

#[derive(Clone, Copy)]
enum Action {
    History,
    Open,
    Toggle(bool),
}

impl Launcher {
    pub(super) fn viewer_disabled(&mut self) {
        self.market.error = Some("图片工具已停用。请先启用插件，再重新打开图片。");
    }
    pub(super) fn enter_market(&mut self) {
        self.market.scroll.set_offset(Default::default());
        self.market.history = None;
        self.market.error = None;
    }

    fn mark_seen(&mut self, plugin: &Plugin, cx: &mut Context<Self>) {
        if !plugin.unread(&self.prefs) {
            return;
        }
        let mut prefs = self.prefs.clone();
        prefs
            .plugin_seen
            .insert(plugin.id.into(), plugin.version.into());
        if self.apply_options(prefs, cx).is_err() {
            self.market.error = Some("无法保存已读状态");
        }
    }

    fn show_history(&mut self, plugin: &'static Plugin, cx: &mut Context<Self>) -> Result<()> {
        self.market.history = Some(History {
            plugin,
            releases: self.library.database()?.plugin_history(plugin.id)?,
        });
        self.mark_seen(plugin, cx);
        Ok(())
    }

    pub(super) fn leave_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.market.history = None;
        self.market.error = None;
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn market_action(
        &mut self,
        plugin: &'static Plugin,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.market.error = None;
        match action {
            Action::History => self.show_history(plugin, cx)?,
            Action::Open => self.open_entry(plugin, Section::Market, w, cx),
            Action::Toggle(false) if plugin.section == Section::Viewer && self.busy => {
                self.market.error = Some("请先完成正在进行的操作。");
            }
            Action::Toggle(false)
                if plugin.section == Section::Viewer && self.close_before_disabling() =>
            {
                self.market.error = Some("关闭看图窗口后将停用图片工具。");
            }
            Action::Toggle(enabled) => self.set_plugin_enabled(plugin, enabled, cx)?,
        }
        Ok(())
    }

    pub(super) fn market_panel(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        if let Some(history) = &self.market.history {
            return self.history_panel(history, cx);
        }
        let compact = plugins::CATALOG.len() >= 4;
        let list = div()
            .id("market-list")
            .flex()
            .flex_col()
            .gap(px(if compact { 10. } else { 12. }))
            .track_scroll(&self.market.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .children(
                plugins::CATALOG
                    .iter()
                    .map(|plugin| self.plugin_card(plugin, compact, cx)),
            );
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
                div().flex().items_center().h(px(44.)).child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(20.))
                        .line_height(px(30.))
                        .child("插件市场"),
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
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .mr(px(-14.))
                    .pr(px(14.))
                    .child(list)
                    .child(self.market.bar.render(self.market.scroll.clone(), p)),
            )
    }

    fn plugin_card(&self, plugin: &'static Plugin, compact: bool, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let (fg, bg) = plugin.colors(p);
        let enabled = plugin.enabled(&self.prefs);
        let button = |key: &str, label: &'static str, style, action| -> Stateful<Div> {
            div()
                .id(gpui::SharedString::from(format!("{key}-{}", plugin.id)))
                .aria_label(format!("{label}{}", plugin.title))
                .keyboard_button(style, 2)
                .rounded(px(8.))
                .h(px(COMPACT))
                .px(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .on_click(cx.listener(move |this, _, w, cx| {
                    w.focus(&this.focus, cx);
                    if this.market_action(plugin, action, w, cx).is_err() {
                        this.market.error = Some("操作失败，请检查本地数据目录");
                    }
                    cx.notify();
                }))
        };
        let actions = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .when(!self.market.viewing_history(), |s| {
                s.child(
                    button("history", "查看更新日志 · ", p.quiet, Action::History)
                        .text_color(rgb(p.muted))
                        .gap(px(6.))
                        .when(plugin.unread(&self.prefs), |s| {
                            s.child(div().size(px(6.)).rounded_full().bg(rgb(p.accent)))
                        })
                        .child("更新日志"),
                )
            })
            .when(enabled, |s| {
                s.child(button("open", "打开", p.selected, Action::Open).child("打开"))
            })
            .child(
                button(
                    "toggle",
                    if enabled { "停用" } else { "启用" },
                    p.quiet,
                    Action::Toggle(!enabled),
                )
                .group("switch")
                .aria_toggled(enabled.into())
                .w(px(60.))
                .h(px(38.))
                .px_0()
                .rounded_full()
                .child(prompts::toggle(enabled, p)),
            );
        let detail = plugin.description.to_owned();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(12.))
            .h(px(if compact { 76. } else { 96. }))
            .px(px(18.))
            .rounded(px(PANEL_RADIUS))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .child(
                div()
                    .size(px(44.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(PANEL_RADIUS))
                    .bg(rgb(bg))
                    .child(icon(plugin.icon, 24., fg)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(12.))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(clipped_text(
                                        gpui::SharedString::from(format!("name-{}", plugin.id)),
                                        plugin.title.to_owned(),
                                    )),
                            )
                            .when(self.market.viewing_history(), |s| {
                                s.child(
                                    div()
                                        .flex_none()
                                        .text_color(rgb(p.muted))
                                        .child(format!("v{}", plugin.version)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.muted))
                            .line_height(px(20.))
                            .id(gpui::SharedString::from(format!("detail-{}", plugin.id)))
                            .aria_label(format!("{}，{}", plugin.title, detail))
                            .line_clamp(if compact { 1 } else { 2 })
                            .text_ellipsis()
                            .text_size(px(13.))
                            .child(clipped_text("description", detail)),
                    ),
            )
            .child(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reading_history_does_not_enable_a_plugin() {
        let mut prefs = Options::default();
        let market = Market::default();
        prefs.plugins.remove(plugins::CLIPS.id);
        assert_eq!(market.news(&prefs).as_deref(), Some("3 项插件动态"));
        prefs
            .plugin_seen
            .insert(plugins::CAPTURE.id.into(), plugins::CAPTURE.version.into());
        assert_eq!(market.news(&prefs).as_deref(), Some("2 项插件动态"));
        prefs
            .plugin_seen
            .insert("clipboard".into(), plugins::CLIPS.version.into());
        assert_eq!(market.news(&prefs).as_deref(), Some("1 项插件动态"));
        prefs
            .plugin_seen
            .insert(plugins::VIEWER.id.into(), plugins::VIEWER.version.into());
        assert!(market.news(&prefs).is_none());
        assert!(!plugins::CLIPS.enabled(&prefs));
    }
}
