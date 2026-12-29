use super::*;
use crate::annotation::{BLOCKS, FONT_SIZES, MosaicMode, PALETTE, STROKES};

const CROP_WIDTH: f32 = 96.;

// Shared by the shortcut guide, key router and annotation bar.
pub(in crate::ui) const TOOLS: [(Tool, Icon, &str, &str, &str); 6] = [
    (
        Tool::Select,
        Icon::Select,
        "调整选区",
        "V",
        "调整选区 · 移动或缩放　V",
    ),
    (
        Tool::Rectangle,
        Icon::Box,
        "矩形",
        "R",
        "矩形 · 拖动绘制　R",
    ),
    (
        Tool::Arrow,
        Icon::Arrow,
        "箭头",
        "A",
        "箭头 · 从起点拖向目标　A",
    ),
    (
        Tool::Text,
        Icon::Text,
        "文字",
        "T",
        "文字 · 单击输入，Enter 换行　T",
    ),
    (
        Tool::Pen,
        Icon::Brush,
        "画笔",
        "P",
        "画笔 · 按住左键书写　P",
    ),
    (
        Tool::Mosaic,
        Icon::Mosaic,
        "马赛克",
        "M",
        "马赛克 · 拖动覆盖局部　M",
    ),
];

#[derive(Copy, Clone)]
enum Control {
    Choose(Tool),
    Crop,
    Mosaic(MosaicMode),
    Color(u32),
    Size(i32),
    History(bool),
    Finish,
    Output(Action),
}

pub(super) struct Bar {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub label_x: f32,
    pub label_y: f32,
    compact: bool,
    above: bool,
}

impl Bar {
    pub(super) fn occupied(&self, options: bool) -> (f32, f32) {
        let inset = if !options {
            0.
        } else if self.compact {
            86.
        } else {
            50.
        };
        if self.above {
            (self.y - inset, self.y + self.height)
        } else {
            (self.y, self.y + self.height + inset)
        }
    }
    pub(super) fn place(
        scene: &Scene,
        m: Mapping,
        r: Rect,
        anchor: Point,
        flip: bool,
        mode: Mode,
    ) -> Self {
        let monitor = scene
            .monitors
            .iter()
            .filter_map(|d| {
                let a = r.intersection(*d)?;
                Some((
                    *d,
                    (d.contains(anchor), a.width() as i64 * a.height() as i64),
                ))
            })
            .max_by_key(|(_, key)| *key)
            .map(|(d, _)| d)
            .unwrap_or_else(|| scene.monitor(anchor));
        let (left, right, top, bottom) = (
            m.x(monitor.x) + 8.,
            m.x(monitor.right) - 8.,
            m.y(monitor.y) + 8.,
            m.y(monitor.bottom) - 8.,
        );
        let full = 478. + if mode == Mode::Shot { CROP_WIDTH } else { 0. };
        let compact = right - left < full;
        let (width, height, options) = if compact {
            (246., 86., 88.)
        } else {
            (full, 48., 50.)
        };
        let x = (m.x(r.right) - width).clamp(left, (right - width).max(left));
        let below = m.y(r.bottom) + 10.;
        let over = m.y(r.y) - 10. - height;
        let above = (below + height + options > bottom
            && (over - options >= top || (m.y(r.y) - top) > (bottom - m.y(r.bottom))))
            ^ flip;
        // Reserve the options row even before a tool is selected to avoid shifting hit targets.
        let y = if above {
            over.max(top + options).min(bottom - height)
        } else {
            below.min(bottom - height - options).max(top)
        };
        let label_x = m.x(r.x).clamp(left, (right - 148.).max(left));
        let mut label_y = m.y(r.y) - 36.;
        if label_y < top || (label_y + 28. >= y && label_y <= y + height && label_x + 148. > x) {
            label_y = (m.y(r.y) + 8.).max(top);
        }
        Self {
            x,
            y,
            width,
            height,
            compact,
            above,
            label_x,
            label_y: label_y.min(bottom - 28.),
        }
    }
}

fn panel(p: &Palette, cx: &Context<Overlay>) -> Div {
    div()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(p.panel))
        .rounded(px(13.))
        .shadow_md()
        .border_1()
        .border_color(rgb(p.line))
        .cursor_default()
        .occlude()
        .on_mouse_move(cx.listener(Overlay::motion))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
}
fn separator(p: &Palette) -> Div {
    div()
        .w(px(13.))
        .flex()
        .justify_center()
        .child(div().w(px(1.)).h(px(18.)).bg(rgb(p.line)))
}

impl Overlay {
    pub(super) fn tool_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.mode != Mode::Shot || self.product.is_some() {
            return;
        }
        let Some(r) = self.selection.chosen else {
            return;
        };
        if let Some(&(tool, ..)) = TOOLS
            .iter()
            .find(|(_, _, _, k, _)| k.eq_ignore_ascii_case(key))
            && (tool == Tool::Select || !self.snap.scene.covered(r))
        {
            self.operate(Control::Choose(tool), w, cx);
        }
    }

    fn operate(&mut self, c: Control, w: &mut Window, cx: &mut Context<Self>) {
        if !matches!(c, Control::Crop) {
            self.crop.cancel();
        }
        self.error = None;
        if self.editor.composing() && !matches!(c, Control::Output(Action::Cancel)) {
            self.error = Some("请先完成输入法选词".into());
            cx.notify();
            return;
        }
        match c {
            Control::Crop => return self.smart_crop(false, cx),
            Control::Choose(t) => {
                self.editor.finish();
                self.editor.tool = if self.editor.tool == t {
                    Tool::Select
                } else {
                    t
                };
            }
            Control::History(redo) => self.editor.history(redo),
            Control::Finish => self.editor.finish(),
            Control::Mosaic(mode) => self.editor.settings.mosaic = mode,
            Control::Color(color) if self.editor.tool == Tool::Mosaic => {
                self.editor.settings.solid_color = color;
            }
            Control::Color(color) => self.editor.settings.color = color,
            Control::Size(v) => match self.editor.tool {
                Tool::Text => self.editor.settings.font = v,
                Tool::Mosaic => self.editor.settings.block = v,
                _ => self.editor.settings.width = v,
            },
            Control::Output(action) => {
                self.command(action, w, cx);
                return;
            }
        }
        self.editor.update_style(w.scale_factor());
        w.focus(&self.focus, cx);
        cx.notify();
    }

    pub(super) fn toolbar(&self, bar: &Bar, blocked: bool, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let button =
            |control: Control, glyph: Icon, tip: &'static str, enabled: bool, active: bool| {
                let primary = matches!(control, Control::Output(Action::Copy));
                let enabled = enabled
                    && (matches!(control, Control::Output(Action::Cancel))
                        || !self.busy && !self.editor.composing());
                let style = if !enabled {
                    if primary {
                        p.disabled
                    } else {
                        p.disabled.unfilled()
                    }
                } else if primary {
                    p.primary
                } else if active {
                    p.selected
                } else if matches!(control, Control::Output(Action::Cancel)) {
                    p.dismiss
                } else {
                    p.quiet
                };
                div()
                    .id(tip)
                    .aria_label(tip)
                    .when(matches!(control, Control::Choose(_)), |s| {
                        s.aria_selected(active)
                    })
                    .w(px(match control {
                        Control::Output(Action::Copy) => 76.,
                        Control::Choose(_) | Control::Crop if bar.compact => 32.,
                        Control::Crop => CROP_WIDTH,
                        _ => 36.,
                    }))
                    .h(px(34.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .text_size(px(14.))
                    .button(style)
                    .when(active && enabled, |s| {
                        s.border_1().border_color(rgb(p.accent))
                    })
                    .when(
                        enabled && !primary && !matches!(control, Control::Output(Action::Cancel)),
                        |s| s.help_tip(tip),
                    )
                    .when(enabled, |s| {
                        s.on_click(cx.listener(move |this, _, w, cx| this.operate(control, w, cx)))
                    })
                    .child(icon(glyph, 18., style.fg))
                    .when(primary, |s| {
                        s.font_weight(FontWeight::SEMIBOLD).child("复制")
                    })
            };
        let mut tools = div().flex().items_center();
        for (tool, glyph, label, key, tip) in TOOLS {
            tools = tools.child(
                button(
                    Control::Choose(tool),
                    glyph,
                    tip,
                    !blocked || tool == Tool::Select,
                    self.editor.tool == tool,
                )
                .aria_label(label)
                .aria_keyshortcuts(key),
            );
            if tool == Tool::Select {
                let restore = self.crop.original.is_some();
                let (label, glyph, tip) = if restore {
                    ("恢复原框", Icon::Restore, "恢复智能裁剪前的选区　I")
                } else if self.crop.running() {
                    ("识别中…", Icon::Crop, "正在识别图片边界")
                } else {
                    ("智能裁剪", Icon::Crop, "智能裁剪 · 贴合图片边界　I")
                };
                tools = tools.child(
                    button(Control::Crop, glyph, tip, self.crop_enabled(), restore)
                        .aria_label(label)
                        .aria_keyshortcuts("I")
                        .when(!bar.compact, |s| s.child(label)),
                );
            }
        }
        let actions = div()
            .flex()
            .items_center()
            .child(button(
                Control::History(false),
                Icon::Undo,
                "撤销  Ctrl + Z",
                self.editor.can_history(false),
                false,
            ))
            .child(button(
                Control::History(true),
                Icon::Redo,
                "重做  Ctrl + Y",
                self.editor.can_history(true),
                false,
            ))
            .child(separator(p))
            .child(button(
                Control::Output(Action::Cancel),
                Icon::Close,
                "取消截图  Esc",
                true,
                false,
            ))
            .child(button(
                Control::Output(Action::Save),
                Icon::Save,
                "另存为 PNG  Ctrl + S",
                !blocked,
                false,
            ))
            .child(button(
                Control::Output(Action::Copy),
                Icon::Copy,
                "复制到剪贴板  Enter",
                !blocked,
                false,
            ));
        panel(p, cx)
            .absolute()
            .left(px(bar.x))
            .top(px(bar.y))
            .w(px(bar.width))
            .h(px(bar.height))
            .when(bar.compact, |s| s.flex_col().gap(px(4.)))
            .child(tools)
            .when(!bar.compact, |s| s.child(separator(p)))
            .child(actions)
    }

    fn mosaic_modes(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let mut modes = div().flex().items_center().gap(px(3.)).text_size(px(13.));
        for (mode, label, tip) in [
            (
                MosaicMode::Secure,
                "安全马赛克",
                "用随机色块完全覆盖，不取原图颜色",
            ),
            (MosaicMode::Solid, "纯色遮挡", "用所选颜色完全覆盖"),
            (
                MosaicMode::Classic,
                "普通马赛克",
                "使用原图平均色，敏感文字仍可能被推测",
            ),
        ] {
            let active = self.editor.settings.mosaic == mode;
            modes = modes.child(
                div()
                    .id(label)
                    .aria_label(label)
                    .aria_selected(active)
                    .h(px(28.))
                    .px(px(7.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .button(if active { p.selected } else { p.quiet })
                    .when(active, |s| s.font_weight(FontWeight::SEMIBOLD))
                    .child(label)
                    .aria_description(tip)
                    .when(mode != MosaicMode::Solid, |s| s.help_tip(tip))
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.operate(Control::Mosaic(mode), w, cx)
                    })),
            );
        }
        modes
    }

    fn colors(&self, current: u32, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let mut colors = div().flex().items_center();
        for (color, tip) in PALETTE.into_iter().zip([
            "珊瑚红",
            "琥珀橙",
            "翡翠绿",
            "湖蓝",
            "紫罗兰",
            "墨黑",
            "白色",
        ]) {
            colors =
                colors.child(
                    div()
                        .id(tip)
                        .aria_label(tip)
                        .aria_selected(color == current)
                        .size(px(26.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .button(p.quiet)
                        .when(color == current, |s| {
                            s.border_2().border_color(rgb(p.accent))
                        })
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.operate(Control::Color(color), w, cx)
                        }))
                        .child(
                            div()
                                .size(px(19.))
                                .rounded_full()
                                .bg(rgb(color))
                                .border_1()
                                .border_color(rgb(p.line))
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(color == current, |s| {
                                    s.child(icon(
                                        Icon::Check,
                                        14.,
                                        if matches!(color, 0xffffff | 0xff9b21 | 0x12a67b) {
                                            0x14182a
                                        } else {
                                            0xffffff
                                        },
                                    ))
                                }),
                        ),
                );
        }
        colors
    }

    fn sizes(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);
        let editor = &self.editor;
        let opts = editor.settings;
        let (title, values, current) = match editor.tool {
            Tool::Text => ("字号", FONT_SIZES.as_slice(), opts.font),
            Tool::Mosaic => ("色块大小", BLOCKS.as_slice(), opts.block),
            _ => ("线宽", STROKES.as_slice(), opts.width),
        };
        let mut sizes = div()
            .flex()
            .items_center()
            .gap(px(3.))
            .text_size(px(13.))
            .text_color(rgb(p.muted))
            .child(div().mr(px(5.)).child(title));
        for &v in values {
            sizes = sizes.child(
                div()
                    .id(("option", v as usize))
                    .aria_label(format!("{title} {v}"))
                    .aria_selected(v == current)
                    .w(px(30.))
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .button(if v == current { p.selected } else { p.quiet })
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.operate(Control::Size(v), w, cx)),
                    )
                    .when_else(
                        title == "线宽",
                        |s| {
                            s.child(
                                div()
                                    .size(px(v as f32 + 2.))
                                    .rounded_full()
                                    .bg(rgb(if v == current { p.selected.fg } else { p.text })),
                            )
                        },
                        |s| s.child(v.to_string()),
                    ),
            );
        }
        if editor.writing().is_some() {
            sizes = sizes.child(
                div()
                    .id("finish")
                    .h(px(26.))
                    .px(px(7.))
                    .flex()
                    .items_center()
                    .button(p.primary)
                    .rounded(px(6.))
                    .child("提交")
                    .aria_keyshortcuts("Control+Enter")
                    .on_click(cx.listener(|this, _, w, cx| this.operate(Control::Finish, w, cx))),
            );
        }
        sizes
    }

    pub(super) fn options(&self, bar: &Bar, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let editor = &self.editor;
        let opts = editor.settings;
        let mosaic = editor.tool == Tool::Mosaic;
        let (first, second) = if mosaic {
            let options = if opts.mosaic == MosaicMode::Solid {
                self.colors(opts.solid_color, cx)
            } else {
                self.sizes(cx)
            };
            (self.mosaic_modes(cx), options.w(px(198.)).justify_center())
        } else {
            (self.colors(opts.color, cx), self.sizes(cx))
        };
        let compact = bar.compact;
        let height = if compact { 80. } else { 44. };
        // Center style options below the annotation controls, excluding crop.
        let offset = if compact { 0. } else { CROP_WIDTH };
        let width = if mosaic || compact {
            bar.width - offset
        } else if editor.tool == Tool::Text {
            438.
        } else {
            360.
        };
        let y = if bar.above {
            bar.y - height - 6.
        } else {
            bar.y + bar.height + 6.
        };
        panel(p, cx)
            .absolute()
            .left(px(bar.x + (bar.width + offset - width) / 2.))
            .top(px(y))
            .h(px(height))
            .w(px(width))
            .when(compact, |s| s.flex_col().gap(px(6.)))
            .child(first)
            .when(!compact, |s| s.child(separator(p)))
            .child(second)
    }
}
