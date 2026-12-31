//! Route IME composition and edits to the text draft, never to screenshot shortcuts.
use super::super::{
    caret::{self, Caret},
    text_field::{Field, FieldHost, Kind},
};
use super::*;
use crate::annotation::text::Buffer;
use gpui::{Bounds, ElementInputHandler, EntityInputHandler, UTF16Selection, canvas, point, size};
use std::ops::Range;

fn history_key(key: &str, ctrl: bool, shift: bool) -> Option<bool> {
    match (ctrl, key) {
        (true, "z") => Some(shift),
        (true, "y") => Some(true),
        _ => None,
    }
}

impl FieldHost for Overlay {
    fn focus_field(&mut self, _: Kind, _: &mut Context<Self>) -> bool {
        !self.closing && !self.expanded && !self.composing()
    }
    fn active_field(&mut self) -> Option<&mut Field> {
        match &mut self.product {
            Some(Product::Text(field)) => Some(field),
            _ => None,
        }
    }
}

impl Overlay {
    pub(super) fn ocr_field(&self) -> Option<&Field> {
        match &self.product {
            Some(Product::Text(field)) => Some(field),
            _ => None,
        }
    }

    fn input(&self) -> Option<&Buffer> {
        match &self.product {
            Some(Product::Text(field)) => field.editing().then_some(&field.buffer),
            Some(Product::Video(_)) => None,
            None => self.editor.writing().map(|(b, ..)| b),
        }
    }

    fn input_mut(&mut self) -> Option<&mut Buffer> {
        match &mut self.product {
            Some(Product::Text(field)) => field.editing().then_some(&mut field.buffer),
            Some(Product::Video(_)) => None,
            None => self.editor.text_mut(),
        }
    }

    pub(super) fn composing(&self) -> bool {
        self.input().is_some_and(|b| b.marked.is_some())
    }

    pub(super) fn layout(&self) -> Option<Layout> {
        let (b, origin, font) = self.editor.writing()?;
        Layout::new(origin, b.value(), font).ok()
    }

    fn text_changed(&mut self, w: &Window, cx: &mut Context<Self>) {
        if let Some(field) = self.active_field() {
            field.reveal = true;
        }
        self.discard = None;
        w.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    pub(super) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.closing {
            return;
        }
        let k = e.keystroke.key.as_str();
        #[cfg(all(test, feature = "visual-tests"))]
        if self.proof_key(k, w, cx) {
            return;
        }
        let mods = e.keystroke.modifiers;
        let (ctrl, shift) = (mods.control, mods.shift);
        if self.product.is_some() && k == "tab" && !self.composing() {
            if shift {
                w.focus_prev(cx)
            } else {
                w.focus_next(cx)
            }
            return;
        }
        if self.expanded {
            if k == "escape" && !e.is_held {
                w.focus(&self.focus, cx);
                self.expanded = false;
                cx.notify();
            }
            return;
        }
        if self.composing() {
            if k == "escape" {
                self.input_mut().unwrap().clear_mark(true);
                self.text_changed(w, cx);
            }
            return;
        }
        if self.busy {
            if k == "escape" && !e.is_held && self.mode != Mode::Video {
                self.command(Action::Cancel, w, cx);
            }
            return;
        }
        if self.product.is_none() && !self.editor.dragging() && self.editor.writing().is_none() {
            if self.mode == Mode::Video && self.studio.pad.active() {
                return;
            }
            if k == "a" && ctrl && !shift && !mods.alt && self.mode == Mode::Shot {
                if !e.is_held && !self.selection.dragging() && self.handle_offset.is_none() {
                    if self.editor.has_marks() {
                        self.error = Some("已有标注，请先撤销标注再选择全屏".into());
                    } else {
                        self.editor.tool = Tool::Select;
                        self.select_monitor();
                    }
                    cx.notify();
                }
                return;
            }
            if k == "f5" && self.mode == Mode::Shot && !e.is_held && !self.selection.dragging() {
                let r = self
                    .selection
                    .chosen
                    .unwrap_or_else(|| self.snap.scene.hover(self.selection.pointer));
                self.selection.chosen = Some(r);
                if self.snap.scene.blocked(r) {
                    self.adjust(w, cx);
                } else {
                    self.refresh_selection(r, w, cx);
                }
                return;
            }
            if k == "f12" {
                let s = &self.snap.scene;
                let r = self
                    .selection
                    .chosen
                    .unwrap_or_else(|| s.hover(self.selection.pointer));
                self.error = if self.error.as_deref() == Some(self.diagnosis(r)) {
                    None
                } else {
                    Some(self.diagnosis(r).into())
                };
                cx.notify();
                return;
            }
            if let Some(mode) = match k {
                "f1" => Some(Mode::Shot),
                "f2" => Some(Mode::Scroll),
                "f3" => Some(Mode::Video),
                "f4" => Some(Mode::Ocr),
                _ => None,
            } {
                if !e.is_held && !mods.alt {
                    self.switch(mode, cx)
                }
                return;
            }
            if self.mode == Mode::Video
                && self.selection.chosen.is_some()
                && !self.selection.dragging()
            {
                if e.is_held {
                    return;
                }
                match k {
                    "tab" => {
                        self.studio.advance(shift);
                        cx.notify();
                        return;
                    }
                    "space" | "enter" => {
                        let control = self.studio.slot.unwrap_or(studio::Control::Start);
                        if control == studio::Control::Start {
                            self.start_live(w, cx)
                        } else {
                            self.studio_toggle(control);
                            cx.notify()
                        }
                        return;
                    }
                    "escape" if self.studio.drawer != studio::Drawer::Closed => {
                        self.studio.drawer = studio::Drawer::Closed;
                        self.studio.slot = None;
                        cx.notify();
                        return;
                    }
                    _ => {}
                }
            }
        }
        if self.product.is_some() {
            if k == "escape" {
                if !e.is_held {
                    if self.ocr_field().is_some() && self.discard.take().is_some() {
                        w.focus(&self.focus, cx);
                        cx.notify();
                    } else {
                        self.leave(Exit::Back, w, cx);
                    }
                }
                return;
            }
            // GPUI dispatches Space/Enter to the focused control. A bubbled event
            // must not also save the video or insert a character in the editor.
            if !self.focus.is_focused(w) && !ctrl && matches!(k, "space" | "enter") {
                return;
            }
            if matches!(self.product, Some(Product::Video(_))) {
                if !e.is_held && (k == "enter" || k == "s" && ctrl) {
                    self.publish_product(Action::Save, w, cx);
                } else {
                    self.review_key(e, cx);
                }
                return;
            }
            if !self.focus.is_focused(w) {
                return;
            }
            if let Some(field) = self.active_field() {
                match field.edit_key(e, false, w, cx) {
                    Ok(true) => self.text_changed(w, cx),
                    Ok(false) => {}
                    Err(msg) => {
                        self.error = Some(msg.into());
                        cx.notify();
                    }
                }
            }
            return;
        } else if self.mode != Mode::Shot && !matches!(k, "escape" | "tab") {
            return;
        }
        if k == "escape" {
            if e.is_held {
                return;
            }
            if self.editor.cancel_draft() {
                self.selecting_text = false;
                self.error = None;
                self.text_changed(w, cx);
            } else {
                self.command(Action::Cancel, w, cx);
            }
            return;
        }
        if let Some(redo) = history_key(k, ctrl, shift) {
            self.crop.cancel();
            self.editor.history(redo);
            self.text_changed(w, cx);
            return;
        }
        if self.editor.writing().is_some() {
            let vertical = if matches!(k, "up" | "down") {
                self.layout()
            } else {
                None
            };
            let b = self.editor.text_mut().unwrap();
            match k {
                "enter" if ctrl && self.product.is_none() => self.editor.finish(),
                "enter" => {
                    if let Err(msg) = b.try_edit(None, "\n", false, None) {
                        self.error = Some(msg.into());
                        cx.notify();
                        return;
                    }
                }
                "backspace" => b.delete(true),
                "delete" => b.delete(false),
                "left" | "right" | "home" | "end" => b.navigate(k, shift),
                "up" | "down" => {
                    if let Some(l) = vertical {
                        let mut p = l.caret(b.cursor());
                        p.y += if k == "up" { -l.height } else { l.height };
                        b.move_to(l.index(p), shift);
                    }
                }
                "a" if ctrl => b.select(0..b.value().len()),
                "v" if ctrl => {
                    #[cfg(not(test))]
                    if let Some(s) = cx.read_from_clipboard().and_then(|v| v.text())
                        && let Err(msg) = b.try_edit(None, &s, false, None)
                    {
                        self.error = Some(msg.into());
                        cx.notify();
                        return;
                    }
                }
                // Printable input arrives through EntityInputHandler. All screenshot
                // shortcuts (including Ctrl+C and Ctrl+S) stay inactive while typing.
                _ => return,
            }
            self.text_changed(w, cx);
            return;
        }
        // Sampling stays available during a drag, after text and IME have had first refusal.
        if self.mode == Mode::Shot && !e.is_held {
            match k {
                "f" if !mods.modified() => {
                    self.loupe.toggle();
                    cx.notify();
                    return;
                }
                "c" if mods == gpui::Modifiers::secondary_key(cx) => {
                    self.copy_color(w, cx);
                    return;
                }
                _ => {}
            }
        }
        if self.editor.dragging() || self.selection.dragging() || self.handle_offset.is_some() {
            return;
        }
        // Keep repeat for positioning, after the text, IME and review routes.
        if self.mode == Mode::Shot
            && self.editor.tool == Tool::Select
            && !mods.alt
            && !mods.platform
            && !mods.function
            && let Some((dx, dy)) = match k {
                "left" => Some((-1, 0)),
                "right" => Some((1, 0)),
                "up" => Some((0, -1)),
                "down" => Some((0, 1)),
                _ => None,
            }
        {
            let step = if shift { 10 } else { 1 };
            if self.selection.nudge(dx * step, dy * step, ctrl) || self.crop.running() {
                self.crop.cancel();
                self.error = None;
                cx.notify();
            }
            return;
        }
        if e.is_held {
            return;
        }
        match k {
            "i" if !mods.modified() => self.smart_crop(false, cx),
            "enter" if !ctrl => self.command(Action::Copy, w, cx),
            "s" if ctrl => self.command(Action::Save, w, cx),
            "tab" => {
                self.flipped = !self.flipped;
                cx.notify();
            }
            _ if !mods.modified() => self.tool_key(k, w, cx),
            _ => {}
        }
    }

    pub(super) fn text_overlay(
        &self,
        mut root: Div,
        r: Rect,
        m: Mapping,
        cx: &Context<Self>,
    ) -> Div {
        let Some((b, _, font)) = self.editor.writing() else {
            return root;
        };
        let colors = palette(cx);
        let view = cx.entity();
        let focus = self.focus.clone();
        root = root.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, cx| {
                    window.handle_input(&focus, ElementInputHandler::new(bounds, view), cx);
                },
            )
            .absolute()
            .size_full(),
        );
        let Some(l) = self.layout() else { return root };
        let caret = l.caret(b.cursor());
        let line_height = l.height as f32 / m.scale;
        if b.value().is_empty() {
            root = root.child(
                at(m.x(caret.x) + 3., m.y(caret.y), 151., line_height)
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .px(px(7.))
                    .bg(rgb(colors.base))
                    .text_color(rgb(colors.text))
                    .text_size(px(13.))
                    .child("输入文字，Enter 换行"),
            );
        }
        for range in l.highlights(b.selection()) {
            if let Some(a) = r.intersection(range) {
                root = root.child(
                    at(
                        m.x(a.x),
                        m.y(a.y),
                        a.width() as f32 / m.scale,
                        a.height() as f32 / m.scale,
                    )
                    .bg(rgba(0x2698f251)),
                );
            }
        }
        if let Some(marked) = &b.marked {
            for a in l.highlights(marked.clone()) {
                let underline = Rect::new(
                    a.x,
                    a.bottom - (2. * m.scale).round() as i32,
                    a.right,
                    a.bottom,
                );
                let Some(a) = r.intersection(underline) else {
                    continue;
                };
                root = root.child(
                    at(
                        m.x(a.x),
                        m.y(a.y),
                        a.width() as f32 / m.scale,
                        a.height() as f32 / m.scale,
                    )
                    .bg(rgb(colors.accent)),
                );
            }
        }
        let x = m.x(caret.x.clamp(r.x, r.right - 1));
        let y = m.y(caret.y.clamp(r.y, (r.bottom - l.height).max(r.y)));
        let font_size = px(font as f32 / m.scale);
        let indicator = Caret::for_buffer(b, self.editor.revision);
        let target = self.focus.clone();
        root.child(
            canvas(
                |_, _, _| (),
                move |bounds, _, w, cx| {
                    if target.is_focused(w) && indicator.visible(w, cx) {
                        let line = caret::anchor(w, point(px(x), px(y)), bounds, px(line_height));
                        let stem = caret::stem(w, line, font_size);
                        caret::paint(w, stem, colors.caret);
                    }
                },
            )
            .absolute()
            .left(px(m.x(r.x)))
            .top(px(m.y(r.y)))
            .w(px(r.width() as f32 / m.scale))
            .h(px(r.height() as f32 / m.scale)),
        )
    }
}

impl EntityInputHandler for Overlay {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let b = self.input()?;
        let r = b.bytes(range);
        *actual = Some(b.utf16(r.clone()));
        Some(b.value()[r].to_owned())
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let b = self.input()?;
        Some(UTF16Selection {
            range: b.utf16(b.selection()),
            reversed: b.reversed(),
        })
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = self.input_mut() {
            b.select(b.bytes(r));
            if let Some(field) = self.active_field() {
                field.reveal = true;
            }
            w.notify_text_selection_changed(&self.focus);
            cx.notify();
        }
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.input()?.value().encode_utf16().count())
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let b = self.input()?;
        Some(b.utf16(b.marked.clone()?))
    }
    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = self.input_mut() {
            b.clear_mark(false);
            self.text_changed(w, cx);
        }
    }
    fn replace_text_in_range(
        &mut self,
        r: Option<Range<usize>>,
        s: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(b) = self.input_mut() {
            if let Err(msg) = b.try_edit(r, s, false, None) {
                self.error = Some(msg.into());
                w.notify_text_input_changed(&self.focus);
                cx.notify();
            } else {
                self.text_changed(w, cx);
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
        if let Some(b) = self.input_mut() {
            if let Err(msg) = b.try_edit(r, s, true, sel) {
                self.error = Some(msg.into());
                w.notify_text_input_changed(&self.focus);
                cx.notify();
            } else {
                self.text_changed(w, cx);
            }
        }
    }
    fn bounds_for_range(
        &mut self,
        r: Range<usize>,
        _: Bounds<gpui::Pixels>,
        w: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<gpui::Pixels>> {
        let m = self.map(w);
        let b = self.input()?;
        if let Some(field) = self.ocr_field() {
            return field.caret(b.bytes(r).start, w);
        }
        let l = self.layout()?;
        let p = self
            .selection
            .chosen?
            .clamp_boundary(l.caret(b.bytes(r).start));
        Some(Bounds::new(
            point(px(m.x(p.x)), px(m.y(p.y))),
            size(px(2.), px(l.height as f32 / m.scale)),
        ))
    }
    fn character_index_for_point(
        &mut self,
        p: gpui::Point<gpui::Pixels>,
        w: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let n = if let Some(field) = self.ocr_field() {
            field.index(p)
        } else {
            self.layout()?.index(self.point(w, p))
        };
        Some(self.input()?.utf16(n..n).start)
    }
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        !self.expanded && !self.closing && self.input().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_shortcuts() {
        assert_eq!(history_key("z", true, false), Some(false));
        assert_eq!(history_key("y", true, false), Some(true));
        assert_eq!(history_key("z", true, true), Some(true));
        assert_eq!(history_key("z", false, true), None);
    }
}
