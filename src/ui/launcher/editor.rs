use super::super::text_field::{Field, FieldHost, Kind};
use super::*;
use crate::annotation::text::MAX_BYTES;
use gpui::{Bounds, EntityInputHandler, Pixels, Point, UTF16Selection};
use std::ops::Range;

pub(super) struct Draft {
    pub(super) id: Option<i64>,
    pub(super) field: Field,
    pub(super) saved: String,
    autosave: Option<Task<()>>,
}

impl Draft {
    pub(super) fn new(id: Option<i64>, text: &str) -> Self {
        let field = Field::new(text);
        let saved = if id.is_some() {
            field.buffer.value().into()
        } else {
            String::new()
        };
        Self {
            id,
            field,
            saved,
            autosave: None,
        }
    }
}

impl FieldHost for Launcher {
    fn focus_field(&mut self, search: bool, cx: &mut Context<Self>) -> bool {
        if self.library.composing() || (search && !self.save_before_close(cx)) {
            return false;
        }
        if search {
            self.library.clear_clip_selection();
        } else if self.library.section == Section::History {
            self.library.notice = None;
        }
        self.library.searching = search;
        true
    }

    fn active_field(&mut self) -> Option<&mut Field> {
        self.library.pointer_field_mut()
    }
}

impl Launcher {
    fn editor_changed(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.library.section == Section::Tool {
            self.library.tool.edited();
            self.library.notice = None;
            w.notify_text_input_changed(&self.focus);
            cx.notify();
            return;
        }
        if self.library.section == Section::Counter {
            self.library.counter.reveal = true;
            self.library.notice = None;
            w.notify_text_input_changed(&self.focus);
            cx.notify();
            return;
        }
        if self.library.searching {
            self.library.query_changed(cx);
            w.notify_text_input_changed(&self.focus);
            cx.notify();
            return;
        }
        let Some(draft) = self.library.draft.as_mut() else {
            return;
        };
        draft.field.reveal = true;
        self.library.notice = None;
        self.library.discard = false;
        draft.autosave = None;
        if draft.field.buffer.marked.is_none() && draft.field.buffer.value() != draft.saved {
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
        let tools = self.library.section == Section::Tools;
        let notes = self.library.section == Section::Notes;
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
        if tools && matches!(key, "enter" | "escape") {
            if !event.is_held {
                if key == "enter" {
                    if let Some((_, first)) = self.filtered_tools().first() {
                        self.open_entry(&first.id, Section::Tools, w, cx);
                    }
                } else if draft.buffer.value().is_empty() {
                    self.library_command(Command::Back, w, cx);
                } else {
                    self.library.tool_query = Field::default();
                    self.editor_changed(w, cx);
                }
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
            }
            "s" if ctrl && notes && !searching => {
                self.library.notice = Some(if draft.buffer.value().trim().is_empty() {
                    ("请输入便签内容", true)
                } else if self.library.flush().is_ok() {
                    ("已保存到本机", false)
                } else {
                    ("保存失败，请复制备份", true)
                });
                cx.notify();
            }
            _ => match draft.edit_key(event, searching, w, cx) {
                Ok(true) => self.editor_changed(w, cx),
                Ok(false) => {}
                Err(message) => {
                    self.library.notice = Some((message, true));
                    cx.notify();
                }
            },
        }
    }

    pub(super) fn field(&mut self, search: bool, cx: &mut Context<Self>) -> Div {
        let active = self.prompt.is_none() && search == self.library.searching;
        let (field, kind) = if search {
            let kind = if self.library.section == Section::Tools {
                Kind::ToolSearch
            } else {
                Kind::Search
            };
            (self.library.query_mut(), kind)
        } else if self.library.section == Section::Counter {
            (&mut self.library.counter, Kind::Counter)
        } else if self.library.section == Section::Tool {
            (&mut self.library.tool.input, Kind::Plugin)
        } else {
            (&mut self.library.draft.as_mut().unwrap().field, Kind::Note)
        };
        field.render(kind, active, &self.focus, cx)
    }

    pub(super) fn editor_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let body = self.field(false, cx);
        let draft = self.library.draft.as_ref().unwrap();
        let text = draft.field.buffer.value();
        let p = palette(cx);
        let (status, error) = self.library.notice.unwrap_or_else(|| {
            if text.trim().is_empty() && draft.id.is_some() {
                ("内容为空，返回时保留原文", true)
            } else if text.len() >= MAX_BYTES - 4 {
                ("已接近 16 KiB 上限", true)
            } else if text.is_empty() {
                ("输入后自动保存到本机", false)
            } else if !draft.field.editing() {
                ("点击正文定位光标，或按方向键开始编辑", false)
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
            .child(div().my(px(12.)).flex_1().min_h_0().child(body))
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
        let b = &self.library.input().filter(|d| d.editing())?.buffer;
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
        let b = &self.library.input().filter(|d| d.editing())?.buffer;
        Some(UTF16Selection {
            range: b.utf16(b.selection()),
            reversed: b.reversed(),
        })
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.library.input_mut().filter(|d| d.editing()) {
            d.buffer.select(d.buffer.bytes(r));
            d.reveal = true;
            w.notify_text_selection_changed(&self.focus);
            cx.notify();
        }
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(
            self.library
                .input()
                .filter(|d| d.editing())?
                .buffer
                .value()
                .encode_utf16()
                .count(),
        )
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let b = &self.library.input().filter(|d| d.editing())?.buffer;
        Some(b.utf16(b.marked.clone()?))
    }
    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.library.input_mut().filter(|d| d.editing()) {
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
        if let Some(d) = self.library.input_mut().filter(|d| d.editing()) {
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
        if let Some(d) = self.library.input_mut().filter(|d| d.editing()) {
            d.buffer.replace(r, s, true, sel);
            self.editor_changed(w, cx);
        }
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _: Bounds<Pixels>,
        w: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let d = self.library.input().filter(|d| d.editing())?;
        d.caret(d.buffer.bytes(r).start, w)
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let d = self.library.input().filter(|d| d.editing())?;
        let i = d.index(p);
        Some(d.buffer.utf16(i..i).start)
    }
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.library.input().is_some_and(Field::editing)
    }
}
