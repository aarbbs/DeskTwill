//! UTF-8 edit state and conversion for GPUI's UTF-16 IME interface.
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub const MAX_BYTES: usize = 64 * 1024;

#[derive(Default, Clone)]
struct State {
    body: String,
    anchor: usize,
    cursor: usize,
}

#[derive(Default)]
pub struct Buffer {
    state: State,
    pub marked: Option<Range<usize>>,
    before_ime: Option<State>,
    past: Vec<State>,
    future: Vec<State>,
}

fn byte(s: &str, n: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        if units >= n {
            return i;
        }
        units += c.len_utf16();
    }
    s.len()
}

impl Buffer {
    // Clipboard previews retain the entire original text, including tabs.
    // They are never passed to an editable input handler.
    pub fn for_preview(body: String) -> Self {
        Self {
            state: State {
                body,
                ..Default::default()
            },
            ..Default::default()
        }
    }
    pub fn value(&self) -> &str {
        &self.state.body
    }
    pub fn characters(&self) -> usize {
        self.value().graphemes(true).count()
    }
    pub fn cursor(&self) -> usize {
        self.state.cursor
    }
    pub fn reversed(&self) -> bool {
        self.state.cursor < self.state.anchor
    }
    pub fn selection(&self) -> Range<usize> {
        let (a, b) = (self.state.anchor, self.cursor());
        a.min(b)..a.max(b)
    }
    pub fn bytes(&self, r: Range<usize>) -> Range<usize> {
        let start = byte(self.value(), r.start);
        start..byte(self.value(), r.end).max(start)
    }
    pub fn utf16(&self, r: Range<usize>) -> Range<usize> {
        let units = |i| self.value()[..i].encode_utf16().count();
        units(r.start)..units(r.end)
    }
    pub fn select(&mut self, r: Range<usize>) {
        self.state.anchor = r.start;
        self.state.cursor = r.end;
    }
    pub fn move_to(&mut self, i: usize, extend: bool) {
        if !extend {
            self.state.anchor = i;
        }
        self.state.cursor = i;
    }
    pub fn navigate(&mut self, key: &str, shift: bool) {
        let i = self.cursor();
        let sel = self.selection();
        let s = self.value();
        let pos = match key {
            "left" if !shift && !sel.is_empty() => sel.start,
            "right" if !shift && !sel.is_empty() => sel.end,
            "left" => s[..i].grapheme_indices(true).next_back().map_or(0, |g| g.0),
            "right" => i + s[i..].graphemes(true).next().map_or(0, str::len),
            "home" => s[..i].rfind('\n').map_or(0, |start| start + 1),
            "end" => s[i..].find('\n').map_or(s.len(), |end| i + end),
            _ => return,
        };
        self.move_to(pos, shift);
    }
    pub fn delete(&mut self, back: bool) {
        if self.selection().is_empty() {
            self.navigate(if back { "left" } else { "right" }, true);
        }
        if !self.selection().is_empty() {
            self.replace(None, "", false, None);
        }
    }

    fn record(&mut self, state: State) {
        if self.past.len() >= 64 {
            self.past.remove(0);
        }
        self.past.push(state);
        self.future.clear();
    }
    // An interactive edit is atomic. In particular a rejected IME commit must
    // restore the selection that existed before composition began.
    pub fn try_edit(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        mark: bool,
        selected: Option<Range<usize>>,
    ) -> Result<(), &'static str> {
        let target = range
            .clone()
            .map(|r| self.bytes(r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let free = MAX_BYTES.saturating_sub(self.value().len() - target.len());
        if text.len() > free && (text.len() > free * 2 || text.replace("\r\n", "\n").len() > free) {
            self.clear_mark(true);
            return Err("超出 64 KiB，本次输入未写入，请删减或分段输入");
        }
        self.replace(range, text, mark, selected);
        Ok(())
    }

    pub fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        mark: bool,
        selected: Option<Range<usize>>,
    ) {
        let target = range
            .map(|r| self.bytes(r))
            .or_else(|| self.marked.clone())
            .unwrap_or_else(|| self.selection());
        let mut text = text.replace("\r\n", "\n").replace('\r', "\n");
        text.retain(|ch| !ch.is_control() || matches!(ch, '\n' | '\t'));
        // Interactive edits are checked atomically by try_edit. Never truncate
        // existing text when loading a document into the editor.
        let start = target.start;
        let end = start + text.len();
        let previous = self.before_ime.take().unwrap_or_else(|| self.state.clone());
        self.state.body.replace_range(target, &text);
        self.marked = (mark && !text.is_empty()).then_some(start..end);
        if self.marked.is_some() {
            self.before_ime = Some(previous);
        } else if previous.body != self.state.body {
            self.record(previous);
        }
        let sel = selected
            .map(|r| start + byte(&text, r.start)..start + byte(&text, r.end))
            .unwrap_or(end..end);
        self.select(sel);
    }

    pub fn clear_mark(&mut self, cancel: bool) {
        self.marked = None;
        if let Some(previous) = self.before_ime.take() {
            if cancel {
                self.state = previous;
            } else {
                self.record(previous);
            }
        }
    }

    pub fn can_history(&self, redo: bool) -> bool {
        self.marked.is_none() && !(if redo { &self.future } else { &self.past }).is_empty()
    }
    pub fn history(&mut self, redo: bool) {
        let (from, to) = if redo {
            (&mut self.future, &mut self.past)
        } else {
            (&mut self.past, &mut self.future)
        };
        if let Some(s) = from.pop() {
            to.push(std::mem::replace(&mut self.state, s));
        }
    }
    pub fn finish(&mut self) {
        self.past = Vec::new();
        self.future = Vec::new();
        self.before_ime = None;
        self.marked = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ime_updates_commit_once_and_keep_utf16_ranges() {
        let mut b = Buffer::default();
        b.replace(None, "🙂", false, None);
        b.replace(None, "z", true, None);
        b.replace(None, "zhong", true, Some(5..5));
        assert_eq!(b.utf16(b.marked.clone().unwrap()), 2..7);
        b.replace(None, "中", false, None);
        assert_eq!(b.value(), "🙂中");
        assert_eq!(b.bytes(2..3), 4..7);
        b.history(false);
        assert_eq!(b.value(), "🙂");
        b.history(true);
        b.replace(None, "fang", true, None);
        b.clear_mark(true);
        assert_eq!(b.value(), "🙂中");
        b.delete(true);
        b.delete(true);
        assert!(b.value().is_empty());
    }
    #[test]
    fn multiline_selection_and_branch() {
        let mut b = Buffer::default();
        b.replace(None, "你好\r\n第二行", false, None);
        b.navigate("home", true);
        b.replace(None, "再见", false, None);
        assert_eq!(b.value(), "你好\n再见");
        b.history(false);
        assert_eq!(b.value(), "你好\n第二行");
        b.replace(None, "第三行", false, None);
        assert!(!b.can_history(true));
    }
}

#[test]
fn plugin_input_distinguishes_tabs_and_spaces() {
    let mut b = Buffer::default();
    b.replace(None, "A\tB\r\nA    B", false, None);
    assert_eq!(b.value(), "A\tB\nA    B");
    assert_eq!(b.value().lines().next().unwrap().len(), 3);
}

#[test]
fn over_limit_never_replaces_a_selection_or_leaves_partial_ime() {
    let mut b = Buffer::default();
    b.try_edit(None, &"x".repeat(MAX_BYTES), false, None)
        .unwrap();
    assert!(b.try_edit(None, "字", false, None).is_err());
    b.select(0..1);
    b.try_edit(None, "z", true, None).unwrap();
    assert!(b.try_edit(None, "字", false, None).is_err());
    assert_eq!(b.value(), "x".repeat(MAX_BYTES));
    assert!(b.marked.is_none());
    b.select(0..3);
    b.try_edit(None, "字", false, None).unwrap();
    assert_eq!(b.value().len(), MAX_BYTES);
    b.select(0..MAX_BYTES);
    b.try_edit(None, "e\u{301}👩‍🔧", false, None).unwrap();
    assert_eq!(b.characters(), 2);
}
