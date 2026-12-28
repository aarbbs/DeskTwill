//! Route IME composition and edits to the text draft, never to screenshot shortcuts.
use super::*;
use gpui::{Bounds, ElementInputHandler, EntityInputHandler, UTF16Selection, canvas, point, size};
use std::ops::Range;

fn history_key(key: &str, ctrl: bool, shift: bool) -> Option<bool> {
    match (ctrl, key) {
        (true, "z") => Some(shift),
        (true, "y") => Some(true),
        _ => None,
    }
}

impl Overlay {
    pub(super) fn layout(&self) -> Option<Layout> {
        let (b, origin, font) = self.editor.writing()?;
        Layout::new(origin, b.value(), font).ok()
    }

    fn text_changed(&self, w: &Window, cx: &mut Context<Self>) {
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
        if self.editor.composing() {
            if k == "escape" {
                self.editor.text_mut().unwrap().clear_mark(true);
                self.text_changed(w, cx);
            }
            return;
        }
        if self.busy {
            if k == "escape" && !e.is_held {
                self.command(Action::Cancel, w, cx);
            }
            return;
        }
        if self.product.is_none() && !self.editor.dragging() && self.editor.writing().is_none() {
            if self.mode == Mode::Video && self.studio.pad.active() {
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
                        let slots: &[usize] = if self.studio.open {
                            &[2, 1, 3, 4, 5, 6, 7, 8, 9]
                        } else {
                            &[2, 1, 9]
                        };
                        let here = slots.iter().position(|&i| i == self.studio.slot);
                        self.studio.slot = slots[here.map_or(0, |i| {
                            (i + if shift { slots.len() - 1 } else { 1 }) % slots.len()
                        })];
                        cx.notify();
                        return;
                    }
                    "space" | "enter" => {
                        if matches!(self.studio.slot, 0 | 9) {
                            self.start_live(w, cx)
                        } else {
                            self.studio_toggle(self.studio.slot - 1);
                            cx.notify()
                        }
                        return;
                    }
                    "escape" if self.studio.open => {
                        self.studio.open = false;
                        self.studio.slot = 0;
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
                    self.back(w, cx);
                }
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
                "enter" => b.replace(None, "\n", false, None),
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
                "v" if ctrl =>
                {
                    #[cfg(not(test))]
                    if let Some(s) = cx.read_from_clipboard().and_then(|v| v.text()) {
                        b.replace(None, &s, false, None);
                    }
                }
                // Printable input arrives through EntityInputHandler. All screenshot
                // shortcuts (including Ctrl+C and Ctrl+S) stay inactive while typing.
                _ => return,
            }
            self.text_changed(w, cx);
            return;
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
            if self.selection.nudge(dx * step, dy * step, ctrl) {
                self.error = None;
                cx.notify();
            }
            return;
        }
        if e.is_held {
            return;
        }
        match k {
            "enter" if !ctrl => self.command(Action::Copy, w, cx),
            "s" if ctrl => self.command(Action::Save, w, cx),
            "c" if ctrl => self.command(Action::Copy, w, cx),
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
        let Some((b, _, _)) = self.editor.writing() else {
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
        let (x, y, line_height) = if self.ocr_view.rect.is_some() {
            let Some(a) =
                r.intersection(Rect::new(caret.x, caret.y, caret.x + 1, caret.y + l.height))
            else {
                return root;
            };
            (m.x(a.x), m.y(a.y), a.height() as f32 / m.scale)
        } else {
            let x = m.x(caret.x.clamp(r.x, r.right - 1));
            let y = m.y(caret.y.clamp(r.y, (r.bottom - l.height).max(r.y)));
            (x, y, line_height)
        };
        root.child(at(x - 1., y, 4., line_height).bg(rgba((colors.panel << 8) | 0xb0)))
            .child(at(x, y, 2., line_height).bg(rgb(colors.accent)))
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
        let (b, _, _) = self.editor.writing()?;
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
        let (b, _, _) = self.editor.writing()?;
        Some(UTF16Selection {
            range: b.utf16(b.selection()),
            reversed: b.reversed(),
        })
    }
    fn set_selected_text_range(&mut self, r: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = self.editor.text_mut() {
            b.select(b.bytes(r));
            w.notify_text_selection_changed(&self.focus);
            cx.notify();
        }
    }
    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.editor.writing()?.0.value().encode_utf16().count())
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let (b, _, _) = self.editor.writing()?;
        Some(b.utf16(b.marked.clone()?))
    }
    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(b) = self.editor.text_mut() {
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
        if let Some(b) = self.editor.text_mut() {
            b.replace(r, s, false, None);
            self.text_changed(w, cx);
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
        if let Some(b) = self.editor.text_mut() {
            b.replace(r, s, true, sel);
            self.text_changed(w, cx);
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
        let b = self.editor.writing()?.0;
        let l = self.layout()?;
        let p = self
            .ocr_view
            .rect
            .or(self.selection.chosen)?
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
        let n = self.layout()?.index(self.point(w, p));
        Some(self.editor.writing()?.0.utf16(n..n).start)
    }
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.editor.writing().is_some()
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
