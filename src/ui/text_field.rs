//! The same GPUI text layout drives painting, mouse hit tests, IME and caret movement.
mod layout;

use super::{
    caret::{self, Caret},
    theme::{Palette, palette},
};
use crate::{annotation::text::Buffer, clipboard, native, store::Clip};
use gpui::{
    Along, Axis, Bounds, Context, Div, ElementInputHandler, EntityInputHandler, FocusHandle,
    HighlightStyle, HitboxBehavior, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, ScrollHandle, Window, canvas, div, fill, point, prelude::*, px,
    rgb,
};
pub(super) use layout::FieldLayout;
use std::{cell::Cell, rc::Rc};

const LINE: f32 = 24.;

#[derive(Default, Clone)]
pub(super) struct Scrollbar {
    grab: Rc<Cell<Option<Pixels>>>,
}

#[derive(Clone, Copy)]
struct Thumb {
    top: Pixels,
    height: Pixels,
    travel: Pixels,
    limit: Pixels,
}

impl Thumb {
    fn new(view: Pixels, track: Pixels, limit: Pixels, offset: Pixels) -> Option<Self> {
        if limit <= px(0.) || track <= px(0.) || view <= px(0.) {
            return None;
        }
        let height = (track * (view / (view + limit)))
            .max(px(28.))
            .min((track - px(1.)).max(track / 2.));
        let travel = track - height;
        let top = travel * (-offset / limit).clamp(0., 1.);
        Some(Self {
            top,
            height,
            travel,
            limit,
        })
    }

    fn offset(self, top: Pixels) -> Pixels {
        -self.limit * (top / self.travel).clamp(0., 1.)
    }
}

impl Scrollbar {
    // A sibling of the viewport so neither the thumb nor its hitbox moves with the text.
    pub fn render(&self, scroll: ScrollHandle, p: &'static Palette) -> impl IntoElement {
        self.render_axis(scroll, p, Axis::Vertical)
    }

    pub fn render_axis(
        &self,
        scroll: ScrollHandle,
        p: &'static Palette,
        axis: Axis,
    ) -> impl IntoElement {
        let grab = self.grab.clone();
        canvas(
            move |bounds, w, _| w.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hit, w, _| {
                let Some(thumb) = Thumb::new(
                    scroll.bounds().size.along(axis),
                    bounds.size.along(axis),
                    scroll.max_offset().along(axis),
                    scroll.offset().along(axis),
                ) else {
                    grab.set(None);
                    return;
                };
                let origin = bounds.origin.along(axis);
                let track = Bounds::new(
                    bounds.origin.apply_along(axis.invert(), |v| v + px(3.)),
                    bounds.size.apply_along(axis.invert(), |_| px(6.)),
                );
                w.paint_quad(fill(track, rgb(p.stage)).corner_radii(px(3.)));
                w.paint_quad(
                    fill(
                        Bounds::new(
                            track.origin.apply_along(axis, |v| v + thumb.top),
                            track.size.apply_along(axis, |_| thumb.height),
                        ),
                        rgb(if grab.get().is_some() {
                            p.accent
                        } else {
                            p.muted
                        }),
                    )
                    .corner_radii(px(3.)),
                );
                w.set_cursor_style(gpui::CursorStyle::PointingHand, &hit);
                let set = move |top| {
                    scroll.set_offset(scroll.offset().apply_along(axis, |_| thumb.offset(top)))
                };
                let start = grab.clone();
                let jump = set.clone();
                w.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
                    if phase.bubble() && e.button == MouseButton::Left && hit.is_hovered(w) {
                        let pos = e.position.along(axis) - origin;
                        let anchor = if (thumb.top..=thumb.top + thumb.height).contains(&pos) {
                            pos - thumb.top
                        } else {
                            jump(pos - thumb.height / 2.);
                            thumb.height / 2.
                        };
                        start.set(Some(anchor));
                        cx.stop_propagation();
                        w.refresh();
                    }
                });
                let drag = grab.clone();
                w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase.capture()
                        && let Some(anchor) = drag.get()
                    {
                        if e.dragging() {
                            set(e.position.along(axis) - origin - anchor);
                            cx.stop_propagation();
                        } else {
                            drag.set(None);
                        }
                        w.refresh();
                    }
                });
                w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase.capture() && e.button == MouseButton::Left && grab.take().is_some() {
                        cx.stop_propagation();
                        w.refresh();
                    }
                });
            },
        )
        .absolute()
        .when_else(
            axis == Axis::Vertical,
            |s| s.right_0().top_0().w(px(12.)).h_full(),
            |s| s.left_0().bottom_0().h(px(12.)).w_full(),
        )
    }
}

#[derive(Default)]
pub(super) struct Field {
    pub buffer: Buffer,
    layout: FieldLayout,
    scroll: ScrollHandle,
    bar: Scrollbar,
    pub reveal: bool,
    selecting: bool,
    awaiting_position: bool,
    caret_revision: u64,
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Account,
    Proxy,
    Prefix,
    TextCount,
    ImageCount,
    Search,
    ToolSearch,
    Note,
    Ocr,
    Preview,
}

pub(super) trait FieldHost: EntityInputHandler + Sized + 'static {
    fn focus_field(&mut self, kind: Kind, cx: &mut Context<Self>) -> bool;
    fn active_field(&mut self) -> Option<&mut Field>;
}

impl Field {
    pub fn new(text: &str) -> Self {
        let mut field = Self::default();
        field.buffer.replace(None, text, false, None);
        field.buffer.finish();
        // Existing content opens for reading. Don't install an IME handler
        // until the user chooses an insertion point or selects the text.
        field.awaiting_position = !field.buffer.value().is_empty();
        field.buffer.move_to(0, false);
        field
    }

    pub fn preview(text: String) -> Self {
        Self {
            buffer: Buffer::for_preview(text),
            ..Default::default()
        }
    }

    pub fn editing(&self) -> bool {
        !self.awaiting_position
    }

    pub fn selected(&self) -> Option<&str> {
        let range = self.buffer.selection();
        (!range.is_empty()).then(|| &self.buffer.value()[range])
    }

    pub fn clear_selection(&mut self) {
        self.buffer.move_to(self.buffer.cursor(), false);
        self.selecting = false;
    }

    pub fn select_all(&mut self) {
        self.buffer.select(0..self.buffer.value().len());
    }

    pub fn index(&self, p: Point<Pixels>) -> usize {
        let text = self.buffer.value();
        text.floor_char_boundary(self.layout.index_for_position(p).min(text.len()))
    }

    pub fn caret(&self, i: usize, w: &Window) -> Option<Bounds<Pixels>> {
        let origin = self.layout.position_for_index(i)?;
        Some(caret::anchor(w, origin, self.scroll.bounds(), px(LINE)))
    }

    pub fn edit_key(
        &mut self,
        event: &KeyDownEvent,
        _search: bool,
        w: &Window,
        _cx: &mut gpui::App,
    ) -> Result<bool, &'static str> {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let ctrl = mods.control;
        if self.awaiting_position {
            if !(matches!(key, "left" | "right" | "up" | "down" | "home" | "end")
                || (ctrl && key == "a"))
            {
                return Ok(false);
            }
            self.awaiting_position = false;
        }
        match key {
            "enter" => self.buffer.try_edit(None, "\n", false, None)?,
            "backspace" => self.buffer.delete(true),
            "delete" => self.buffer.delete(false),
            "home" if ctrl => self.buffer.move_to(0, mods.shift),
            "end" if ctrl => self.buffer.move_to(self.buffer.value().len(), mods.shift),
            "left" | "right" | "home" | "end" => self.buffer.navigate(key, mods.shift),
            "up" | "down" => {
                if let Some(pos) = self.layout.position_for_index(self.buffer.cursor()) {
                    let y = pos.y + px(if key == "up" { -LINE / 2. } else { LINE * 1.5 });
                    self.buffer.move_to(self.index(point(pos.x, y)), mods.shift);
                }
            }
            "a" if ctrl => self.select_all(),
            "z" | "y" if ctrl => self.buffer.history(key == "y" || mods.shift),
            "x" | "c" if ctrl => {
                let selection = self.buffer.selection();
                if selection.is_empty() {
                    return Ok(false);
                }
                clipboard::copy(
                    native::hwnd(w),
                    Clip::Text(self.buffer.value()[selection].to_owned()),
                )
                .map_err(|_| "复制失败，请重试")?;
                if key == "x" {
                    self.buffer.delete(false);
                }
            }
            "v" if ctrl => {
                #[cfg(not(test))]
                if let Some(value) = _cx.read_from_clipboard().and_then(|item| item.text()) {
                    let text = value.replace("\r\n", "\n");
                    let text = if _search {
                        text.replace(['\n', '\r'], " ")
                    } else {
                        text
                    };
                    self.buffer.try_edit(None, &text, false, None)?;
                }
            }
            _ => return Ok(false),
        }
        self.reveal = true;
        Ok(true)
    }

    pub fn render<T: FieldHost>(
        &mut self,
        kind: Kind,
        active: bool,
        focus: &FocusHandle,
        cx: &mut Context<T>,
    ) -> Div {
        let search = matches!(kind, Kind::Search | Kind::ToolSearch);
        let preview = matches!(kind, Kind::Preview);
        let active = active && !preview && self.editing();
        let (id, label, hint) = match kind {
            Kind::Account => ("account-label", "账号备注", "例如 工作邮箱 · 主账号"),
            Kind::TextCount => ("history-count", "自定义文字条数", "自定义"),
            Kind::ImageCount => ("history-image-count", "自定义图片条数", "自定义"),
            Kind::Prefix => (
                "accelerator-prefix",
                "自定义加速地址",
                "https://example.com/",
            ),
            Kind::Proxy => ("proxy-address", "代理地址", "例如 127.0.0.1:7890"),
            Kind::ToolSearch => ("tool-search", "搜索插件", "搜索插件名称或功能"),
            Kind::Search => ("search", "搜索", "搜索内容"),
            Kind::Preview => ("clip-text", "剪贴板文字预览", ""),
            Kind::Note => ("note-body", "便签正文", "写点什么…"),
            Kind::Ocr => ("ocr-body", "识别结果", "输入或粘贴文字…"),
        };
        let p = palette(cx);
        let text = self.buffer.value();
        let caret = self.buffer.cursor();
        let reveal = std::mem::take(&mut self.reveal);
        if reveal {
            self.caret_revision = self.caret_revision.wrapping_add(1);
        }
        let indicator = Caret::for_buffer(&self.buffer, self.caret_revision);
        let font_size = px(if search { 13. } else { 15. });
        let scroll = self.scroll.clone();
        let range = self
            .buffer
            .marked
            .clone()
            .unwrap_or_else(|| self.buffer.selection());
        let highlight = (!range.is_empty()).then_some((
            range,
            HighlightStyle {
                background_color: Some(rgb(if preview { p.accent } else { p.stage }).into()),
                color: Some(rgb(if preview { p.panel } else { p.accent }).into()),
                ..Default::default()
            },
        ));
        let layout = self.layout.clone();
        let element = layout.element(text, highlight);
        let view = cx.entity();
        let target = focus.clone();
        let paint = canvas(
            |_, _, _| (),
            move |_, _, w, cx| {
                if !active || !target.is_focused(w) {
                    return;
                }
                let viewport = scroll.bounds();
                w.handle_input(&target, ElementInputHandler::new(viewport, view), cx);
                if let Some(origin) = layout.position_for_index(caret) {
                    let bottom = origin.y + px(LINE);
                    if reveal && (origin.y < viewport.top() || bottom > viewport.bottom()) {
                        let dy = if origin.y < viewport.top() {
                            viewport.top() - origin.y
                        } else {
                            viewport.bottom() - bottom
                        };
                        scroll.set_offset(scroll.offset() + point(px(0.), dy));
                        w.refresh();
                    }
                    if bottom > viewport.top()
                        && origin.y < viewport.bottom()
                        && indicator.visible(w, cx)
                    {
                        let line = caret::anchor(w, origin, viewport, px(LINE));
                        let stem = caret::stem(w, line, font_size);
                        caret::paint(w, stem, p.caret);
                    }
                }
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        let target = focus.clone();
        let drag_target = focus.clone();
        let input = div()
            .id(id)
            .when(search, |s| {
                s.role(gpui::Role::SearchInput)
                    .aria_keyshortcuts("Control+F")
            })
            .aria_label(label)
            .relative()
            .size_full()
            .cursor_text()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .text_color(rgb(p.text))
            .text_size(font_size)
            .line_height(px(LINE))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    if !this.focus_field(kind, cx) {
                        return;
                    }
                    w.focus(&target, cx);
                    if let Some(d) = this.active_field()
                        && d.buffer.marked.is_none()
                    {
                        let extend = e.modifiers.shift && !d.awaiting_position;
                        d.awaiting_position = false;
                        d.selecting = true;
                        d.reveal = true;
                        d.buffer.move_to(d.index(e.position), extend);
                        w.notify_text_selection_changed(&target);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, w, cx| {
                if let Some(d) = this.active_field()
                    && d.selecting
                    && e.dragging()
                {
                    d.buffer.move_to(d.index(e.position), true);
                    d.reveal = true;
                    w.notify_text_selection_changed(&drag_target);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if let Some(d) = this.active_field() {
                        d.selecting = false;
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if let Some(d) = this.active_field() {
                        d.selecting = false;
                    }
                }),
            )
            .child(element)
            .when(text.is_empty(), |s| {
                s.child(
                    div()
                        .absolute()
                        .left(px(4.))
                        .top_0()
                        .text_color(rgb(p.muted))
                        .child(hint),
                )
            })
            .child(paint);
        if search {
            return div().size_full().child(input);
        }
        div()
            .size_full()
            .rounded(px(12.))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .py(px(if matches!(kind, Kind::TextCount | Kind::ImageCount) {
                6.
            } else if matches!(kind, Kind::Prefix | Kind::Proxy | Kind::Account) {
                7.
            } else {
                12.
            }))
            .pl(px(15.))
            .pr(px(4.))
            .child(
                div()
                    .relative()
                    .size_full()
                    .pr(px(14.))
                    .child(input)
                    .child(self.bar.render(self.scroll.clone(), p)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefilled_text_waits_for_a_position_and_empty_text_is_ready() {
        assert!(!Field::new("已保存的内容").editing());
        assert!(Field::new("").editing());
        assert!(Field::default().editing());
    }

    #[test]
    fn preview_selection_preserves_long_text_tabs_and_reversed_ranges() {
        let prefix = "长".repeat(6000);
        let text = format!("{prefix}选中\t🙂\n两行");
        let mut field = Field::preview(text.clone());
        field.buffer.move_to(text.len(), false);
        field.buffer.move_to(prefix.len(), true);
        assert_eq!(field.selected(), Some("选中\t🙂\n两行"));
        field.select_all();
        assert_eq!(field.selected(), Some(text.as_str()));
        field.clear_selection();
        assert_eq!(field.selected(), None);
        assert_eq!(field.buffer.value(), text);
    }

    #[test]
    fn scrollbar_tracks_the_whole_document_and_clamps_dragging() {
        assert!(Thumb::new(px(200.), px(200.), px(0.), px(0.)).is_none());
        let thumb = Thumb::new(px(200.), px(200.), px(600.), px(-300.)).unwrap();
        assert_eq!(thumb.height, px(50.));
        assert_eq!(thumb.offset(thumb.top), px(-300.));
        assert_eq!(thumb.offset(px(-10.)), px(0.));
        assert_eq!(thumb.offset(px(201.)), px(-600.));
    }
}
