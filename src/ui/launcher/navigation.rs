//! Launch from installed metadata. Refreshing the catalog never changes a shortcut.
use super::*;
use gpui::{CursorStyle, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, SharedString};
use std::{collections::HashMap, time::Instant};

pub(super) const SLOTS: usize = 4;

pub(super) struct Entry {
    pub id: String,
    pub title: String,
    pub number: Option<usize>,
    pub description: String,
    pub native: Option<&'static plugins::Plugin>,
}

impl Entry {
    pub fn icon(&self) -> Icon {
        self.native.map_or(Icon::Grid, |p| p.icon)
    }

    pub fn colors(&self, p: &Palette) -> (u32, u32) {
        self.native
            .map_or((p.muted, p.base), |plugin| plugin.colors(p))
    }

    pub fn selected(&self, library: &Library) -> bool {
        self.native.map_or_else(
            || library.tool.id() == Some(self.id.as_str()),
            |plugin| library.section == plugin.section,
        )
    }

    fn name(&self) -> String {
        display_name(&self.title, self.number)
    }
    fn home_name(&self) -> String {
        if self.id == plugins::NOTES.id {
            "新建便签".into()
        } else {
            self.name()
        }
    }
    fn home_action(&self) -> String {
        if self.id == plugins::NOTES.id {
            return self.home_name();
        }
        format!("打开 {}", self.name())
    }
    fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || [&self.home_name(), &self.title, &self.description, &self.id]
                .iter()
                .any(|value| value.to_lowercase().contains(query))
    }
}

pub(super) fn display_name(name: &str, number: Option<usize>) -> String {
    match number {
        Some(n) => format!("{name} #{n}"),
        None => name.to_owned(),
    }
}

#[derive(Clone, Copy)]
enum Move {
    Up,
    Down,
    Hide,
    Restore,
    Insert(usize),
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
        .count();
    let visible = &entries[..n];
    let mut order: Vec<_> = visible.iter().map(|e| e.id.clone()).collect();
    match action {
        Move::Up if index > 0 && index < n => order.swap(index, index - 1),
        Move::Down if index + 1 < n => order.swap(index, index + 1),
        Move::Insert(to) if index < n && to < n => {
            order.remove(index);
            order.insert(to, id.to_owned());
        }
        Move::Hide if index < n => {
            prefs.sidebar_hidden.insert(id.to_owned());
        }
        Move::Restore if index >= n => {
            prefs.sidebar_hidden.remove(id);
            return;
        }
        _ => return,
    }
    // Keep the saved positions of hidden and disabled tools across other edits.
    let mut active = order.into_iter();
    let mut seen = std::collections::BTreeSet::new();
    prefs.sidebar_order.retain(|key| seen.insert(key.clone()));
    for key in &mut prefs.sidebar_order {
        if visible.iter().any(|e| e.id == *key) {
            *key = active.next().unwrap();
        }
    }
    prefs.sidebar_order.extend(active);
}

const STRIDE: f32 = 64.;
const ROW: f32 = 56.;
const SLIDE: Duration = Duration::from_millis(260);

// Signed logical pixels per second. Start gently and reach 15 rows/s at the edge.
fn edge_speed(pointer: f32, height: f32) -> f32 {
    let band = STRIDE.min(height / 3.);
    if band <= 0. || pointer < 0. || pointer > height {
        return 0.;
    }
    let depth = ((pointer - (height - band)).max(0.) - (band - pointer).max(0.)) / band;
    depth * depth.abs() * 15. * STRIDE
}

struct Drag {
    id: String,
    from: usize,
    to: usize,
    max: usize,
    anchor: f32,
    y: f32,
    start_offset: f32,
    last_frame: Option<Instant>,
}

impl Drag {
    // Scroll offset is positive here. Stop at the last sortable row, even when
    // the list continues into hidden tools. Keep the whole moving row in view.
    fn advance(&mut self, pointer: f32, height: f32, offset: f32, elapsed: Duration) -> f32 {
        let end = self.max as f32 * STRIDE;
        let limit = (end + ROW - height).max(0.);
        let speed = edge_speed(pointer, height);
        let step = speed * elapsed.as_secs_f32().min(0.05);
        let next = (offset + step).clamp(0., limit.max(offset));
        let top = (pointer - self.anchor).clamp(0., (height - ROW).max(0.));
        self.y = (top + next).min(end);
        next
    }

    fn slot(&self, index: usize) -> usize {
        if index == self.from {
            self.to
        } else if self.from < index && index <= self.to {
            index - 1
        } else if self.to <= index && index < self.from {
            index + 1
        } else {
            index
        }
    }
}

struct Slide {
    started: Instant,
    positions: HashMap<String, f32>,
    moving: String,
}

#[derive(Default)]
pub(super) struct Sidebar {
    scroll: gpui::ScrollHandle,
    bar: super::super::text_field::Scrollbar,
    drag: Option<Drag>,
    slide: Option<Slide>,
}

impl Sidebar {
    pub(super) fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    fn slot(&self, i: usize) -> usize {
        self.drag.as_ref().map_or(i, |d| d.slot(i))
    }

    fn top(&self, i: usize, id: &str, now: Instant) -> f32 {
        if let Some(d) = &self.drag
            && d.id == id
        {
            return d.y;
        }
        let target = self.slot(i) as f32 * STRIDE;
        if let Some(slide) = &self.slide
            && let Some(old) = slide.positions.get(id)
        {
            let t = (now.duration_since(slide.started).as_secs_f32() / SLIDE.as_secs_f32()).min(1.);
            return old + (target - old) * t * t * (3. - 2. * t);
        }
        target
    }

    // Retarget from the current visual positions, even if another move is still settling.
    fn animate(&mut self, entries: &[Entry], id: &str) {
        let now = Instant::now();
        self.slide = Some(Slide {
            started: now,
            moving: id.to_owned(),
            positions: entries
                .iter()
                .enumerate()
                .map(|(i, e)| (e.id.clone(), self.top(i, &e.id, now)))
                .collect(),
        });
    }
}

impl Launcher {
    pub(super) fn entries(&self) -> Vec<Entry> {
        let numbers = self.market.duplicate_numbers();
        let native = plugins::active(&self.prefs).map(|p| Entry {
            id: p.id.into(),
            title: p.title.into(),
            number: None,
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
                number: numbers.get(m.id.as_str()).copied(),
                description: m.description.clone(),
                native: None,
            });
        ordered(&self.prefs, native.chain(installed).collect())
    }

    pub(super) fn filtered_tools(&self) -> Vec<Entry> {
        let query = self.library.tool_query.buffer.value().trim().to_lowercase();
        self.entries()
            .into_iter()
            .filter(|e| e.matches(&query))
            .collect()
    }

    fn arrange(&mut self, id: &str, action: Move, w: &mut Window, cx: &mut Context<Self>) {
        // A reorder can remove the focused button from this frame.
        w.focus(&self.focus, cx);
        let mut prefs = self.prefs.clone();
        let entries = self.entries();
        self.settings.sidebar.animate(&entries, id);
        self.settings.sidebar.drag = None;
        customize(&mut prefs, &entries, id, action);
        self.settings.notice = self
            .apply_options(prefs, cx)
            .err()
            .map(|_| "无法保存侧栏设置，请检查本地数据目录".into());
        cx.notify();
    }

    fn move_drag(&mut self, event: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        let sidebar = &mut self.settings.sidebar;
        let Some(drag) = &mut sidebar.drag else {
            return;
        };
        if !event.dragging() {
            self.finish_drag(false, w, cx);
            return;
        }
        let local = event.position.y - sidebar.scroll.bounds().top() - sidebar.scroll.offset().y;
        if drag.last_frame.is_none() && (f32::from(local) - drag.anchor - drag.y).abs() < 4. {
            return;
        }
        drag.last_frame.get_or_insert_with(Instant::now);
        cx.notify();
    }

    fn release_drag(&mut self, event: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        // Keyboard input suppresses GPUI hover, even on mouse-up inside the list.
        let inside = self
            .settings
            .sidebar
            .scroll
            .bounds()
            .contains(&event.position);
        self.finish_drag(inside && self.prompt.is_none(), w, cx);
    }

    pub(super) fn tick_sidebar(&mut self, w: &Window, cx: &Context<Self>) {
        let scrolling = self.update_drag(w, true);
        let sidebar = &mut self.settings.sidebar;
        if cx.reduce_motion()
            || sidebar
                .slide
                .as_ref()
                .is_some_and(|s| s.started.elapsed() >= SLIDE)
        {
            sidebar.slide = None;
        }
        if scrolling || sidebar.slide.is_some() {
            w.request_animation_frame();
        }
    }

    // Recompute the insertion slot even when the pointer stays still at an edge.
    fn update_drag(&mut self, w: &Window, scroll: bool) -> bool {
        let sidebar = &mut self.settings.sidebar;
        let Some(drag) = &mut sidebar.drag else {
            return false;
        };
        let Some(last) = &mut drag.last_frame else {
            return false;
        };
        let bounds = sidebar.scroll.bounds();
        let pointer = w.mouse_position();
        if !bounds.contains(&pointer) {
            return false;
        }
        let now = Instant::now();
        let elapsed = if scroll { now - *last } else { Duration::ZERO };
        *last = now;
        let offset = sidebar.scroll.offset();
        let next = drag.advance(
            f32::from(pointer.y - bounds.top()),
            f32::from(bounds.size.height),
            f32::from(-offset.y),
            elapsed,
        );
        let next = px(next).min(sidebar.scroll.max_offset().y);
        let changed = -next != offset.y;
        if changed {
            sidebar.scroll.set_offset(gpui::point(offset.x, -next));
        }
        let to = (drag.y / STRIDE).round() as usize;
        if drag.to != to {
            let id = drag.id.clone();
            let entries = self.entries();
            self.settings.sidebar.animate(&entries, &id);
            self.settings.sidebar.drag.as_mut().unwrap().to = to;
        }
        changed
    }

    pub(super) fn finish_drag(&mut self, commit: bool, w: &mut Window, cx: &mut Context<Self>) {
        if commit {
            self.update_drag(w, false);
        }
        let sidebar = &self.settings.sidebar;
        let Some(drag) = &sidebar.drag else {
            return;
        };
        let id = drag.id.clone();
        if commit && drag.to != drag.from {
            self.arrange(&id, Move::Insert(drag.to), w, cx);
        } else {
            let offset = sidebar.scroll.offset();
            if !commit && offset.y != px(drag.start_offset) {
                sidebar
                    .scroll
                    .set_offset(gpui::point(offset.x, px(drag.start_offset)));
                self.settings.sidebar.slide = None;
            } else {
                let entries = self.entries();
                self.settings.sidebar.animate(&entries, &id);
            }
            self.settings.sidebar.drag = None;
            cx.notify();
        }
    }

    pub(super) fn sidebar_settings(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let entries = self.entries();
        let total = entries
            .iter()
            .take_while(|e| !self.prefs.sidebar_hidden.contains(&e.id))
            .count();
        let count = total.min(SLOTS);
        let sidebar = &self.settings.sidebar;
        // On short work areas the outer workspace also scrolls. Keep the
        // sortable viewport's bottom edge reachable without scrolling both.
        let workspace = &self.library.workspace_scroll;
        let clipped = px(super::super::MAIN_HEIGHT as f32) + workspace.offset().y
            - workspace.bounds().size.height;
        let status = if let Some(drag) = &sidebar.drag {
            format!(
                "第 {} 项 → 第 {} 项，共 {total} 项可排序",
                drag.from + 1,
                drag.to + 1
            )
        } else {
            format!("已显示 {count} / {SLOTS}，共 {} 项", entries.len())
        };
        let panel =
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .mb(clipped.clamp(px(0.), px(3. * STRIDE)))
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child("侧栏工具"))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(p.muted))
                                .child(status),
                        ),
                )
                .child(div().text_size(px(13.)).text_color(rgb(p.muted)).child(
                    if sidebar.dragging() {
                        "靠近上下边缘自动滚动，越靠边越快。松开保存，按 Esc 取消。"
                    } else {
                        "拖动左侧手柄或点击箭头排序。侧栏显示前 4 项，隐藏后仍可从首页打开。"
                    },
                ))
                .when(entries.is_empty(), |s| {
                    s.child("请先在插件市场安装并启用工具")
                });
        let now = Instant::now();
        let mut list = div()
            .relative()
            .flex_none()
            .w_full()
            .h(px((entries.len() as f32 * STRIDE - (STRIDE - ROW)).max(0.)));
        let mut front = None;
        if let Some(d) = &sidebar.drag {
            list = list.cursor(CursorStyle::ClosedHand).child(
                div()
                    .absolute()
                    .top(px(d.to as f32 * STRIDE))
                    .w_full()
                    .h(px(ROW))
                    .rounded(px(10.))
                    .bg(rgb(p.stage)),
            );
        }
        for (i, entry) in entries.into_iter().enumerate() {
            let slot = sidebar.slot(i);
            let is_drag = sidebar.drag.as_ref().is_some_and(|d| d.id == entry.id);
            let moving = is_drag
                || (!sidebar.dragging()
                    && sidebar.slide.as_ref().is_some_and(|s| s.moving == entry.id));
            let button = |label: &'static str, action: Move, enabled: bool| {
                let id = entry.id.clone();
                let arrow = match action {
                    Move::Up => Some(Icon::Up),
                    Move::Down => Some(Icon::Down),
                    _ => None,
                };
                div()
                    .id(SharedString::from(format!("sidebar-{id}-{label}")))
                    .aria_label(format!("{label} {}", entry.name()))
                    .keyboard_button(
                        if !enabled {
                            p.disabled
                        } else if matches!(action, Move::Restore) {
                            p.selected
                        } else {
                            p.quiet
                        },
                        3,
                    )
                    .rounded(px(6.))
                    .h(px(COMPACT))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(enabled, |b| {
                        b.on_click(
                            cx.listener(move |this, _, w, cx| this.arrange(&id, action, w, cx)),
                        )
                    })
                    .when_some(arrow, |s, g| {
                        s.w(px(COMPACT))
                            .bg(rgb(p.panel))
                            .tooltip(move |_, cx| cx.new(|_| Tip(label)).into())
                            .child(icon(g, 17., if enabled { p.text } else { p.line }))
                    })
                    .when(arrow.is_none(), |s| s.w(px(78.)).child(label))
            };
            let position = if slot < total {
                (slot + 1).to_string()
            } else {
                "已隐藏".into()
            };
            let y = sidebar.top(i, &entry.id, now);
            let handle = div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(COMPACT))
                .when(i < total && total > 1, |s| {
                    let id = entry.id.clone();
                    s.child(
                        div()
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .id(SharedString::from(format!("drag-{id}")))
                            .aria_label(format!("拖动排序 {}", entry.name()))
                            .rounded(px(6.))
                            .hover(|s| s.bg(rgb(p.stage)))
                            .cursor(if is_drag {
                                CursorStyle::ClosedHand
                            } else {
                                CursorStyle::OpenHand
                            })
                            .child(icon(
                                Icon::Grip,
                                19.,
                                if moving { p.accent } else { p.muted },
                            ))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                                    let sidebar = &mut this.settings.sidebar;
                                    sidebar.drag = Some(Drag {
                                        id: id.clone(),
                                        from: i,
                                        to: i,
                                        max: total - 1,
                                        anchor: f32::from(
                                            e.position.y
                                                - sidebar.scroll.bounds().top()
                                                - sidebar.scroll.offset().y,
                                        ) - y,
                                        y,
                                        start_offset: f32::from(sidebar.scroll.offset().y),
                                        last_frame: None,
                                    });
                                    w.focus(&this.focus, cx);
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    )
                });
            let row = div()
                .absolute()
                .top(px(y))
                .w_full()
                .h(px(ROW))
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .text_size(px(13.))
                .rounded(px(10.))
                .bg(rgb(p.panel))
                .border_1()
                .border_color(rgb(if moving { p.accent } else { p.line }))
                .when(moving, |s| s.shadow_md())
                .child(handle)
                .child(
                    div()
                        .w(px(44.))
                        .text_center()
                        .text_color(rgb(if slot < count { p.accent } else { p.muted }))
                        .child(position),
                )
                .child(icon(entry.icon(), 18., p.muted))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(px(14.))
                        .child(entry.name()),
                )
                .when(i < total, |s| {
                    s.child(
                        div()
                            .flex()
                            .items_center()
                            .border_1()
                            .border_color(rgb(p.line))
                            .rounded(px(8.))
                            .child(button("上移", Move::Up, slot > 0))
                            .child(div().w(px(1.)).h(px(16.)).bg(rgb(p.line)))
                            .child(button("下移", Move::Down, slot + 1 < total)),
                    )
                })
                .child(if i < total {
                    button("隐藏", Move::Hide, true)
                } else {
                    button("取消隐藏", Move::Restore, true)
                });
            if moving {
                front = Some(row);
            } else {
                list = list.child(row);
            }
        }
        let viewport = div()
            .id("sidebar-list")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&sidebar.scroll)
            .on_mouse_move(cx.listener(Self::move_drag))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release_drag))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release_drag))
            .child(list.children(front));
        panel.child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .mr(px(-14.))
                .pr(px(14.))
                .child(viewport)
                .child(sidebar.bar.render(sidebar.scroll.clone(), p)),
        )
    }

    pub(super) fn open_home_entry(
        &mut self,
        entry: &Entry,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, command)) = entry.native.and_then(|p| p.shortcut) {
            self.library_command(command, w, cx);
        } else {
            self.open_entry(&entry.id, Section::Home, w, cx);
        }
    }

    fn home_card(&self, entry: Entry, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let (color, bg) = entry.colors(p);
        let capture = entry.id == plugins::CAPTURE.id;
        let scope = if capture { "全局" } else { "应用内" };
        let shortcut = if capture {
            self.key.label.as_deref()
        } else {
            entry
                .native
                .and_then(|plugin| plugin.shortcut)
                .map(|(slot, _)| self.prefs.keys[slot].as_str())
        };
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .size(px(34.))
                    .flex_none()
                    .rounded(px(CONTROL_RADIUS))
                    .bg(rgb(bg))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(entry.icon(), 20., color)),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(entry.home_name()),
            );
        header = header
            .child(div().flex_1())
            .when_some(shortcut, |s, key| {
                s.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(7.))
                        .text_size(px(12.))
                        .text_color(rgb(if capture { p.accent } else { p.muted }))
                        .child(scope)
                        .child(
                            compact_keycap(key, p)
                                .when(capture, |s| s.bg(rgb(p.stage)).text_color(rgb(p.accent))),
                        ),
                )
            })
            .when(capture && shortcut.is_none(), |s| {
                s.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(p.warning))
                        .child("全局快捷键不可用"),
                )
            });
        let open = div()
            .id(SharedString::from(format!("home-{}", entry.id)))
            .aria_label(format!("{}，{}", entry.home_action(), entry.description))
            .when_some(shortcut, |s, key| {
                s.aria_description(format!("{scope}快捷键 {key}"))
                    .aria_keyshortcuts(spoken_keys(key))
            })
            .tab_index(3)
            .button(p.quiet.with_fill(p.panel))
            .size_full()
            .border_1()
            .border_color(rgb(p.line))
            .rounded(px(12.))
            .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
            .flex()
            .flex_col()
            .px(px(16.))
            .justify_center()
            .gap(px(8.))
            .child(header)
            .child(
                div()
                    .text_size(px(13.))
                    .line_height(px(20.))
                    .text_color(rgb(p.muted))
                    .line_clamp(2)
                    .child(entry.description.clone()),
            )
            .on_click(cx.listener(move |this, _, w, cx| this.open_home_entry(&entry, w, cx)));
        div().flex_1().min_w_0().child(open)
    }

    pub(super) fn home_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let entries = self.filtered_tools();
        let count = entries.len();
        let first = entries
            .first()
            .filter(|_| self.library.searching)
            .map(Entry::home_action);
        let filtering = !self.library.tool_query.buffer.value().trim().is_empty();
        let search = self.field(true, cx);
        let mut list = div()
            .id("tools-list")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.library.home_scroll)
            .flex()
            .flex_col()
            .gap(px(12.));
        let mut entries = entries.into_iter();
        while let Some(entry) = entries.next() {
            let second = entries
                .next()
                .map_or_else(|| div().flex_1(), |entry| self.home_card(entry, cx));
            list = list.child(
                div()
                    .flex()
                    .flex_none()
                    .h(px(98.))
                    .gap(px(12.))
                    .child(self.home_card(entry, cx))
                    .child(second),
            );
        }
        let action = |id: &'static str, name: &'static str, glyph| {
            div()
                .id(id)
                .aria_label(name)
                .tab_index(2)
                .button(p.quiet)
                .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                .rounded(px(8.))
                .h(px(COMPACT))
                .px(px(9.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(13.))
                .text_color(rgb(p.muted))
                .child(icon(glyph, 16., p.muted))
                .child(name)
        };
        if count == 0 {
            list = list.child(
                div()
                    .mt(px(68.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(16.))
                    .text_color(rgb(p.muted))
                    .child(icon(
                        if filtering { Icon::Search } else { Icon::Grid },
                        32.,
                        p.muted,
                    ))
                    .when_else(
                        filtering,
                        |s| s.child("没有匹配的插件，按 Esc 清空搜索"),
                        |s| {
                            s.child("还没有启用的插件").child(
                                action("home-enable", "前往插件市场", Icon::Plus)
                                    .bg(rgb(p.stage))
                                    .text_color(rgb(p.accent))
                                    .on_click(cx.listener(|this, _, w, cx| {
                                        this.library_command(Command::Go(Section::Market), w, cx)
                                    })),
                            )
                        },
                    ),
            );
        }
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .pt(px(16.))
            .pb(px(16.))
            .px(px(PAGE_INSET))
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("我的插件"),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_color(rgb(p.muted))
                            .text_size(px(13.))
                            .child(if filtering {
                                format!("找到 {count} 项")
                            } else {
                                format!("共 {count} 项")
                            }),
                    )
                    .when_some(self.market.news(&self.prefs), |s, label| {
                        s.child(
                            div()
                                .id("home-plugin-news")
                                .aria_label(label.clone())
                                .tab_index(2)
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .rounded(px(CONTROL_RADIUS))
                                .px(px(10.))
                                .h(px(28.))
                                .button(p.selected)
                                .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                                .text_size(px(12.))
                                .on_click(
                                    cx.listener(|this, _, w, cx| this.show_plugin_changes(w, cx)),
                                )
                                .child(div().size(px(6.)).rounded_full().bg(rgb(p.accent)))
                                .child(label),
                        )
                    })
                    .child(
                        action("home-market", "插件市场", Icon::Grid).on_click(cx.listener(
                            |this, _, w, cx| {
                                this.library_command(Command::Go(Section::Market), w, cx)
                            },
                        )),
                    )
                    .child(
                        action("tools-sidebar", "侧栏设置", Icon::Tune).on_click(
                            cx.listener(|this, _, w, cx| this.open_sidebar_settings(w, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(10.))
                    .h(px(44.))
                    .cursor_text()
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, w, cx| {
                            if this.prompt.is_none() && !this.library.composing() {
                                this.library.searching = true;
                                w.focus(&this.focus, cx);
                                cx.notify();
                            }
                        }),
                    )
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        if this.library.searching && !this.library.composing() {
                            this.library.searching = false;
                            cx.notify();
                        }
                    }))
                    .px(px(13.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(if self.library.searching {
                        p.accent
                    } else {
                        p.line
                    }))
                    .bg(rgb(p.panel))
                    .child(icon(Icon::Search, 18., p.muted))
                    .child(div().flex_1().min_w_0().h(px(22.)).child(search))
                    .when(filtering, |s| {
                        s.child(
                            action("home-clear", "清空", Icon::Close).on_click(cx.listener(
                                |this, _, w, cx| {
                                    this.library_command(Command::Go(Section::Home), w, cx)
                                },
                            )),
                        )
                    })
                    .when(!self.library.searching, |s| {
                        s.child(compact_keycap("Ctrl+F", p))
                    })
                    .when_some(first, |s, first| {
                        s.child(compact_keycap("Enter", p)).child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(p.muted))
                                .id("enter-destination")
                                .max_w(px(224.))
                                .truncate()
                                .aria_label(first.clone())
                                .tooltip({
                                    let hint = first.clone();
                                    move |_, cx| cx.new(|_| Tip(hint.clone())).into()
                                })
                                .child(first),
                        )
                    }),
            )
            .when_some(self.library.notice, |s, (msg, _)| {
                s.child(div().text_size(px(13.)).text_color(rgb(p.error)).child(msg))
            })
            .when_some(self.message.as_ref(), |s, msg| {
                s.child(
                    div()
                        .text_size(px(13.))
                        .text_color(rgb(if self.failed { p.error } else { p.accent }))
                        .child(msg.clone()),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .mr(px(-14.))
                    .pr(px(14.))
                    .child(list)
                    .child(self.library.bar.render(self.library.home_scroll.clone(), p)),
            )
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
                    number: None,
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
    fn duplicate_names_use_numbers_without_exposing_ids() {
        let mut items = tools(&Options::default(), 1);
        items[0].title = "测试回显".into();
        assert_eq!(items[0].home_action(), "打开 测试回显");
        items[0].number = Some(2);
        assert_eq!(items[0].home_action(), "打开 测试回显 #2");
        items[0].id = plugins::NOTES.id.into();
        assert_eq!(items[0].home_action(), "新建便签");
        assert!(items[0].matches("新建"));
    }

    #[test]
    fn drag_previews_insertion_then_moves_once_preserving_relative_order() {
        let mut prefs = Options::default();
        let entries = tools(&prefs, 5);
        let mut bar = Sidebar::default();
        bar.animate(&entries, "plugin-3");
        let start = bar.slide.as_ref().unwrap().started;
        bar.drag = Some(Drag {
            id: "plugin-3".into(),
            from: 3,
            to: 0,
            max: 4,
            anchor: 0.,
            y: 8.,
            start_offset: 0.,
            last_frame: None,
        });
        assert_eq!([0, 1, 2, 3, 4].map(|i| bar.slot(i)), [1, 2, 3, 0, 4]);
        assert_eq!(bar.top(0, "plugin-0", start), 0.);
        assert_eq!(bar.top(0, "plugin-0", start + SLIDE / 2), STRIDE / 2.);
        assert_eq!(bar.top(0, "plugin-0", start + SLIDE), STRIDE);
        assert_eq!(bar.top(3, "plugin-3", start), 8.);
        assert!(prefs.sidebar_order.is_empty());
        customize(&mut prefs, &entries, "plugin-3", Move::Insert(0));
        assert_eq!(
            rail(&prefs, 5),
            ["plugin-3", "plugin-0", "plugin-1", "plugin-2"]
        );
        let mut prefs = Options::default();
        customize(&mut prefs, &entries, "plugin-0", Move::Insert(3));
        assert_eq!(
            rail(&prefs, 5),
            ["plugin-1", "plugin-2", "plugin-3", "plugin-0"]
        );
    }

    #[test]
    fn drag_scroll_is_bidirectional_and_accelerates_toward_each_edge() {
        let h = 366.;
        assert_eq!(edge_speed(-1., h), 0.);
        assert_eq!(edge_speed(h + 1., h), 0.);
        assert_eq!(edge_speed(h / 2., h), 0.);
        assert_eq!(edge_speed(STRIDE, h), 0.);
        for distance in [0., 16., 32., 48.] {
            let speed = edge_speed(h - distance, h);
            assert_eq!(speed, -edge_speed(distance, h));
            assert!(speed > edge_speed(h - distance - 16., h));
        }
        assert_eq!(edge_speed(h - 48., h), 60.);
        assert_eq!(edge_speed(h, h), 960.);
    }

    #[test]
    fn holding_an_edge_crosses_twenty_rows_and_stops_at_the_sortable_bounds() {
        let h = 366.;
        let mut drag = Drag {
            id: "plugin-0".into(),
            from: 0,
            to: 0,
            max: 19,
            anchor: ROW / 2.,
            y: 0.,
            start_offset: 0.,
            last_frame: None,
        };
        let frame = Duration::from_millis(16);
        let mut offset = 0.;
        for _ in 0..100 {
            offset = drag.advance(h - 4., h, offset, frame);
            assert_eq!(drag.y, offset + (h - ROW));
        }
        assert_eq!(drag.y, 19. * STRIDE);
        assert_eq!(offset, 19. * STRIDE + ROW - h);
        assert_eq!(drag.advance(h / 2., h, offset, frame), offset);
        assert_eq!(drag.y, offset + (h - ROW) / 2.);
        for _ in 0..100 {
            offset = drag.advance(4., h, offset, frame);
        }
        assert_eq!((offset, drag.y), (0., 0.));
        // A stalled frame must not skip a whole row. A short list never scrolls.
        assert!(drag.advance(h, h, 0., Duration::from_secs(1)) < STRIDE);
        drag.max = 3;
        assert_eq!(drag.advance(h, h, 0., frame), 0.);
        assert_eq!(drag.y, 3. * STRIDE);
    }

    #[test]
    fn crowded_sidebar_is_bounded_and_search_includes_hidden_and_overflow() {
        let mut prefs = Options::default();
        let all = tools(&prefs, 256);
        assert_eq!(
            rail(&prefs, 256),
            ["plugin-0", "plugin-1", "plugin-2", "plugin-3"]
        );
        customize(&mut prefs, &all, "plugin-255", Move::Insert(0));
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
        customize(&mut prefs, &all, "plugin-2", Move::Up);
        let all = tools(&prefs, 256);
        let previous = prefs.sidebar_order.clone();
        customize(&mut prefs, &all, "plugin-0", Move::Restore);
        assert_eq!(prefs.sidebar_order, previous);
        assert_eq!(
            rail(&prefs, 256),
            ["plugin-255", "plugin-0", "plugin-2", "plugin-1"]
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
