use super::*;
use unicode_segmentation::UnicodeSegmentation;

fn counts(text: &str) -> [usize; 4] {
    let mut chars = 0;
    let mut visible = 0;
    let mut lines = usize::from(!text.is_empty());
    for g in text.graphemes(true) {
        chars += 1;
        visible += usize::from(!g.trim().is_empty());
        lines += usize::from(g == "\n");
    }
    [chars, visible, lines, text.len()]
}

impl Launcher {
    pub(super) fn counter_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let input = self.field(false, cx);
        let text = self.library.counter.buffer.value();
        let metrics = ["字符数", "不含空白", "行数", "UTF-8 字节数"]
            .into_iter()
            .zip(counts(text));
        let (notice, error) = self
            .library
            .notice
            .unwrap_or(("文本仅在本次运行中保留，最多输入 16 KiB。", false));
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(14.))
            .px(px(22.))
            .pt(px(10.))
            .pb(px(18.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(21.))
                            .line_height(px(30.))
                            .child(plugins::COUNTER.title),
                    )
                    .child(
                        div()
                            .id("clear-counter")
                            .aria_label("清空文本")
                            .tab_index(1)
                            .button(p.secondary)
                            .rounded(px(8.))
                            .px(px(13.))
                            .py(px(6.))
                            .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
                            .on_click(cx.listener(|this, _, w, cx| {
                                if !this.library.composing() {
                                    this.library.counter = Default::default();
                                    this.library.notice = None;
                                    w.focus(&this.focus, cx);
                                    w.notify_text_input_changed(&this.focus);
                                    cx.notify();
                                }
                            }))
                            .child("清空文本"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .children(metrics.map(|(label, value)| {
                        div()
                            .flex_1()
                            .rounded(px(12.))
                            .border_1()
                            .border_color(rgb(p.line))
                            .bg(rgb(p.panel))
                            .px(px(16.))
                            .py(px(11.))
                            .child(
                                div()
                                    .text_color(rgb(p.muted))
                                    .text_size(px(13.))
                                    .child(label),
                            )
                            .child(
                                div()
                                    .text_color(rgb(p.accent))
                                    .text_size(px(23.))
                                    .line_height(px(32.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(value.to_string()),
                            )
                    })),
            )
            .child(div().flex_1().min_h_0().child(input))
            .child(
                div()
                    .text_color(rgb(if error { p.error } else { p.muted }))
                    .text_size(px(13.))
                    .child(notice),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn counts_visible_characters_and_trailing_lines() {
        assert_eq!(counts(""), [0, 0, 0, 0]);
        assert_eq!(counts("中 e\u{301}\n"), [4, 2, 2, 8]);
        assert_eq!(counts("👍🏽"), [1, 1, 1, 8]);
    }
}
