use super::*;
use gpui::{Image, ImageFormat, img};
use std::sync::{Arc, OnceLock};

pub(in crate::ui) static CAPTURE: Plugin = Plugin {
    id: "capture",
    version: "1.1.0",
    title: "截图",
    description: "截取选区或全屏、滚动长图、录屏或提取文字。",
    change: Some(Change {
        published: "2027-01-01",
        summary: "新增全屏截图和 3、5、10 秒延时。截图页可直接切换双击复制与自动裁剪。",
    }),
    icon: Icon::Capture,
    section: Section::Capture,
    enabled_by_default: true,
    render: Launcher::capture_panel,
    home_label: None,
    pages: &[
        (Page::Capture, "截图与录屏", Icon::Capture),
        (Page::Keys, "快捷键", Icon::Keys),
    ],
    keys: 0..4,
    shortcut: None,
    consent: None,
    load: |_, _| Ok(()),
};

impl Launcher {
    fn capture_panel(
        &mut self,
        plugin: &'static Plugin,
        size: gpui::Size<gpui::Pixels>,
        cx: &mut Context<Self>,
    ) -> Div {
        let frame = self.plugin_frame(plugin, div(), cx);
        if self.guide {
            return frame
                .child(shortcut_guide(palette(cx)))
                .child(self.footer(cx));
        }
        let p = palette(cx);
        let width = f32::from(size.width) - PAGE_INSET * 2.;
        let height = f32::from(size.height);
        let compact = height < 470.;
        let roomy = height >= 630.;
        let controls = if compact {
            52.
        } else if roomy {
            76.
        } else {
            62.
        };
        let modes = if compact {
            70.
        } else {
            (height * 0.225).clamp(104., 182.)
        };
        let panel = div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .rounded(px(PANEL_RADIUS))
            .overflow_hidden()
            .child(self.shot_banner(width, compact, roomy, cx))
            .child(self.shot_options(controls, width, cx));

        frame
            .child(panel)
            .when(self.retry.is_none(), |f| {
                f.child(self.mode_cards(modes, compact, cx))
            })
            .child(self.footer(cx))
    }

    fn shot_banner(&self, width: f32, compact: bool, roomy: bool, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let resume = self.retry.is_some();
        let title = if resume {
            "重截原区域"
        } else {
            "开始截图"
        };
        let heading = if resume {
            "已保留选区"
        } else {
            "快速截图"
        };
        let description = match &self.retry {
            Some(retry) => format!(
                "{} × {} px  ·  保留原有标注",
                retry.area.width(),
                retry.area.height()
            ),
            None => "拖动框选区域，或单击选取窗口".to_owned(),
        };
        let keys = if self.shot_delay > 0 {
            "Enter"
        } else {
            self.key.label.as_deref().unwrap_or("Enter")
        };
        let height = if compact {
            38.
        } else if roomy {
            48.
        } else {
            42.
        };
        let pad = if width >= 920. { 36. } else { 24. };
        let secondary = |id: &'static str, label: &'static str, glyph| {
            div()
                .id(id)
                .aria_label(label)
                .keyboard_button(p.quiet.with_fill(p.panel), 2)
                .h(px(height))
                .px(px(16.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(p.line))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .font_weight(FontWeight::MEDIUM)
                .child(icon(glyph, 19., p.quiet.fg))
                .child(label)
        };
        let main = div()
            .id("capture")
            .aria_label(title)
            .aria_keyshortcuts(spoken_keys(keys))
            .action_button(
                p.primary,
                1,
                cx.listener(|this, _, w, cx| this.start_mode(CaptureStart::Area, w, cx)),
            )
            .h(px(height))
            .px(px(16.))
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(9.))
            .text_size(px(15.))
            .font_weight(FontWeight::SEMIBOLD)
            .child(icon(
                if resume { Icon::Refresh } else { Icon::Capture },
                20.,
                p.primary.fg,
            ))
            .child(title)
            .child(
                div()
                    .w(px(1.))
                    .h(px(16.))
                    .bg(rgb(p.primary.fg))
                    .opacity(0.32),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .font_family("Segoe UI")
                    .font_weight(FontWeight::MEDIUM)
                    .child(keys.replace(" + ", "+")),
            );
        let actions = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .mt(px(if compact {
                10.
            } else if roomy {
                26.
            } else {
                18.
            }))
            .child(main)
            .when_else(
                resume,
                |s| {
                    s.child(
                        secondary("reset", "放弃重截", Icon::Close)
                            .aria_keyshortcuts("Escape")
                            .on_click(cx.listener(|this, _, w, cx| this.clear_retry(w, cx))),
                    )
                },
                |s| {
                    s.child(
                        secondary("capture-screen", "全屏截图", Icon::Monitor)
                            .help_tip("选中截图时鼠标所在的显示器，可继续标注或调整范围")
                            .on_click(cx.listener(|this, _, w, cx| {
                                this.start_mode(CaptureStart::Screen, w, cx)
                            })),
                    )
                },
            );
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .rounded_t(px(PANEL_RADIUS - 1.))
            .bg(rgb(p.capture_bg))
            .flex()
            .flex_col()
            .justify_center()
            .pl(px(pad))
            .child(landscape(width, p))
            .child(
                div()
                    .text_size(px(if compact {
                        22.
                    } else if roomy {
                        32.
                    } else {
                        26.
                    }))
                    .line_height(px(if compact {
                        28.
                    } else if roomy {
                        44.
                    } else {
                        36.
                    }))
                    .text_color(rgb(p.text))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(heading),
            )
            .child(
                div()
                    .mt(px(if roomy { 8. } else { 4. }))
                    .text_color(rgb(p.quiet.fg))
                    .text_size(px(if roomy { 16. } else { 14. }))
                    .child(description),
            )
            .child(actions)
    }

    fn shot_options(&self, height: f32, width: f32, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let wide = width >= 920.;
        let mut delay = div()
            .flex()
            .items_center()
            .p(px(3.))
            .gap(px(2.))
            .bg(rgb(p.stage))
            .rounded(px(8.));
        for (seconds, label) in [(0, "立即"), (3, "3 秒"), (5, "5 秒"), (10, "10 秒")] {
            let selected = self.shot_delay == seconds;
            delay = delay.child(
                div()
                    .id(("capture-delay", seconds as usize))
                    .aria_label(if seconds == 0 {
                        "立即截图".to_owned()
                    } else {
                        format!("延时{label}截图")
                    })
                    .aria_selected(selected)
                    .keyboard_button(if selected { p.primary } else { p.segment }, 3)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(if wide { 60. } else { 48. }))
                    .h(px(28.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.shot_delay = seconds;
                        w.focus(&this.focus, cx);
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        let switch = |name: &'static str, on: bool, op, tip: &'static str| {
            div()
                .id(name)
                .aria_label(name)
                .aria_toggled(on.into())
                .group("switch")
                .help_tip(tip)
                .action_button(
                    p.quiet,
                    4,
                    cx.listener(move |this, _, _, cx| {
                        let result = this.setting(op, cx);
                        this.clear_message = None;
                        this.failed = result.is_err();
                        this.message = result.err().map(|err| err.to_string());
                        cx.notify();
                    }),
                )
                .flex()
                .items_center()
                .gap(px(10.))
                .h(px(38.))
                .px(px(8.))
                .rounded(px(CONTROL_RADIUS))
                .child(name)
                .child(prompts::toggle(on, p))
        };
        div()
            .flex()
            .flex_none()
            .h(px(height))
            .items_center()
            .gap(px(if wide { 14. } else { 8. }))
            .pl(px(if wide { 32. } else { 20. }))
            .pr(px(if wide { 24. } else { 12. }))
            .border_t_1()
            .border_color(rgb(p.line))
            .child(icon(Icon::Timer, 18., p.muted))
            .child("截图延时")
            .child(delay)
            .child(div().flex_1())
            .child(switch(
                "双击复制",
                self.prefs.capture.double,
                settings::Op::Double,
                "双击选区即可复制并结束截图",
            ))
            .child(switch(
                "自动裁剪",
                self.prefs.capture.auto_crop,
                settings::Op::AutoCrop,
                "框选后自动贴合图片边界，按 I 恢复原框",
            ))
    }

    fn mode_cards(&self, height: f32, compact: bool, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let roomy = height >= 140.;
        let mut row = div().flex_none().flex().gap(px(14.)).h(px(height));
        for (i, (mode, glyph, label, tip, (fg, bg))) in [
            (
                Mode::Scroll,
                Icon::Roll,
                "滚动长图",
                "自动或手动滚动拼接",
                p.blue,
            ),
            (
                Mode::Video,
                Icon::Film,
                "录屏",
                "录制选区并导出视频",
                (p.warning, p.warning_bg),
            ),
            (
                Mode::Ocr,
                Icon::Scan,
                "提取文字",
                "在本机识别选区文字",
                p.indigo,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let key = &self.prefs.keys[i + 1];
            let badge = div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(if roomy { 42. } else { 32. }))
                .rounded(px(9.))
                .bg(rgb(bg))
                .child(icon(glyph, if roomy { 24. } else { 20. }, fg));
            let name = || {
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.text))
                    .text_size(px(if roomy { 19. } else { 16. }))
                    .line_height(px(24.))
                    .child(label)
            };
            let inline = compact && key.len() <= 6;
            row = row.child(
                div()
                    .id(label)
                    .aria_label(label)
                    .aria_keyshortcuts(spoken_keys(key))
                    .action_button(
                        p.quiet.with_fill(p.panel),
                        5 + i as isize,
                        cx.listener(move |this, _, w, cx| {
                            this.start_mode(CaptureStart::Immediate(mode), w, cx)
                        }),
                    )
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .justify_center()
                    .gap(px(if roomy { 14. } else { 5. }))
                    .px(px(if roomy { 22. } else { 16. }))
                    .rounded(px(PANEL_RADIUS))
                    .border_1()
                    .border_color(rgb(p.line))
                    .focus_visible(|s| s.border_color(rgb(p.accent)).border_2())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(badge)
                            .when(inline, |r| r.child(name()))
                            .child(div().flex_1())
                            .child(compact_keycap(key, p)),
                    )
                    .when(!inline, |s| {
                        s.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(if roomy { 5. } else { 2. }))
                                .child(name())
                                .when(!compact, |r| {
                                    r.child(
                                        div()
                                            .text_size(px(if roomy { 14. } else { 13. }))
                                            .text_color(rgb(p.muted))
                                            .child(tip),
                                    )
                                }),
                        )
                    }),
            );
        }
        row
    }
}

fn landscape(width: f32, p: &Palette) -> impl IntoElement {
    static SCENE: OnceLock<Arc<Image>> = OnceLock::new();
    let image = SCENE.get_or_init(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            include_bytes!("../../../../assets/capture.svg").to_vec(),
        ))
    });
    // Constrain both axes so the selection handles stay square on a short or tall window.
    let max_width = (width * 0.72).min(width - 300.);
    div()
        .absolute()
        .right_0()
        .bottom_0()
        .h_full()
        .max_h(px(max_width / 2.))
        .max_w(px(max_width))
        .aspect_ratio(2.)
        .child(
            img(image.clone())
                .size_full()
                .rounded_tr(px(PANEL_RADIUS - 1.))
                .opacity(if p.base == crate::ui::theme::DARK.base {
                    0.72
                } else {
                    1.
                }),
        )
}
