use super::*;

const IMAGE_LIMITS: [(i64, &str); 4] = [
    (50, "50 条"),
    (100, "100 条"),
    (200, "200 条"),
    (500, "500 条"),
];
fn presets(image: bool) -> [(i64, &'static str); 4] {
    if image { IMAGE_LIMITS } else { prompts::LIMITS }
}

fn limit(image: bool, keep: i64) -> Op {
    Op::Limit {
        image,
        keep,
        approved: Impact::default(),
    }
}

fn card(p: &Palette) -> Div {
    div()
        .flex_none()
        .rounded(px(PANEL_RADIUS))
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(p.panel))
        .px(px(14.))
}

fn setting_row(label: &'static str, controls: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .child(div().flex_none().w(px(76.)).child(label))
        .child(controls)
}

impl Settings {
    pub(super) fn history_usage(db: &Store) -> Result<[Usage; 2]> {
        Ok([db.usage()?, db.category_usage(true)?])
    }

    pub(super) fn open_history(&mut self, db: Option<&Store>) {
        self.usage = db.and_then(|db| Self::history_usage(db).ok()).unwrap_or([
            Usage::default(),
            Usage {
                limit: 100,
                ..Default::default()
            },
        ]);
        self.reset_count(false);
        self.reset_count(true);
    }

    pub(super) fn reset_count(&mut self, image: bool) {
        let n = self.usage[usize::from(image)].limit;
        let input = if image {
            &mut self.secondary
        } else {
            &mut self.input
        };
        *input = if presets(image).iter().any(|&(keep, _)| keep == n) {
            Field::default()
        } else {
            Field::new(&n.to_string())
        };
    }

    fn count_field(&self, image: bool) -> &Field {
        if image { &self.secondary } else { &self.input }
    }

    fn count(&self, image: bool) -> Option<i64> {
        let raw = self.count_field(image).buffer.value().trim();
        if !raw.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        raw.parse().ok().filter(|n| (1..=MAX_HISTORY).contains(n))
    }

    pub(super) fn count_change(&self, image: bool) -> Option<Op> {
        let u = self.usage[usize::from(image)];
        self.count(image)
            .filter(|&n| n != u.limit && self.count_field(image).buffer.marked.is_none())
            .map(|n| limit(image, n))
    }

    pub(super) fn history_status(&self, p: &Palette) -> Div {
        let message = self.notice.as_deref().unwrap_or(if self.show_progress {
            "正在调整历史记录…"
        } else {
            "验证码暂存 3 分钟，密码暂存 15 分钟，暂停时清除"
        });
        div()
            .text_size(px(13.))
            .text_color(rgb(if self.notice.is_some() {
                p.error
            } else {
                p.muted
            }))
            .child(message.to_owned())
    }

    fn category(
        &self,
        image: bool,
        input: Div,
        busy: bool,
        cx: &Context<Launcher>,
    ) -> Stateful<Div> {
        let p = palette(cx);
        let u = self.usage[usize::from(image)];
        let title = if image { "图片" } else { "文字" };
        let field = self.count_field(image);
        let entered = self.count(image);
        let invalid = entered.is_none() && !field.buffer.value().is_empty();
        let focused = self.input_active && self.editing_secondary == image;
        let custom = !presets(image).iter().any(|&(n, _)| n == u.limit);
        let status = if invalid {
            format!("请输入 1 到 {MAX_HISTORY} 的整数")
        } else if custom && entered != Some(u.limit) {
            format!("当前上限 {} 条", u.limit)
        } else {
            format!("已保存 {} 条", u.stored.count)
        };

        let counts = prompts::segment_track(p)
            .flex_1()
            .min_w_0()
            .children(presets(image).map(|(keep, label)| {
                prompts::segment(keep == u.limit, p, |style| {
                    action(label, limit(image, keep), style.pending(busy), cx)
                        .aria_label(format!("{title} {label}"))
                        .child(label)
                })
                .flex_1()
                .min_w_0()
            }));
        let count_row = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(8.))
            .child(counts)
            .child(
                div().w(px(96.)).h(px(38.)).flex_none().child(
                    input
                        .rounded(px(CONTROL_RADIUS))
                        .border_color(rgb(if invalid {
                            p.error
                        } else if focused || custom {
                            p.accent
                        } else {
                            p.line
                        })),
                ),
            )
            .child(
                action(
                    if image {
                        "应用图片条数"
                    } else {
                        "应用文字条数"
                    },
                    Op::ApplyCount(image),
                    p.available(p.primary, self.count_change(image).is_some())
                        .pending(busy),
                    cx,
                )
                .text_size(px(13.))
                .flex_none()
                .child("应用"),
            );
        card(p)
            .id(title)
            .flex()
            .flex_col()
            .py(px(10.))
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(if invalid { p.error } else { p.muted }))
                            .child(status),
                    ),
            )
            .child(setting_row("条数上限", count_row))
    }

    pub(super) fn privacy(
        &self,
        body: Div,
        app: &Launcher,
        text: Div,
        images: Div,
        cx: &Context<Launcher>,
    ) -> Div {
        let p = palette(cx);
        let busy = app.library.capacity_busy;
        let recording = app.library.recording;
        let [t, i] = self.usage;
        let total = t.stored.count + i.stored.count;
        let temporary = app.library.temporary_count();
        let size = space(t.stored.bytes + i.stored.bytes);
        let line = || card(p).h(px(50.)).flex().items_center().justify_between();
        body.pt(px(6.))
            .pb(px(10.))
            .gap(px(10.))
            .child(line().child("记录剪贴板历史").child(switch_button(
                "记录剪贴板历史",
                recording,
                Op::Record(!recording),
                cx,
            )))
            .child(self.category(false, text, busy, cx))
            .child(self.category(true, images, busy, cx))
            .child(
                line()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child("全部历史")
                            .child(
                                div()
                                    .text_color(rgb(p.muted))
                                    .text_size(px(13.))
                                    .child(format!(
                                        "已存 {total} 条 · {size} · 暂存 {temporary} 条"
                                    )),
                            ),
                    )
                    .child(
                        action(
                            "清空历史",
                            Op::Clear,
                            p.available(p.dismiss, total > 0 || temporary > 0)
                                .pending(busy),
                            cx,
                        )
                        .child("清空全部历史"),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_count_fields_keep_their_own_drafts_and_limits() {
        let mut s = Settings::default();
        s.open_history(None);
        s.input = Field::new("7654");
        s.secondary = Field::new("87");
        assert!(s.focus_input(Kind::ImageCount));
        assert_eq!(s.active_input().buffer.value(), "87");
        assert!(matches!(
            s.count_change(true),
            Some(Op::Limit {
                image: true,
                keep: 87,
                ..
            })
        ));
        assert!(s.focus_input(Kind::TextCount));
        assert_eq!(s.active_input().buffer.value(), "7654");
        assert!(matches!(
            s.count_change(false),
            Some(Op::Limit {
                image: false,
                keep: 7654,
                ..
            })
        ));
        s.usage[0].limit = 1000;
        s.reset_count(false);
        assert!(s.input.buffer.value().is_empty());
        assert_eq!(s.secondary.buffer.value(), "87");
        s.usage[1].limit = 87;
        s.reset_count(true);
        assert_eq!(s.secondary.buffer.value(), "87");
        assert!(s.count_change(true).is_none());
    }

    #[test]
    fn apply_requires_a_valid_changed_and_committed_count() {
        let mut s = Settings::default();
        for invalid in ["", "0", "-2", "1.5", "10001", &s.usage[0].limit.to_string()] {
            s.input = Field::new(invalid);
            assert!(s.count_change(false).is_none());
        }
        for valid in ["1", "10000"] {
            s.input = Field::new(valid);
            assert!(s.count_change(false).is_some());
            s.input.buffer.marked = Some(0..valid.len());
            assert!(s.count_change(false).is_none());
        }
    }
}
