mod history;

const HISTORY_JOB: &str = "#history";

use super::{
    packages::{self, Catalog, Depot},
    plugins::Plugin,
    *,
};
use anyhow::{Context as _, Result};
use gpui::Stateful;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    All,
    Updates,
    Installed,
    Enabled(bool),
}

#[derive(Default)]
pub(super) struct Market {
    tab: Tab,
    pub(super) depot: Depot,
    history: Option<History>,
    busy: Option<String>,
    confirm: Option<String>,
    notice: Option<(&'static str, bool)>,
}

struct History {
    id: String,
    releases: Vec<crate::store::PluginRelease>,
}

// A catalog entry can exist before installation or disappear after it.
// In either case the installed module keeps its own version and metadata.
struct Card<'a> {
    id: &'a str,
    name: &'a str,
    description: &'a str,
    changes: &'a str,
    date: &'a str,
    version: String,
    upgrade_from: Option<String>,
    enabled: Option<bool>,
    native: Option<&'static Plugin>,
    compatible: bool,
    added: bool,
}

impl Card<'_> {
    fn visible(&self, tab: Tab) -> bool {
        match tab {
            Tab::All => true,
            Tab::Installed => self.native.is_none() && self.enabled.is_some(),
            Tab::Updates => self.compatible && self.upgrade_from.is_some(),
            Tab::Enabled(value) => self.enabled == Some(value),
        }
    }

    fn unread(&self, prefs: &Options) -> bool {
        !self.date.is_empty() && prefs.plugin_seen.get(self.id) != Some(&self.version)
    }
}

impl Market {
    fn blocked(&self, id: &str, action: Action) -> bool {
        self.busy.as_deref().is_some_and(|job| {
            !matches!(action, Action::History) && (job == id || !matches!(action, Action::Open))
        })
    }

    pub(super) fn new(library: &Library) -> Self {
        match library.database().and_then(Depot::load) {
            Ok(depot) => Self {
                depot,
                ..Default::default()
            },
            Err(_) => Self {
                notice: Some(("无法读取本地插件", true)),
                ..Default::default()
            },
        }
    }

    fn cards<'a>(&'a self, prefs: &Options) -> Vec<Card<'a>> {
        let mut cards = Vec::new();
        for (id, available) in self.depot.catalog.iter().chain(
            self.depot
                .installed
                .iter()
                .filter(|(id, _)| !self.depot.catalog.contains_key(*id))
                .map(|(id, (m, _))| (id, m)),
        ) {
            let local = self.depot.installed.get(id);
            let m = match local {
                Some((current, _)) if current.version >= available.version => current,
                _ => available,
            };
            cards.push(Card {
                id,
                name: &m.name,
                version: m.version.to_string(),
                date: &m.published,
                description: &m.description,
                changes: &m.changes,
                enabled: local.map(|(_, on)| *on),
                native: None,
                compatible: m.api == packages::API,
                added: local.is_none(),
                upgrade_from: local
                    .filter(|(old, _)| old.version < m.version)
                    .map(|(old, _)| old.version.to_string()),
            });
        }
        cards.sort_by_key(|c| std::cmp::Reverse((c.upgrade_from.is_some(), c.date)));
        for p in plugins::CATALOG {
            cards.push(Card {
                id: p.id,
                name: p.title,
                version: p.version.to_owned(),
                date: p.change.as_ref().map_or("", |c| c.published),
                description: p.description,
                changes: p.change.as_ref().map_or("", |c| c.summary),
                enabled: Some(p.enabled(prefs)),
                native: Some(p),
                compatible: true,
                added: p.change.as_ref().is_some_and(|c| c.added),
                upgrade_from: None,
            });
        }
        cards
    }

    pub(super) fn news(&self, prefs: &Options) -> Option<String> {
        let cards = self.cards(prefs);
        let updates = cards.iter().filter(|c| c.visible(Tab::Updates)).count();
        if updates > 0 {
            return Some(format!("{updates} 个插件可更新"));
        }
        let unread = cards.iter().filter(|c| c.unread(prefs)).count();
        (unread > 0).then(|| format!("{unread} 项插件动态"))
    }

    pub(super) fn viewing_history(&self) -> bool {
        self.history.is_some()
    }

    #[cfg(all(test, feature = "visual-tests"))]
    pub(super) fn has_uninstalled_releases(&self) -> bool {
        self.history
            .as_ref()
            .is_some_and(|h| h.releases.iter().any(|r| !r.was_installed))
    }

    #[cfg(all(test, feature = "visual-tests"))]
    pub(super) fn has_packages(&self) -> bool {
        !self.depot.catalog.is_empty()
    }
}

#[derive(Clone, Copy)]
enum Action {
    History,
    Open,
    Toggle(bool),
    Install,
    Remove,
    Cancel,
}

impl Launcher {
    pub(super) fn enter_market(&mut self, cx: &mut Context<Self>) {
        self.market.tab = Tab::All;
        self.market.history = None;
        self.market.confirm = None;
        if self.prefs.refresh_market {
            self.refresh_market(cx);
        }
    }

    pub(super) fn show_plugin_changes(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let tab = if self
            .market
            .cards(&self.prefs)
            .iter()
            .any(|p| p.visible(Tab::Updates))
        {
            Tab::Updates
        } else {
            Tab::All
        };
        self.library_command(Command::Go(Section::Market), w, cx);
        if self.library.section == Section::Market {
            self.select_market_tab(tab, w, cx);
        }
    }

    fn mark_seen(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(card) = self
            .market
            .cards(&self.prefs)
            .into_iter()
            .find(|c| c.id == id && c.unread(&self.prefs))
        else {
            return;
        };
        let mut prefs = self.prefs.clone();
        prefs.plugin_seen.insert(id.to_owned(), card.version);
        if self.apply_options(prefs, cx).is_err() {
            self.market.notice = Some(("无法保存已读状态", true));
        }
    }

    fn show_history(&mut self, id: &str, cx: &mut Context<Self>) -> Result<()> {
        let releases = self.library.database()?.plugin_history(id)?;
        self.market.history = Some(History {
            id: id.to_owned(),
            releases,
        });
        self.mark_seen(id, cx);
        Ok(())
    }

    pub(super) fn leave_history(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.market.history = None;
        self.market.confirm = None;
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn select_market_tab(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        self.market.tab = tab;
        self.market.confirm = None;
        self.market.history = None;
        w.focus(&self.focus, cx);
        cx.notify();
    }

    fn refresh_market(&mut self, cx: &mut Context<Self>) {
        if self.market.busy.is_some() {
            return;
        }
        self.market.busy = Some(String::new());
        self.market.confirm = None;
        self.market.notice = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let index = cx
                .background_executor()
                .spawn(async { Catalog::refresh() })
                .await;
            let _ =
                view.update(cx, |this, cx| {
                    this.market.busy = None;
                    let result = index.and_then(|catalog| {
                        this.market.depot.refresh(this.library.database()?, catalog)
                    });
                    this.market.notice = Some(if result.is_ok() {
                        ("已刷新插件目录", false)
                    } else {
                        ("刷新失败，仍可使用本地目录和已安装插件", true)
                    });
                    if this.market.history.as_ref().is_some_and(|h| {
                        !this.market.cards(&this.prefs).iter().any(|c| c.id == h.id)
                    }) {
                        this.market.history = None;
                    }
                    cx.notify();
                });
        })
        .detach();
    }

    fn install_plugin(&mut self, id: &str, cx: &mut Context<Self>) -> Result<()> {
        let package = self
            .market
            .depot
            .catalog
            .get(id)
            .context("无此插件")?
            .clone();
        let updating = self.market.depot.installed.contains_key(id);
        let installed_id = id.to_owned();
        self.market.busy = Some(id.to_owned());
        self.market.notice = None;
        cx.spawn(async move |view, cx| {
            let verified = cx
                .background_executor()
                .spawn(async move { package.download() })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.market.busy = None;
                let result =
                    verified.and_then(|v| this.market.depot.install(this.library.database()?, v));
                this.market.notice = Some(match (result.is_ok(), updating) {
                    (true, true) => ("插件已更新，无需重启", false),
                    (true, false) => ("安装成功，可以直接打开插件", false),
                    (false, true) => ("更新失败，已保留原版本和本地日志", true),
                    (false, false) => ("安装失败，请检查网络、插件包和版本日志", true),
                });
                if result.is_ok() {
                    if this
                        .market
                        .history
                        .as_ref()
                        .is_some_and(|h| h.id == installed_id)
                    {
                        if this.show_history(&installed_id, cx).is_err() {
                            this.market.history = None;
                            this.market.notice = Some(("已安装，但无法读取本地更新日志", true));
                        }
                    } else {
                        this.mark_seen(&installed_id, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    pub(super) fn open_entry(
        &mut self,
        id: &str,
        origin: Section,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.library.confirming() || self.market.blocked(id, Action::Open) {
            return;
        }
        if let Some(p) = plugins::CATALOG.into_iter().find(|p| p.id == id) {
            self.library_command(Command::Go(p.section), w, cx);
        } else if let Some((m, true)) = self.market.depot.installed.get(id)
            && m.api == packages::API
        {
            self.open_tool(m.clone(), origin, w, cx);
        }
    }

    fn market_action(
        &mut self,
        id: &str,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if self.market.blocked(id, action) {
            return Ok(());
        }
        let confirm = self.market.confirm.take();
        self.market.notice = None;
        let native = plugins::CATALOG.into_iter().find(|p| p.id == id);
        match action {
            Action::History => self.show_history(id, cx)?,
            Action::Open => self.open_entry(id, Section::Market, w, cx),
            Action::Toggle(enabled) => {
                if let Some(plugin) = native {
                    let mut prefs = self.prefs.clone();
                    prefs.plugins.insert(plugin.id.into(), enabled);
                    if !enabled && let Some(consent) = plugin.consent {
                        (consent.apply)(&mut self.library, false, cx)?;
                    }
                    self.apply_options(prefs, cx)?;
                    self.tray.set_plugins(
                        plugins::NOTES.enabled(&self.prefs),
                        plugins::CLIPS.enabled(&self.prefs),
                    );
                } else {
                    self.market
                        .depot
                        .enable(self.library.database()?, id, enabled)?;
                }
            }
            Action::Install => self.install_plugin(id, cx)?,
            Action::Remove if confirm.as_deref() == Some(id) => {
                self.market.depot.remove(self.library.database()?, id)?;
                self.market.history = None;
                self.market.notice = Some(("已卸载插件，更新日志保留在本机", false));
            }
            Action::Remove => self.market.confirm = Some(id.to_owned()),
            Action::Cancel => {}
        }
        Ok(())
    }

    pub(super) fn market_panel(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let tab = self.market.tab;
        let mut cards = self.market.cards(&self.prefs);
        if let Some(history) = &self.market.history
            && let Some(card) = cards.iter().find(|c| c.id == history.id)
        {
            return self.history_panel(card, history, cx);
        }
        let mut filters = prompts::segment_track(p);
        for (filter, label) in [
            (Tab::All, "全部"),
            (Tab::Updates, "可更新"),
            (Tab::Installed, "已安装"),
            (Tab::Enabled(true), "已启用"),
            (Tab::Enabled(false), "未启用"),
        ] {
            let n = cards.iter().filter(|c| c.visible(filter)).count();
            let button = div()
                .id(label)
                .aria_label(label)
                .tab_index(1)
                .flex()
                .items_center()
                .justify_center()
                .focus_visible(|s| s.border_2().border_color(rgb(p.text)))
                .on_click(cx.listener(move |this, _, w, cx| this.select_market_tab(filter, w, cx)))
                .child(format!("{label}  {n}"));
            filters = filters.child(
                prompts::segment(tab == filter, p, |style| button.button(style))
                    .w_auto()
                    .min_w(px(72.))
                    .px(px(12.)),
            );
        }
        cards.retain(|c| c.visible(tab));
        let compact = cards.len() >= 4;
        let list = div()
            .id(match tab {
                Tab::All => "market-list",
                Tab::Updates => "market-updates",
                Tab::Installed => "market-installed",
                Tab::Enabled(true) => "market-enabled",
                Tab::Enabled(false) => "market-disabled",
            })
            .flex()
            .flex_col()
            .gap(px(if compact { 10. } else { 12. }))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .when(cards.is_empty(), |s| {
                s.items_center()
                    .justify_center()
                    .text_color(rgb(p.muted))
                    .child(match tab {
                        Tab::Updates => "暂无插件可更新",
                        Tab::Installed => "尚未安装独立插件，点击「全部」查找工具",
                        Tab::Enabled(true) => "还没有启用插件",
                        Tab::Enabled(false) => "已启用所有本机工具",
                        Tab::All => "暂无插件",
                    })
            })
            .children(cards.iter().map(|card| self.plugin_card(card, compact, cx)));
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
            .child(self.market_footer(cx))
    }

    fn market_footer(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let (message, error) = match self.market.busy.as_deref() {
            Some("") => ("正在刷新插件目录…", false),
            Some(HISTORY_JOB) => ("正在补齐更新日志…", false),
            Some(_) => ("正在校验插件包和版本日志…", false),
            None => self.market.notice.unwrap_or((
                if self.market.depot.offline {
                    "当前为离线目录，刷新后获取最新插件"
                } else {
                    "已缓存在线目录，已安装插件可离线使用"
                },
                false,
            )),
        };
        let auto = self.prefs.refresh_market;
        let button = |label: &'static str, id: &'static str, style| {
            div()
                .id(id)
                .aria_label(label)
                .tab_index(3)
                .button(style)
                .rounded(px(8.))
                .px(px(12.))
                .h(px(32.))
                .flex()
                .items_center()
                .gap(px(6.))
                .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
        };
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(12.))
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .h(px(52.))
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .child(
                        div()
                            .flex_1()
                            .text_color(rgb(if error { p.error } else { p.text }))
                            .child(message),
                    )
                    .child(
                        button("打开时刷新", "market-auto", p.quiet)
                            .group("switch")
                            .aria_toggled(auto.into())
                            .child(prompts::toggle(auto, p))
                            .child("打开时刷新")
                            .on_click(cx.listener(move |this, _, w, cx| {
                                w.focus(&this.focus, cx);
                                let mut prefs = this.prefs.clone();
                                prefs.refresh_market = !auto;
                                if this.apply_options(prefs, cx).is_err() {
                                    this.market.notice = Some(("无法保存刷新偏好", true));
                                } else if !auto {
                                    this.refresh_market(cx);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        button(
                            "刷新市场",
                            "market-update",
                            if self.market.busy.is_some() {
                                p.disabled
                            } else {
                                p.selected
                            },
                        )
                        .child(icon(Icon::Refresh, 15., p.accent))
                        .child("刷新市场")
                        .on_click(cx.listener(|this, _, w, cx| {
                            w.focus(&this.focus, cx);
                            this.refresh_market(cx);
                        })),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_color(rgb(p.muted))
                    .child(icon(Icon::Shield, 16., p.muted))
                    .child("独立插件仅处理你输入的文本。内置工具由主程序提供。"),
            )
    }

    fn plugin_card(&self, card: &Card<'_>, compact: bool, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let (fg, bg) = card.native.map_or((p.accent, p.stage), |n| n.colors(p));
        let button = |key: &str, label: &'static str, style, action| -> Stateful<Div> {
            let id = card.id.to_owned();
            let blocked = self.market.blocked(&id, action);
            div()
                .id(gpui::SharedString::from(format!("{key}-{id}")))
                .aria_label(format!("{label}{}", card.name))
                .tab_index(2)
                .button(if blocked { p.disabled } else { style })
                .rounded(px(8.))
                .h(px(34.))
                .px(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                .on_click(cx.listener(move |this, _, w, cx| {
                    w.focus(&this.focus, cx);
                    if this.market_action(&id, action, w, cx).is_err() {
                        this.market.notice = Some(("操作失败，请检查本地数据目录", true));
                    }
                    cx.notify();
                }))
                .child(label)
        };
        let mut actions = div().flex_none().flex().items_center().gap(px(4.));
        if self.market.confirm.as_deref() == Some(card.id) {
            actions = actions
                .child(button("cancel", "取消", p.secondary, Action::Cancel))
                .child(button("confirm", "确认卸载", p.danger, Action::Remove));
        } else {
            if !self.market.viewing_history() {
                actions = actions.child(
                    button("history", "更新日志", p.quiet, Action::History)
                        .text_color(rgb(p.accent)),
                );
            }
            if card.enabled.is_none() || card.upgrade_from.is_some() {
                actions = if card.compatible {
                    actions.child(button(
                        "install",
                        match (
                            self.market.busy.as_deref() == Some(card.id),
                            card.enabled.is_some(),
                        ) {
                            (true, true) => "更新中…",
                            (true, false) => "安装中…",
                            (false, true) => "更新",
                            (false, false) => "安装",
                        },
                        p.primary,
                        Action::Install,
                    ))
                } else {
                    actions.child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(p.warning))
                            .child("需新版主程序"),
                    )
                };
            }
            if let Some(enabled) = card.enabled {
                if enabled {
                    actions = actions.child(button("open", "打开", p.selected, Action::Open));
                }
                actions = actions.child(button(
                    "toggle",
                    if enabled { "停用" } else { "启用" },
                    if enabled { p.quiet } else { p.primary },
                    Action::Toggle(!enabled),
                ));
                if card.native.is_none() {
                    actions = actions.child(button("remove", "卸载", p.dismiss, Action::Remove));
                }
            }
        }
        let version = if let Some(old) = &card.upgrade_from {
            format!("v{old} → v{}", card.version)
        } else if card.native.is_some() {
            format!("内置 · v{}", card.version)
        } else {
            format!("v{}", card.version)
        };
        let detail = if card.upgrade_from.is_some() && !self.market.viewing_history() {
            card.changes.to_owned()
        } else {
            card.description.to_owned()
        };
        let state = match card.enabled {
            Some(true) => "已启用",
            Some(false) => "未启用",
            None => "未安装",
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(14.))
            .h(px(if compact { 77. } else { 98. }))
            .px(px(18.))
            .rounded(px(13.))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .child(
                div()
                    .size(px(46.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(13.))
                    .bg(rgb(bg))
                    .child(icon(card.native.map_or(Icon::Grid, |n| n.icon), 25., fg)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .text_size(px(12.))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(card.name.to_owned()),
                            )
                            .child(div().flex_none().text_color(rgb(p.muted)).child(version))
                            .when(
                                card.unread(&self.prefs) || card.upgrade_from.is_some(),
                                |s| {
                                    s.child(
                                        div()
                                            .px(px(6.))
                                            .rounded(px(5.))
                                            .text_color(rgb(p.selected.fg))
                                            .bg(rgb(p.stage))
                                            .child(if card.visible(Tab::Updates) {
                                                "可更新"
                                            } else if !card.compatible {
                                                "不兼容"
                                            } else if card.added {
                                                "新增"
                                            } else {
                                                "已更新"
                                            }),
                                    )
                                },
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(rgb(if card.enabled == Some(true) {
                                        p.success
                                    } else {
                                        p.muted
                                    }))
                                    .child(state),
                            ),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.muted))
                            .line_height(px(20.))
                            .max_h(px(40.))
                            .overflow_hidden()
                            .text_size(px(13.))
                            .child(detail),
                    ),
            )
            .child(actions)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn market_tracks_new_ids_and_only_offers_compatible_updates() {
        let mut market = Market::default();
        let mut prefs = Options::default();
        for p in plugins::CATALOG {
            prefs.plugin_seen.insert(p.id.into(), p.version.into());
        }
        let id = "new-tool".to_owned();
        let mut entry = packages::Manifest {
            id: id.clone(),
            name: "示例".into(),
            version: semver::Version::new(2, 0, 9),
            api: packages::API,
            description: "用途".into(),
            changes: "变化".into(),
            published: "2026-12-28".into(),
            sha256: "a".repeat(64),
        };
        market.depot.catalog.insert(id.clone(), entry.clone());
        assert_eq!(market.news(&prefs).as_deref(), Some("1 项插件动态"));
        prefs
            .plugin_seen
            .insert(id.clone(), entry.version.to_string());
        assert!(market.news(&prefs).is_none());
        market
            .depot
            .installed
            .insert(id.clone(), (entry.clone(), false));
        entry.version.patch = 10;
        market.depot.catalog.insert(id.clone(), entry.clone());
        assert_eq!(market.news(&prefs).as_deref(), Some("1 个插件可更新"));
        entry.api += 1;
        market.depot.catalog.insert(id, entry);
        assert_eq!(market.news(&prefs).as_deref(), Some("1 项插件动态"));
        assert!(market.cards(&prefs)[0].visible(Tab::Installed));
    }
}
