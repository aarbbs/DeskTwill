use super::super::text_field::{Field, FieldHost, Kind};
use super::*;
use crate::annotation::text::MAX_BYTES;
use gpui::{Bounds, EntityInputHandler, Pixels, Point, UTF16Selection};
use std::ops::Range;

pub(super) struct Draft {
    pub(super) id: Option<i64>,
    pub(super) field: Field,
    pub(super) saved: String,
    // Autosave advances saved, but must not end an editing session.
    original: String,
    autosave: Option<Task<()>>,
}

impl Draft {
    pub(super) fn can_finish(&self) -> bool {
        let text = self.field.buffer.value();
        self.field.buffer.marked.is_none() && !text.trim().is_empty() && text != self.original
    }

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
            original: saved.clone(),
            saved,
            autosave: None,
        }
    }
}

impl FieldHost for Launcher {
    fn focus_field(&mut self, kind: Kind, cx: &mut Context<Self>) -> bool {
        let search = matches!(kind, Kind::Search | Kind::ToolSearch);
        if self.prompt.is_some() {
            return false;
        }
        if self.settings.has_input() {
            return self.settings.focus_input(kind);
        }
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
        if self.settings.visible || self.prompt.is_some() {
            return self.input_mut();
        }
        self.library.pointer_field_mut()
    }
}

impl Launcher {
    fn input(&self) -> Option<&Field> {
        if self.prompt.is_some() {
            return None;
        }
        if self.settings.visible {
            return self
                .settings
                .input_active
                .then_some(self.settings.active_input());
        }
        self.library.input()
    }
    fn input_mut(&mut self) -> Option<&mut Field> {
        if self.prompt.is_some() {
            return None;
        }
        if self.settings.visible {
            return self
                .settings
                .input_active
                .then_some(self.settings.active_input_mut());
        }
        self.library.input_mut()
    }
    pub(super) fn editor_changed(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.settings.input_active {
            self.settings.active_input_mut().reveal = true;
            self.settings.notice = None;
            w.notify_text_input_changed(&self.focus);
            cx.notify();
            return;
        }
        if self.library.section == Section::Tool {
            self.library.tool.edited();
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
        let section = self.library.section;
        let tools = section == Section::Home;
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
                    if let Some(first) = self.filtered_tools().first() {
                        self.open_home_entry(first, w, cx);
                    }
                } else if !draft.buffer.value().is_empty() {
                    self.library.tool_query = Field::default();
                    self.editor_changed(w, cx);
                } else {
                    self.library.searching = false;
                    cx.notify();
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
        if let Some(action) = editor_action(section, key, ctrl) {
            if notes
                && ctrl
                && key == "enter"
                && !self.library.draft.as_ref().is_some_and(Draft::can_finish)
            {
                return;
            }
            if !event.is_held {
                match action {
                    EditorAction::Run => {
                        self.run_tool(cx);
                        cx.notify();
                    }
                    EditorAction::Back => self.library_command(Command::Back, w, cx),
                }
            }
            return;
        }
        match key {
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
            let kind = if self.library.section == Section::Home {
                Kind::ToolSearch
            } else {
                Kind::Search
            };
            (self.library.query_mut(), kind)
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
            } else if text.len() >= MAX_BYTES * 9 / 10 {
                ("已接近 64 KiB 上限", true)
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
                        if error { p.error } else { p.muted },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .when(error, |s| s.text_color(rgb(p.error)))
                            .child(status),
                    )
                    .child(format!(
                        "{} 字符   ·   {}",
                        draft.field.buffer.characters(),
                        if draft.can_finish() {
                            "Ctrl + Enter 完成"
                        } else {
                            "Esc 返回"
                        }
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
        let b = &self.input().filter(|d| d.editing())?.buffer;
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
        let b = &self.input().filter(|d| d.editing())?.buffer;
        Some(UTF16Selection {
            range: b.utf16(b.selection()),
            reversed: b.reversed(),
        })
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.input_mut().filter(|d| d.editing()) {
            d.buffer.select(d.buffer.bytes(r));
            d.reveal = true;
            w.notify_text_selection_changed(&self.focus);
            cx.notify();
        }
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(
            self.input()
                .filter(|d| d.editing())?
                .buffer
                .value()
                .encode_utf16()
                .count(),
        )
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let b = &self.input().filter(|d| d.editing())?.buffer;
        Some(b.utf16(b.marked.clone()?))
    }
    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(d) = self.input_mut().filter(|d| d.editing()) {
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
        if let Some(d) = self.input_mut().filter(|d| d.editing()) {
            if let Err(msg) = d.buffer.try_edit(r, s, false, None) {
                if self.settings.input_active {
                    self.settings.notice = Some(msg.into());
                } else {
                    self.library.notice = Some((msg, true));
                }
                w.notify_text_input_changed(&self.focus);
                cx.notify();
            } else {
                self.editor_changed(w, cx);
            }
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
        if let Some(d) = self.input_mut().filter(|d| d.editing()) {
            if let Err(msg) = d.buffer.try_edit(r, s, true, sel) {
                if self.settings.input_active {
                    self.settings.notice = Some(msg.into());
                } else {
                    self.library.notice = Some((msg, true));
                }
                w.notify_text_input_changed(&self.focus);
                cx.notify();
            } else {
                self.editor_changed(w, cx);
            }
        }
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _: Bounds<Pixels>,
        w: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let d = self.input().filter(|d| d.editing())?;
        d.caret(d.buffer.bytes(r).start, w)
    }
    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let d = self.input().filter(|d| d.editing())?;
        let i = d.index(p);
        Some(d.buffer.utf16(i..i).start)
    }
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.input().is_some_and(Field::editing)
    }
}

#[derive(Debug, PartialEq)]
enum EditorAction {
    Run,
    Back,
}

fn editor_action(section: Section, key: &str, ctrl: bool) -> Option<EditorAction> {
    match (section, key, ctrl) {
        (_, "escape", _) | (Section::Notes, "enter", true) => Some(EditorAction::Back),
        (Section::Tool, "enter", true) => Some(EditorAction::Run),
        _ => None,
    }
}

#[test]
fn ctrl_enter_keeps_plugin_input() {
    use EditorAction::{Back, Run};
    assert_eq!(editor_action(Section::Tool, "enter", true), Some(Run));
    assert_eq!(editor_action(Section::Tool, "enter", false), None);
    assert_eq!(editor_action(Section::Notes, "enter", true), Some(Back));
    assert_eq!(editor_action(Section::Tool, "escape", false), Some(Back));
}

#[test]
fn finishing_requires_a_real_change_even_across_autosave() {
    let mut draft = Draft::new(Some(1), "原文");
    assert!(!draft.can_finish());
    draft.field = Field::new("修改后");
    draft.saved = "修改后".into();
    assert!(draft.can_finish());
    draft.field = Field::new("原文");
    assert!(!draft.can_finish());
    draft.field = Field::new("  ");
    assert!(!draft.can_finish());
    assert!(!Draft::new(None, "").can_finish());
}
