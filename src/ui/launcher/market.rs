mod history;

const HISTORY_JOB: &str = "#history";

use super::{
    packages::{self, Catalog, Depot},
    plugins::Plugin,
    *,
};
use anyhow::{Context as _, Result};
use gpui::Stateful;
use std::collections::BTreeMap;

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
    scroll: gpui::ScrollHandle,
    bar: super::super::text_field::Scrollbar,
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
    name: String,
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
            Tab::Installed => self.enabled.is_some(),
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
            if job.is_empty()
                && (plugins::CATALOG.iter().any(|p| p.id == id)
                    || matches!(action, Action::Toggle(_) | Action::Remove))
            {
                return false;
            }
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

    // Keep ordinals consistent across the market, home, rail and plugin views.
    // A refresh must not rename an installed version until it is updated.
    pub(super) fn duplicate_numbers(&self) -> BTreeMap<&str, usize> {
        let mut groups = BTreeMap::<&str, Vec<&str>>::new();
        for (m, _) in self.depot.installed.values() {
            groups.entry(&m.name).or_default().push(&m.id);
        }
        for (id, m) in &self.depot.catalog {
            if !self.depot.installed.contains_key(id) {
                groups.entry(&m.name).or_default().push(id);
            }
        }
        let mut numbers = BTreeMap::new();
        for (name, mut ids) in groups {
            if ids.len() > 1 || plugins::CATALOG.iter().any(|p| p.title == name) {
                ids.sort_unstable();
                numbers.extend(ids.into_iter().enumerate().map(|(i, id)| (id, i + 1)));
            }
        }
        numbers
    }

    fn cards<'a>(&'a self, prefs: &Options) -> Vec<Card<'a>> {
        let mut cards = Vec::new();
        let numbers = self.duplicate_numbers();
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
                name: navigation::display_name(&m.name, numbers.get(id.as_str()).copied()),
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
                name: p.title.into(),
                version: p.version.to_owned(),
                date: p.change.as_ref().map_or("", |c| c.published),
                description: p.description,
                changes: p.change.as_ref().map_or("", |c| c.summary),
                enabled: prefs.plugins.get(p.id).copied(),
                native: Some(p),
                compatible: true,
                added: p.change.as_ref().is_some_and(|c| c.added),
                upgrade_from: None,
            });
        }
        cards
    }

    pub(super) fn plugin_counts(&self, prefs: &Options) -> (usize, usize) {
        // Preferences can still contain IDs of built-ins removed from the catalog.
        let native = plugins::CATALOG
            .into_iter()
            .filter_map(|p| prefs.plugins.get(p.id).copied());
        let packages = self
            .depot
            .installed
            .values()
            .map(|(m, on)| *on && m.api == packages::API);
        native
            .chain(packages)
            .fold((0, 0), |(enabled, installed), on| {
                (enabled + usize::from(on), installed + 1)
            })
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
}

impl Launcher {
    pub(super) fn enter_market(&mut self, cx: &mut Context<Self>) {
        self.market.scroll.set_offset(Default::default());
        self.market.tab = Tab::All;
        self.market.history = None;
        self.market.confirm = None;
        self.check_market(cx);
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
        self.market.scroll.set_offset(Default::default());
        self.market.tab = tab;
        self.market.confirm = None;
        self.market.history = None;
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn check_market(&mut self, cx: &mut Context<Self>) {
        if self.prefs.manual_only
            || desktop::isolated()
            || (self.library.section == Section::Market && self.market.viewing_history())
            || self.prompt.is_some()
        {
            return;
        }
        self.checks.detect_change(&self.prefs.network);
        if self.checks.market.market_due() {
            self.refresh_market(false, cx);
        }
    }

    fn refresh_market(&mut self, manual: bool, cx: &mut Context<Self>) {
        if self.market.busy.is_some() {
            return;
        }
        let net = self.prefs.network.clone();
        self.market.busy = Some(String::new());
        self.market.confirm = None;
        self.market.notice = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let index = cx
                .background_executor()
                .spawn(async move { Catalog::refresh(&net) })
                .await;
            let _ =
                view.update(cx, |this, cx| {
                    this.market.busy = None;
                    let result = index.and_then(|catalog| {
                        this.market.depot.refresh(this.library.database()?, catalog)
                    });
                    this.checks.market.record(result.is_ok());
                    this.checks.save(this.library.database().ok());
                    this.market.notice = manual.then(|| match result {
                        Ok(()) => ("已刷新插件目录", false),
                        // Only show application messages, never raw response data or proxy details.
                        Err(error) => (
                            error
                                .downcast_ref::<&'static str>()
                                .copied()
                                .unwrap_or("刷新失败，仍可使用本地目录和已安装插件"),
                            true,
                        ),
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
        let net = self.prefs.network.clone();
        cx.spawn(async move |view, cx| {
            let verified = cx
                .background_executor()
                .spawn(async move { package.download(&net) })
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
            if self.library.section == p.section {
                self.library.return_to = origin;
            }
        } else if let Some((m, true)) = self.market.depot.installed.get(id)
            && m.api == packages::API
        {
            self.open_tool(m.clone(), origin, w, cx);
        }
    }

    fn change_native(
        &mut self,
        plugin: &Plugin,
        state: Option<bool>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let mut prefs = self.prefs.clone();
        if state != Some(true)
            && let Some(consent) = plugin.consent
        {
            (consent.apply)(&mut self.library, false, cx)?;
        }
        match state {
            Some(active) => {
                prefs.plugins.insert(plugin.id.into(), active);
            }
            None => {
                prefs.plugins.remove(plugin.id);
            }
        }
        self.apply_options(prefs, cx)?;
        if state.is_none() {
            self.library.unload(plugin.section);
        }
        Ok(())
    }

    pub(super) fn removal_confirmation(&self) -> prompts::Confirmation {
        let name = self
            .market
            .cards(&self.prefs)
            .into_iter()
            .find(|c| self.market.confirm.as_deref() == Some(c.id))
            .map(|c| c.name)
            .unwrap_or_else(|| "此插件".into());
        (
            "卸载插件？".into(),
            format!("「{name}」将从已安装列表中移除，相关功能将停止。本机数据和更新日志会保留。"),
            "确认卸载".into(),
            true,
        )
    }
    pub(super) fn resolve_removal(&mut self, accept: bool, w: &mut Window, cx: &mut Context<Self>) {
        if accept
            && let Some(id) = self.market.confirm.clone()
            && self.market_action(&id, Action::Remove, w, cx).is_err()
        {
            self.market.notice = Some(("卸载失败，请检查本地数据目录", true));
        }
        self.market.confirm = None;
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
                    self.change_native(plugin, Some(enabled), cx)?;
                } else {
                    self.market
                        .depot
                        .enable(self.library.database()?, id, enabled)?;
                }
            }
            Action::Install => {
                if let Some(plugin) = native {
                    self.change_native(plugin, Some(true), cx)?;
                    plugin.remember(self.library.database()?)?;
                    if self.market.viewing_history() {
                        self.show_history(id, cx)?;
                    }
                    self.mark_seen(id, cx);
                    self.market.notice = Some(("安装成功，可以直接打开插件", false));
                } else {
                    self.install_plugin(id, cx)?;
                }
            }
            Action::Remove if confirm.as_deref() == Some(id) => {
                if let Some(plugin) = native {
                    self.change_native(plugin, None, cx)?;
                } else {
                    self.market.depot.remove(self.library.database()?, id)?;
                }
                self.market.history = None;
                self.market.notice = Some(("已卸载插件，本机数据和更新日志已保留", false));
            }
            Action::Remove => {
                self.market.confirm = Some(id.to_owned());
                self.prompt = Some(Prompt::Confirm);
            }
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
            (Tab::Enabled(false), "已停用"),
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
            .track_scroll(&self.market.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .when(cards.is_empty(), |s| {
                s.items_center()
                    .justify_center()
                    .text_color(rgb(p.muted))
                    .child(match tab {
                        Tab::Updates => "暂无插件可更新",
                        Tab::Installed => "尚未安装插件，点击「全部」查找工具",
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
            .px(px(PAGE_INSET))
            .pt(px(8.))
            .pb(px(EDGE))
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(44.))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(20.))
                            .line_height(px(30.))
                            .child("插件市场"),
                    )
                    .child(filters),
            )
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
            .child(self.market_footer(cx))
    }

    fn market_footer(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let status = if self.prefs.manual_only && self.checks.market.failed() {
            "刷新未完成，仍可使用本地目录  ·  仅手动联网".to_owned()
        } else if self.checks.market.failed() {
            format!(
                "刷新未完成，仍可使用本地目录  ·  {}",
                self.checks.market.status()
            )
        } else if self.checks.market.started() {
            format!(
                "{}  ·  {}",
                if self.market.depot.offline {
                    "本地目录"
                } else {
                    "插件目录"
                },
                self.checks.market.status()
            )
        } else if self.market.depot.offline {
            "正在使用本地目录".to_owned()
        } else {
            "正在使用缓存目录".to_owned()
        };
        let (message, error): (&str, bool) = match self.market.busy.as_deref() {
            Some("") => ("正在刷新插件目录…", false),
            Some(HISTORY_JOB) => ("正在补齐更新日志…", false),
            Some(_) => ("正在校验插件包和版本日志…", false),
            None => self
                .market
                .notice
                .map_or((status.as_str(), false), |(m, e)| (m, e)),
        };
        let can_refresh = self.market.busy.is_none();
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(12.))
            .pt(px(14.))
            .border_t_1()
            .border_color(rgb(p.line))
            .text_size(px(13.))
            .child(
                div()
                    .id("market-status")
                    .role(gpui::Role::Label)
                    .aria_label(message.to_owned())
                    .flex_1()
                    .min_w_0()
                    .text_color(rgb(if error { p.error } else { p.muted }))
                    .child(message.to_owned()),
            )
            .child(
                div()
                    .id("market-update")
                    .aria_label("刷新市场")
                    .keyboard_button(p.available(p.selected, can_refresh), 3)
                    .rounded(px(8.))
                    .px(px(12.))
                    .h(px(COMPACT))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon(
                        Icon::Refresh,
                        15.,
                        if can_refresh { p.accent } else { p.disabled.fg },
                    ))
                    .child("刷新市场")
                    .when(can_refresh, |s| {
                        s.on_click(cx.listener(|this, _, w, cx| {
                            w.focus(&this.focus, cx);
                            this.refresh_market(true, cx);
                        }))
                    }),
            )
    }

    fn plugin_card(&self, card: &Card<'_>, compact: bool, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let (fg, bg) = card.native.map_or((p.muted, p.base), |n| n.colors(p));
        let button = |key: &str, label: &'static str, style, action| -> Stateful<Div> {
            let id = card.id.to_owned();
            let blocked = self.market.blocked(&id, action);
            div()
                .id(gpui::SharedString::from(format!("{key}-{id}")))
                .aria_label(format!("{label}{}", card.name))
                .keyboard_button(if blocked { p.disabled } else { style }, 2)
                .rounded(px(8.))
                .h(px(COMPACT))
                .px(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(13.))
                .on_click(cx.listener(move |this, _, w, cx| {
                    if blocked || this.market.blocked(&id, action) {
                        return;
                    }
                    w.focus(&this.focus, cx);
                    if this.market_action(&id, action, w, cx).is_err() {
                        this.market.notice = Some(("操作失败，请检查本地数据目录", true));
                    }
                    cx.notify();
                }))
                .child(label)
        };
        let mut actions = div().flex_none().flex().items_center().gap(px(4.));
        if !self.market.viewing_history() {
            actions = actions.child(
                button("history", "更新日志", p.quiet, Action::History).text_color(rgb(p.accent)),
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
                        .child("接口不匹配"),
                )
            };
        }
        if let Some(enabled) = card.enabled {
            let runnable = self
                .market
                .depot
                .installed
                .get(card.id)
                .is_none_or(|(m, _)| m.api == packages::API);
            if runnable {
                if enabled {
                    actions = actions.child(button("open", "打开", p.selected, Action::Open));
                }
                actions = actions.child(button(
                    "toggle",
                    if enabled { "停用" } else { "启用" },
                    if enabled { p.quiet } else { p.primary },
                    Action::Toggle(!enabled),
                ));
            } else if card.upgrade_from.is_none() {
                actions = actions.child(div().text_color(rgb(p.warning)).child("需更新插件"));
            }
            actions = actions.child(button("remove", "卸载", p.dismiss, Action::Remove));
        }
        let version = if let Some(old) = &card.upgrade_from {
            format!("v{old} → v{}", card.version)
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
            Some(false) => "已停用",
            None => "未安装",
        };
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
                    .child(icon(card.native.map_or(Icon::Grid, |n| n.icon), 24., fg)),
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
                                        gpui::SharedString::from(format!("name-{}", card.id)),
                                        card.name.to_owned(),
                                    )),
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
                            .id(gpui::SharedString::from(format!("detail-{}", card.id)))
                            .aria_label(format!("{}，{}", card.name, detail))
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
    fn native_installation_is_distinct_from_activation() {
        let market = Market::default();
        let mut prefs = Options::default();
        prefs.plugins.insert("text-count".into(), true);
        let count = |prefs: &Options, tab| {
            market
                .cards(prefs)
                .iter()
                .filter(|c| c.visible(tab))
                .count()
        };
        assert_eq!(market.plugin_counts(&prefs), (3, 3));
        assert_eq!(count(&prefs, Tab::Installed), 3);
        assert_eq!(count(&prefs, Tab::Enabled(false)), 0);
        prefs.plugins.insert("notes".into(), false);
        assert_eq!(market.plugin_counts(&prefs), (2, 3));
        assert_eq!(count(&prefs, Tab::Installed), 3);
        assert_eq!(count(&prefs, Tab::Enabled(false)), 1);
        for plugin in plugins::CATALOG {
            prefs.plugins.remove(plugin.id);
        }
        assert_eq!(market.plugin_counts(&prefs), (0, 0));
        assert_eq!(count(&prefs, Tab::Installed), 0);
        assert_eq!(count(&prefs, Tab::All), 3);
    }

    #[test]
    fn catalog_refresh_keeps_local_management_available() {
        let market = Market {
            busy: Some(String::new()),
            ..Default::default()
        };
        for action in [
            Action::Open,
            Action::Toggle(false),
            Action::Toggle(true),
            Action::Remove,
            Action::History,
        ] {
            assert!(!market.blocked("test-echo", action));
        }
        assert!(!market.blocked("notes", Action::Install));
        assert!(market.blocked("test-echo", Action::Install));
    }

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
        let mut duplicate = entry.clone();
        duplicate.id = "a-second-tool".into();
        market
            .depot
            .catalog
            .insert(duplicate.id.clone(), duplicate.clone());
        assert_eq!(market.duplicate_numbers()[id.as_str()], 2);
        assert_eq!(market.cards(&prefs)[0].name, "示例 #1");
        market.depot.catalog.remove(&duplicate.id);
        assert!(market.duplicate_numbers().is_empty());
        assert_eq!(market.news(&prefs).as_deref(), Some("1 项插件动态"));
        prefs
            .plugin_seen
            .insert(id.clone(), entry.version.to_string());
        assert!(market.news(&prefs).is_none());
        market
            .depot
            .installed
            .insert(id.clone(), (entry.clone(), false));
        assert_eq!(market.plugin_counts(&prefs), (3, 4));
        entry.version.patch = 10;
        market.depot.catalog.insert(id.clone(), entry.clone());
        assert_eq!(market.news(&prefs).as_deref(), Some("1 个插件可更新"));
        entry.api += 1;
        market.depot.catalog.insert(id, entry);
        assert_eq!(market.news(&prefs).as_deref(), Some("1 项插件动态"));
        assert!(market.cards(&prefs)[0].visible(Tab::Installed));
    }
}
