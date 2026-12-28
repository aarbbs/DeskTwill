use super::*;
use plugins::Plugin;

#[derive(Default)]
pub(super) struct Market {
    enabled: Option<bool>,
    error: Option<String>,
}

impl Launcher {
    fn set_plugin(
        &mut self,
        plugin: &Plugin,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let mut prefs = self.prefs.clone();
        prefs.plugins.insert(plugin.id.into(), enabled);
        // Re-enabling the view must never resume recording without consent.
        if !enabled && let Some(consent) = plugin.consent {
            (consent.apply)(&mut self.library, false, cx)?;
        }
        self.apply_options(prefs, cx)?;
        self.tray.set_plugins(
            plugins::NOTES.enabled(&self.prefs),
            plugins::CLIPS.enabled(&self.prefs),
        );
        Ok(())
    }

    pub(super) fn market_panel(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let count = plugins::active(&self.prefs).count();
        let total = plugins::CATALOG.len();
        let mut filters = prompts::segment_track(p);
        for (filter, label, n) in [
            (None, "全部", total),
            (Some(true), "已启用", count),
            (Some(false), "未启用", total - count),
        ] {
            let button = div()
                .id(label)
                .aria_label(label)
                .tab_index(1)
                .flex()
                .items_center()
                .justify_center()
                .focus_visible(|s| s.border_2().border_color(rgb(p.text)))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.market.enabled = filter;
                    w.focus(&this.focus, cx);
                    cx.notify();
                }))
                .child(format!("{label}  {n}"));
            filters = filters.child(
                prompts::segment(self.market.enabled == filter, p, |style| {
                    button.button(style)
                })
                .w(px(82.)),
            );
        }
        let mut list = div()
            .id("market-list")
            .flex()
            .flex_col()
            .gap(px(12.))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll();
        let mut empty = true;
        for plugin in plugins::CATALOG {
            let enabled = plugin.enabled(&self.prefs);
            if self.market.enabled.is_some_and(|filter| filter != enabled) {
                continue;
            }
            empty = false;
            list = list.child(self.plugin_card(plugin, enabled, cx));
        }
        if empty {
            list = list
                .items_center()
                .justify_center()
                .text_color(rgb(p.muted))
                .child(if count == 0 {
                    "还没有启用插件"
                } else {
                    "已启用全部插件"
                });
        }
        let (message, color) = match self.market.error.as_deref() {
            Some(error) => (error, p.error),
            None => (
                "插件随应用提供。停用会保留数据，重新启用剪贴板后需手动开启记录。",
                p.muted,
            ),
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .px(px(22.))
            .pt(px(8.))
            .pb(px(18.))
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(44.))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(21.))
                            .line_height(px(30.))
                            .child("插件市场"),
                    )
                    .child(filters),
            )
            .child(list)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_size(px(13.))
                    .text_color(rgb(color))
                    .child(icon(Icon::Shield, 16., color))
                    .child(message.to_owned()),
            )
    }

    fn plugin_card(&self, plugin: &'static Plugin, enabled: bool, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let (fg, bg) = plugin.colors(p);
        let button = |id: &str, label: &'static str, style| {
            div()
                .id(gpui::SharedString::from(format!("{id}-{}", plugin.id)))
                .aria_label(format!("{label}{}", plugin.title))
                .tab_index(2)
                .button(style)
                .rounded(px(8.))
                .h(px(34.))
                .px(px(15.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
        };
        let action = if enabled { "停用" } else { "启用" };
        let toggle = button("toggle", action, if enabled { p.quiet } else { p.primary })
            .when(!enabled, |s| s.child(icon(Icon::Plus, 16., p.primary.fg)))
            .child(action)
            .on_click(cx.listener(move |this, _, w, cx| {
                w.focus(&this.focus, cx);
                this.market.error = this
                    .set_plugin(plugin, !enabled, cx)
                    .err()
                    .map(|_| "无法保存插件设置，请检查本地数据目录。".into());
                cx.notify();
            }));
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(16.))
            .h(px(98.))
            .px(px(18.))
            .rounded(px(13.))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .child(
                div()
                    .size(px(46.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(13.))
                    .bg(rgb(bg))
                    .child(icon(plugin.icon, 25., fg)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(plugin.title),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(if enabled { p.success } else { p.muted }))
                                    .child(if enabled { "已启用" } else { "未启用" }),
                            ),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.muted))
                            .text_size(px(13.))
                            .child(plugin.description),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(enabled, |s| {
                        s.child(
                            button("open", "打开", p.selected)
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.library_command(Command::Go(plugin.section), w, cx)
                                }))
                                .child("打开"),
                        )
                    })
                    .child(toggle),
            )
    }
}
