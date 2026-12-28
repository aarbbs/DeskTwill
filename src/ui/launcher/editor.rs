use super::*;
use crate::{
    annotation::text::{Buffer, MAX_BYTES},
    clipboard,
    store::Clip,
};
use gpui::{
    Bounds, ElementInputHandler, EntityInputHandler, HighlightStyle, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Point, ScrollHandle, StyledText, TextLayout, UTF16Selection, canvas,
    fill, point, size,
};
use std::ops::Range;

const LINE: f32 = 24.;

#[derive(Default)]
pub(super) struct Draft {
    pub(super) id: Option<i64>,
    pub(super) buffer: Buffer,
    pub(super) saved: String,
    layout: Option<TextLayout>,
    scroll: ScrollHandle,
    pub(super) reveal: bool,
    selecting: bool,
    autosave: Option<Task<()>>,
}

impl Draft {
    pub(super) fn new(id: Option<i64>, text: &str) -> Self {
        let mut draft = Self {
            id,
            ..Default::default()
        };
        draft.buffer.replace(None, text, false, None);
        draft.buffer.finish();
        draft.buffer.move_to(0, false);
        if id.is_some() {
            draft.saved = draft.buffer.value().into();
        }
        draft
    }

    fn index(&self, p: Point<Pixels>) -> usize {
        let Some(layout) = &self.layout else { return 0 };
        let i = layout.index_for_position(p).unwrap_or_else(|i| i);
        self.buffer
            .value()
            .floor_char_boundary(i.min(self.buffer.value().len()))
    }

    fn caret(&self, i: usize) -> Option<Bounds<Pixels>> {
        let origin = self.layout.as_ref()?.position_for_index(i)?;
        Some(Bounds::new(origin, size(px(1.5), px(LINE))))
    }
}

impl Launcher {
    fn editor_changed(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.library.searching {
            self.library.query_changed(cx);
            w.notify_text_input_changed(&self.focus);
            cx.notify();
            return;
        }
        let Some(draft) = self.library.draft.as_mut() else {
            return;
        };
        draft.reveal = true;
        self.library.notice = None;
        self.library.discard = false;
        draft.autosave = None;
        if draft.buffer.marked.is_none() && draft.buffer.value() != draft.saved {
            draft.autosave = Some(cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(650))
                    .await;
                let _ = view.update(cx, |this, cx| {
                    if this.library.flush().is_err() {
                        this.library.notice = Some(("保存失败，请复制备份后重试", true));
                    } else {
                        this.library.refresh(cx);
                    }
                    cx.notify();
                });
            }));
        }
        w.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    pub(super) fn editor_key(
        &mut self,
        event: &KeyDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let searching = self.library.searching;
        let Some(draft) = self.library.input_mut() else {
            return;
        };
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;
        let ctrl = mods.control;
        if draft.buffer.marked.is_some() {
            if key == "escape" {
                draft.buffer.clear_mark(true);
                self.editor_changed(w, cx);
            }
            return;
        }
        if searching && matches!(key, "enter" | "escape") {
            self.library_command(
                if key == "escape" {
                    Command::ClearQuery
                } else {
                    Command::FinishSearch
                },
                w,
                cx,
            );
            return;
        }
        match key {
            "escape" | "enter" if key == "escape" || ctrl => {
                if !event.is_held {
                    self.library_command(Command::Back, w, cx)
                }
                return;
            }
            "s" if ctrl && !searching => {
                self.library.notice = Some(if draft.buffer.value().trim().is_empty() {
                    ("请输入便签内容", true)
                } else if self.library.flush().is_ok() {
                    ("已保存到本机", false)
                } else {
                    ("保存失败，请复制备份", true)
                });
                cx.notify();
                return;
            }
            "enter" => draft.buffer.replace(None, "\n", false, None),
            "backspace" => draft.buffer.delete(true),
            "delete" => draft.buffer.delete(false),
            "left" | "right" | "home" | "end" => draft.buffer.navigate(key, mods.shift),
            "up" | "down" => {
                if let Some(caret) = draft.caret(draft.buffer.cursor()) {
                    let y = caret.top() + px(if key == "up" { -LINE / 2. } else { LINE * 1.5 });
                    draft
                        .buffer
                        .move_to(draft.index(point(caret.left(), y)), mods.shift);
                }
            }
            "a" if ctrl => draft.buffer.select(0..draft.buffer.value().len()),
            "z" | "y" if ctrl => draft.buffer.history(key == "y" || mods.shift),
            "x" | "c" if ctrl => {
                let selection = draft.buffer.selection();
                if selection.is_empty() {
                    return;
                }
                if clipboard::copy(
                    native::hwnd(w),
                    Clip::Text(draft.buffer.value()[selection].to_owned()),
                )
                .is_err()
                {
                    self.library.notice = Some(("复制失败，请重试", true));
                    cx.notify();
                    return;
                }
                if key == "x" {
                    draft.buffer.delete(false)
                }
            }
            "v" if ctrl => {
                #[cfg(not(test))]
                if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let value = if searching {
                        value.replace(['\n', '\r'], " ")
                    } else {
                        value
                    };
                    let text = value.replace("\r\n", "\n").replace('\t', "    ");
                    if draft.buffer.value().len() - draft.buffer.selection().len() + text.len()
                        > MAX_BYTES
                    {
                        self.library.notice = Some(("粘贴超出 16 KiB，请分段粘贴", true));
                        cx.notify();
                        return;
                    }
                    draft.buffer.replace(None, &text, false, None);
                }
            }
            _ => return,
        }
        self.editor_changed(w, cx);
    }

    pub(super) fn field(&mut self, search: bool, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let active = self.prompt.is_none() && search == self.library.searching;
        let draft = if search {
            self.library.query_mut()
        } else {
            self.library.draft.as_mut().unwrap()
        };
        let p = palette(cx);
        let buffer = &draft.buffer;
        let text = buffer.value();
        let caret = buffer.cursor();
        let reveal = std::mem::take(&mut draft.reveal);
        let scroll = draft.scroll.clone();
        let range = buffer.marked.clone().unwrap_or_else(|| buffer.selection());
        let highlights = (!range.is_empty()).then_some((
            range,
            HighlightStyle {
                background_color: Some(rgb(p.stage).into()),
                color: Some(rgb(p.accent).into()),
                ..Default::default()
            },
        ));
        // Keep the final empty line addressable for mouse hit-testing and the IME.
        let element = StyledText::new(format!("{text}\u{200b}")).with_highlights(highlights);
        let layout = element.layout().clone();
        draft.layout = Some(layout.clone());
        let focus = self.focus.clone();
        let view = cx.entity();
        let canvas = canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                if !active || !focus.is_focused(w) {
                    return;
                }
                w.handle_input(&focus, ElementInputHandler::new(bounds, view), cx);
                if let Some(origin) = layout.position_for_index(caret) {
                    let caret = Bounds::new(origin, size(px(1.5), px(LINE)));
                    let viewport = scroll.bounds();
                    if reveal
                        && (caret.top() < viewport.top() || caret.bottom() > viewport.bottom())
                    {
                        let dy = if caret.top() < viewport.top() {
                            viewport.top() - caret.top()
                        } else {
                            viewport.bottom() - caret.bottom()
                        };
                        scroll.set_offset(scroll.offset() + point(px(0.), dy));
                        w.refresh();
                    }
                    w.paint_quad(fill(caret, rgb(p.accent)));
                }
            },
        )
        .absolute()
        .size_full();
        div()
            .id(if search { "search" } else { "note-body" })
            .aria_label(if search { "搜索" } else { "便签正文" })
            .relative()
            .size_full()
            .cursor_text()
            .overflow_y_scroll()
            .track_scroll(&draft.scroll)
            .text_size(px(if search { 13. } else { 15. }))
            .line_height(px(LINE))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    if this.library.composing() {
                        return;
                    }
                    if search && !this.save_before_close(cx) {
                        return;
                    }
                    this.library.searching = search;
                    w.focus(&this.focus, cx);
                    if let Some(d) = this.library.input_mut()
                        && d.buffer.marked.is_none()
                    {
                        d.selecting = true;
                        d.buffer.move_to(d.index(e.position), e.modifiers.shift);
                        w.notify_text_selection_changed(&this.focus);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                if let Some(d) = this.library.input_mut()
                    && d.selecting
                    && e.dragging()
                {
                    d.buffer.move_to(d.index(e.position), true);
                    d.reveal = true;
                    w.notify_text_selection_changed(&this.focus);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| {
                    if let Some(d) = this.library.input_mut() {
                        d.selecting = false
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
                        .child(if search {
                            "搜索内容"
                        } else {
                            "写点什么…"
                        }),
                )
            })
            .child(canvas)
    }
    pub(super) fn editor_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let body = self.field(false, cx);
        let draft = self.library.draft.as_ref().unwrap();
        let text = draft.buffer.value();
        let p = palette(cx);
        let (status, error) = self.library.notice.unwrap_or_else(|| {
            if text.trim().is_empty() && draft.id.is_some() {
                ("内容为空，返回时保留原文", true)
            } else if text.len() >= MAX_BYTES - 4 {
                ("已接近 16 KiB 上限", true)
            } else if text.is_empty() {
                ("输入后自动保存到本机", false)
            } else if draft.saved == text {
                ("已保存到本机", false)
            } else {
                ("等待保存…", false)
            }
        });
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .px(px(12.))
            .child(
                div()
                    .mt(px(4.))
                    .flex_1()
                    .min_h_0()
                    .p(px(15.))
                    .rounded(px(14.))
                    .bg(rgb(p.panel))
                    .child(body),
            )
            .child(
                div()
                    .h(px(44.))
                    .flex_none()
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_color(rgb(p.muted))
                    .text_size(px(12.))
                    .child(icon(
                        if error { Icon::Shield } else { Icon::Note },
                        16.,
                        if error { p.error } else { p.warning },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .when(error, |s| s.text_color(rgb(p.error)))
                            .child(status),
                    )
                    .child(format!(
                        "{} 字符   ·   Ctrl + Enter 完成",
                        text.chars().count()
                    )),
            )
    }
}

impl EntityInputHandler for Launcher {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let b = &self.library.input()?.buffer;
        let bytes = b.bytes(range);
        *actual = Some(b.utf16(bytes.clone()));
        Some(b.value()[bytes].into())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let b = &self.library.input()?.buffer;
        Some(UTF16Selection {
            range: b.utf16(b.selection()),
            reversed: b.reversed(),
        })
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.library.input_mut() {
            d.buffer.select(d.buffer.bytes(r));
            w.notify_text_selection_changed(&self.focus);
            cx.notify();
        }
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.library.input()?.buffer.value().encode_utf16().count())
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let b = &self.library.input()?.buffer;
        Some(b.utf16(b.marked.clone()?))
    }
    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.library.input_mut() {
            d.buffer.clear_mark(false);
            self.editor_changed(w, cx);
        }
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(d) = self.library.input_mut() {
            d.buffer.replace(r, s, false, None);
            self.editor_changed(w, cx);
        }
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        sel: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(d) = self.library.input_mut() {
            d.buffer.replace(r, s, true, sel);
            self.editor_changed(w, cx);
        }
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let d = self.library.input()?;
        d.caret(d.buffer.bytes(r).start)
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let d = self.library.input()?;
        let i = d.index(p);
        Some(d.buffer.utf16(i..i).start)
    }
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.library.input().is_some()
    }
}
