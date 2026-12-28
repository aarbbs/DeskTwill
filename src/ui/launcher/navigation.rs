//! Launch from installed metadata. Refreshing the catalog never changes a shortcut.
use super::*;
use gpui::SharedString;

pub(super) const SLOTS: usize = 4;

pub(super) struct Entry {
    pub id: String,
    pub title: String,
    pub description: String,
    pub native: Option<&'static plugins::Plugin>,
}

impl Entry {
    pub fn icon(&self) -> Icon {
        self.native.map_or(Icon::Text, |p| p.icon)
    }

    pub fn colors(&self, p: &Palette) -> (u32, u32) {
        self.native
            .map_or((p.accent, p.stage), |plugin| plugin.colors(p))
    }

    pub fn selected(&self, library: &Library) -> bool {
        self.native.map_or_else(
            || library.tool.id() == Some(self.id.as_str()),
            |plugin| library.section == plugin.section,
        )
    }

    fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || [&self.title, &self.description, &self.id]
                .iter()
                .any(|value| value.to_lowercase().contains(query))
    }
}

#[derive(Clone, Copy)]
enum Move {
    First,
    Up,
    Down,
    Hide,
}

fn ordered(prefs: &Options, mut entries: Vec<Entry>) -> Vec<Entry> {
    // Unknown, disabled and duplicate IDs cannot create extra items. Stable sorting
    // puts newly enabled tools after the saved order, before explicitly hidden ones.
    let positions: std::collections::BTreeMap<_, _> = prefs
        .sidebar_order
        .iter()
        .enumerate()
        .rev()
        .map(|(n, id)| (id, n))
        .collect();
    entries.sort_by_key(|e| {
        (
            prefs.sidebar_hidden.contains(&e.id),
            positions.get(&e.id).copied().unwrap_or(usize::MAX),
        )
    });
    entries
}

fn customize(prefs: &mut Options, entries: &[Entry], id: &str, action: Move) {
    let Some(index) = entries.iter().position(|e| e.id == id) else {
        return;
    };
    let n = entries
        .iter()
        .take_while(|e| !prefs.sidebar_hidden.contains(&e.id))
        .take(SLOTS)
        .count();
    let mut order: Vec<_> = entries.iter().map(|e| e.id.clone()).collect();
    match action {
        Move::First => {
            prefs.sidebar_hidden.remove(id);
            order.remove(index);
            order.insert(0, id.to_owned());
        }
        Move::Up if index > 0 && index < n => order.swap(index, index - 1),
        Move::Down if index + 1 < n => order.swap(index, index + 1),
        Move::Hide if index < n => {
            prefs.sidebar_hidden.insert(id.to_owned());
        }
        _ => return,
    }
    // Retain the slots of temporarily disabled tools across further edits.
    let mut active = order.into_iter();
    let mut seen = std::collections::BTreeSet::new();
    prefs.sidebar_order.retain(|key| seen.insert(key.clone()));
    for key in &mut prefs.sidebar_order {
        if entries.iter().any(|e| e.id == *key) {
            *key = active.next().unwrap();
        }
    }
    prefs.sidebar_order.extend(active);
}

impl Launcher {
    pub(super) fn entries(&self) -> Vec<Entry> {
        let native = plugins::active(&self.prefs).map(|p| Entry {
            id: p.id.into(),
            title: p.title.into(),
            description: p.description.into(),
            native: Some(p),
        });
        let installed = self
            .market
            .depot
            .installed
            .values()
            .filter(|(m, enabled)| *enabled && m.api == packages::API)
            .map(|(m, _)| Entry {
                id: m.id.clone(),
                title: m.name.clone(),
                description: m.description.clone(),
                native: None,
            });
        ordered(&self.prefs, native.chain(installed).collect())
    }

    pub(super) fn filtered_tools(&self) -> Vec<(usize, Entry)> {
        let query = self.library.tool_query.buffer.value().trim().to_lowercase();
        self.entries()
            .into_iter()
            .enumerate()
            .filter(|(_, e)| e.matches(&query))
            .collect()
    }

    fn arrange(&mut self, id: &str, action: Move, w: &mut Window, cx: &mut Context<Self>) {
        // A reorder can remove the focused button from this frame.
        w.focus(&self.focus, cx);
        let mut prefs = self.prefs.clone();
        customize(&mut prefs, &self.entries(), id, action);
        let error = self
            .apply_options(prefs, cx)
            .err()
            .map(|_| "无法保存侧栏设置，请检查本地数据目录");
        if self.settings.visible {
            self.settings.notice = error.map(String::from);
        } else {
            self.library.notice = error.map(|msg| (msg, true));
        }
        cx.notify();
    }

    pub(super) fn sidebar_settings(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let entries = self.entries();
        let count = entries
            .iter()
            .take_while(|e| !self.prefs.sidebar_hidden.contains(&e.id))
            .take(SLOTS)
            .count();
        let mut panel = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("侧栏工具  {count} / {SLOTS}")),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(p.muted))
                    .child("按顺序显示前 4 个工具。隐藏只影响侧栏，仍可在「全部工具」中打开。"),
            )
            .when(entries.is_empty(), |s| s.child("请先在插件市场启用工具"));
        for (i, entry) in entries.into_iter().enumerate() {
            let button = |label: &'static str, action: Move| {
                let id = entry.id.clone();
                div()
                    .id(SharedString::from(format!("sidebar-{id}-{label}")))
                    .aria_label(format!("{label} {}", entry.title))
                    .tab_index(3)
                    .button(if matches!(action, Move::First) {
                        p.selected
                    } else {
                        p.quiet
                    })
                    .rounded(px(7.))
                    .h(px(30.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                    .on_click(cx.listener(move |this, _, w, cx| this.arrange(&id, action, w, cx)))
                    .child(label)
            };
            let (color, _) = entry.colors(p);
            let position = if i < count {
                format!("{}", i + 1)
            } else if self.prefs.sidebar_hidden.contains(&entry.id) {
                "已隐藏".into()
            } else {
                "未固定".into()
            };
            panel = panel.child(
                div()
                    .flex()
                    .flex_none()
                    .h(px(56.))
                    .gap(px(6.))
                    .px(px(12.))
                    .items_center()
                    .text_size(px(13.))
                    .rounded(px(10.))
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(
                        div()
                            .w(px(50.))
                            .text_center()
                            .text_color(rgb(if i < count { p.accent } else { p.muted }))
                            .child(position),
                    )
                    .child(icon(entry.icon(), 18., color))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(14.))
                            .child(entry.title.clone())
                            .when(entry.native.is_none(), |s| {
                                s.child(
                                    div()
                                        .truncate()
                                        .text_size(px(11.))
                                        .text_color(rgb(p.muted))
                                        .child(entry.id.clone()),
                                )
                            }),
                    )
                    .when(i > 0 && i < count, |s| s.child(button("上移", Move::Up)))
                    .when(i + 1 < count, |s| s.child(button("下移", Move::Down)))
                    .child(if i < count {
                        button("隐藏", Move::Hide)
                    } else {
                        button("移到首位", Move::First)
                    }),
            );
        }
        panel
    }

    pub(super) fn tools_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let entries = self.filtered_tools();
        let search = self.field(true, cx);
        let mut list = div()
            .id("tools-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(8.));
        if entries.is_empty() {
            let label = if self.library.tool_query.buffer.value().trim().is_empty() {
                "暂无可用工具，请在插件市场安装或启用"
            } else {
                "未找到匹配的工具，按 Esc 清空搜索"
            };
            list = list.child(
                div()
                    .mt(px(48.))
                    .text_center()
                    .text_color(rgb(p.muted))
                    .child(label),
            );
        }
        let count = entries.len();
        for (position, entry) in entries {
            let pinned = position < SLOTS && !self.prefs.sidebar_hidden.contains(&entry.id);
            let (color, bg) = entry.colors(p);
            let glyph = entry.icon();
            let id = entry.id.clone();
            let open = div()
                .id(SharedString::from(format!("tool-{id}")))
                .aria_label(format!("打开 {}", entry.title))
                .tab_index(3)
                .button(p.quiet)
                .bg(rgb(p.panel))
                .flex_1()
                .min_w_0()
                .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                .on_click(
                    cx.listener(move |this, _, w, cx| this.open_entry(&id, Section::Tools, w, cx)),
                )
                .border_1()
                .border_color(rgb(p.line))
                .rounded(px(12.))
                .flex()
                .items_center()
                .h(px(72.))
                .px(px(16.))
                .gap(px(14.))
                .child(
                    div()
                        .size(px(38.))
                        .flex_none()
                        .rounded(px(11.))
                        .bg(rgb(bg))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(glyph, 21., color)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(entry.title.clone()),
                                )
                                .when(entry.native.is_none(), |s| {
                                    s.child(
                                        div()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(rgb(p.muted))
                                            .child(entry.id.clone()),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .text_color(rgb(p.muted))
                                .child(entry.description),
                        ),
                )
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(p.accent))
                        .child("打开"),
                );
            list = list.child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .child(open)
                    .when(!pinned, |row| {
                        let id = entry.id;
                        row.child(
                            div()
                                .id(SharedString::from(format!("pin-{id}")))
                                .tab_index(3)
                                .aria_label(format!("把 {} 移到侧栏首位", entry.title))
                                .button(p.secondary)
                                .rounded(px(8.))
                                .px(px(10.))
                                .h(px(34.))
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                                .child(icon(Icon::Pin, 15., p.text))
                                .text_size(px(12.))
                                .child("移到侧栏首位")
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.arrange(&id, Move::First, w, cx)
                                })),
                        )
                    }),
            );
        }
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .py(px(16.))
            .px(px(22.))
            .gap(px(14.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("全部工具"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_color(rgb(p.muted))
                            .text_size(px(13.))
                            .child(format!("{count} 项")),
                    )
                    .child(
                        div()
                            .id("tools-sidebar")
                            .aria_label("侧栏设置")
                            .tab_index(2)
                            .button(p.secondary)
                            .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                            .rounded(px(8.))
                            .h(px(32.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(13.))
                            .child(icon(Icon::Tune, 16., p.text))
                            .child("侧栏设置")
                            .on_click(
                                cx.listener(|this, _, w, cx| this.open_sidebar_settings(w, cx)),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(40.))
                    .px(px(12.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.panel))
                    .child(icon(Icon::Search, 17., p.muted))
                    .child(div().flex_1().min_w_0().h(px(22.)).child(search))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(p.muted))
                            .child("Enter 打开首项"),
                    ),
            )
            .when_some(self.library.notice, |s, (msg, _)| {
                s.child(div().text_size(px(13.)).text_color(rgb(p.error)).child(msg))
            })
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tools(prefs: &Options, total: usize) -> Vec<Entry> {
        ordered(
            prefs,
            (0..total)
                .map(|index| Entry {
                    id: format!("plugin-{index}"),
                    title: format!("测试工具 {index}"),
                    description: format!("Text conversion {index}"),
                    native: None,
                })
                .collect(),
        )
    }

    fn rail(prefs: &Options, total: usize) -> Vec<String> {
        tools(prefs, total)
            .into_iter()
            .filter(|e| !prefs.sidebar_hidden.contains(&e.id))
            .take(SLOTS)
            .map(|e| e.id)
            .collect()
    }

    #[test]
    fn crowded_sidebar_is_bounded_and_search_includes_hidden_and_overflow() {
        let mut prefs = Options::default();
        let all = tools(&prefs, 256);
        assert_eq!(
            rail(&prefs, 256),
            ["plugin-0", "plugin-1", "plugin-2", "plugin-3"]
        );
        customize(&mut prefs, &all, "plugin-255", Move::First);
        assert_eq!(
            rail(&prefs, 256),
            ["plugin-255", "plugin-0", "plugin-1", "plugin-2"]
        );
        let all = tools(&prefs, 256);
        customize(&mut prefs, &all, "plugin-0", Move::Hide);
        assert_eq!(
            rail(&prefs, 256),
            ["plugin-255", "plugin-1", "plugin-2", "plugin-3"]
        );
        let all = tools(&prefs, 256);
        assert_eq!(all.len(), 256);
        for query in ["plugin-0", "测试工具 255", "conversion 254"] {
            assert_eq!(all.iter().filter(|e| e.matches(query)).count(), 1);
        }
        customize(&mut prefs, &all, "plugin-0", Move::First);
        assert_eq!(
            rail(&prefs, 256),
            ["plugin-0", "plugin-255", "plugin-1", "plugin-2"]
        );
    }

    #[test]
    fn order_survives_restart_and_absent_plugins_do_not_take_up_space() -> anyhow::Result<()> {
        let temp = tempfile::tempdir()?;
        let db = crate::store::Store::open(temp.path())?;
        let mut prefs = Options {
            sidebar_order: ["plugin-3", "plugin-1", "plugin-1", "plugin-0"]
                .map(String::from)
                .to_vec(),
            ..Default::default()
        };
        let all = tools(&prefs, 3);
        assert_eq!(rail(&prefs, 3), ["plugin-1", "plugin-0", "plugin-2"]);
        customize(&mut prefs, &all, "plugin-0", Move::Up);
        let all = tools(&prefs, 3);
        customize(&mut prefs, &all, "plugin-2", Move::Hide);
        prefs.save(&db)?;
        let saved = Options::load(&db)?;
        assert_eq!(rail(&saved, 4), ["plugin-3", "plugin-0", "plugin-1"]);
        assert_eq!(tools(&saved, 4).len(), 4);
        assert!(saved.sidebar_hidden.contains("plugin-2"));
        Ok(())
    }
}
