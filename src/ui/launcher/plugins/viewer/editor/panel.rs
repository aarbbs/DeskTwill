use super::*;

const TOOLS: f32 = 240.;
const GAP: f32 = 12.;
const STATUS: f32 = 42.;

fn rect(x: f32, y: f32, w: f32, h: f32) -> Div {
    div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(w.max(0.)))
        .h(px(h.max(0.)))
}

fn track(bounds: Track) -> impl IntoElement {
    gpui::canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {})
        .absolute()
        .left_0()
        .top_0()
        .size_full()
}

fn crop_overlay(e: &Editor, k: f32) -> Div {
    let (w, h) = e.history.now.size();
    let (w, h) = (w as f32 * k, h as f32 * k);
    let r = e.history.now.crop;
    let (x, y, cw, ch) = (
        r.x as f32 * k,
        r.y as f32 * k,
        r.w as f32 * k,
        r.h as f32 * k,
    );
    let mut overlay = div().absolute().top_0().left_0().size_full();
    for mask in [
        rect(0., 0., w, y),
        rect(0., y + ch, w, h - y - ch),
        rect(0., y, x, ch),
        rect(x + cw, y, w - x - cw, ch),
    ] {
        overlay = overlay.child(mask.bg(rgba(0x05090db0)));
    }
    let mut outline = rect(x, y, cw, ch).border_1().border_color(rgb(0xffffff));
    if matches!(e.drag, Some((_, Drag::Crop(_)))) && cw.min(ch) > 30. {
        for i in [1., 2.] {
            outline = outline
                .child(rect(cw * i / 3., 0., 1., ch).bg(rgba(0xffffff88)))
                .child(rect(0., ch * i / 3., cw, 1.).bg(rgba(0xffffff88)));
        }
    }
    for (left, top) in [
        (0., 0.),
        (cw, 0.),
        (0., ch),
        (cw, ch),
        (cw * 0.5, 0.),
        (cw * 0.5, ch),
        (0., ch * 0.5),
        (cw, ch * 0.5),
    ] {
        outline = outline.child(
            rect(left - 5., top - 5., 9., 9.)
                .rounded(px(2.))
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(rgba(0x12202d88)),
        );
    }
    overlay.child(outline)
}

impl Launcher {
    pub(in crate::ui::launcher::plugins::viewer) fn edit_panel(
        &self,
        size: gpui::Size<Pixels>,
        cx: &Context<Self>,
    ) -> Div {
        let e = self.viewer.editor.as_ref().unwrap();
        let edits = e.history.now;
        let p = palette(cx);
        let action = |id: &'static str, label: &'static str, op: Action, glyph, show: bool| {
            let style = p.available(
                if op == Action::Save {
                    p.primary
                } else {
                    p.quiet
                },
                !self.busy && e.can(op),
            );
            div()
                .id(id)
                .aria_label(label)
                .action_button(
                    style,
                    2,
                    cx.listener(move |app, _, w, cx| app.edit_action(op, w, cx)),
                )
                .flex_none()
                .h(px(32.))
                .min_w(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .rounded(px(CONTROL_RADIUS))
                .text_size(px(13.))
                .when_some(glyph, |s, g| s.child(icon(g, 16., style.fg)))
                .when_else(show, |s| s.px(px(9.)).child(label), |s| s.help_tip(label))
        };
        let header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .h(px(REGULAR))
            .child(action(
                "edit-back",
                "返回查看器  Esc",
                Action::Back,
                Some(Icon::Back),
                false,
            ))
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("编辑图片"),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.))
                    .text_color(rgb(p.muted))
                    .child(
                        self.viewer
                            .path
                            .as_ref()
                            .and_then(|f| f.file_name())
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned(),
                    ),
            )
            .child(action(
                "edit-undo",
                "撤销  Ctrl+Z",
                Action::Undo,
                Some(Icon::Undo),
                false,
            ))
            .child(action(
                "edit-redo",
                "重做  Ctrl+Y",
                Action::Redo,
                Some(Icon::Redo),
                false,
            ))
            .child(action(
                "edit-reset",
                "重置",
                Action::Reset,
                Some(Icon::Refresh),
                true,
            ))
            .child(div().w(px(1.)).h(px(18.)).bg(rgb(p.line)).mx(px(3.)))
            .child(action("edit-cancel", "取消", Action::Back, None, true))
            .child(
                action(
                    "edit-save",
                    "保存副本",
                    Action::Save,
                    Some(Icon::Save),
                    true,
                )
                .aria_keyshortcuts("Control+S")
                .help_tip("另存为 PNG，不覆盖已有文件  Ctrl+S"),
            );

        let row = || div().flex_none().flex().items_center().justify_between();
        let heading = |name: &'static str, glyph| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(7.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(icon(glyph, 16., p.accent))
                .child(name)
        };
        let compact = size.height < px(474.);
        let mut tools = div()
            .id("edit-tools")
            .flex_none()
            .w(px(TOOLS))
            .rounded(px(PANEL_RADIUS))
            .bg(rgb(p.panel))
            .px(px(14.))
            .py(px(if compact { 7. } else { 14. }))
            .flex()
            .flex_col()
            .gap(px(if compact { 4. } else { 8. }))
            .overflow_y_scroll()
            .child(heading("裁剪与旋转", Icon::Crop))
            .child(
                row()
                    .child(action(
                        "edit-original-size",
                        "全图",
                        Action::Crop(None),
                        None,
                        true,
                    ))
                    .child(action(
                        "edit-square",
                        "1:1",
                        Action::Crop(Some((1, 1))),
                        None,
                        true,
                    ))
                    .child(action(
                        "edit-4-3",
                        "4:3",
                        Action::Crop(Some((4, 3))),
                        None,
                        true,
                    ))
                    .child(action(
                        "edit-16-9",
                        "16:9",
                        Action::Crop(Some((16, 9))),
                        None,
                        true,
                    )),
            )
            .child(
                row()
                    .child(
                        action(
                            "edit-rotate",
                            "旋转",
                            Action::Rotate,
                            Some(Icon::Rotate),
                            true,
                        )
                        .help_tip("顺时针旋转 90°  R"),
                    )
                    .child(action(
                        "edit-horizontal",
                        "水平翻转",
                        Action::Flip(false),
                        None,
                        true,
                    ))
                    .child(action(
                        "edit-vertical",
                        "垂直翻转",
                        Action::Flip(true),
                        None,
                        true,
                    )),
            )
            .child(div().flex_none().my(px(3.)).h(px(1.)).bg(rgb(p.line)))
            .child(heading("光线与色彩", Icon::Tune))
            .child(
                row()
                    .child(action(
                        "edit-normal",
                        "原色",
                        Action::Filter([0; 3]),
                        None,
                        true,
                    ))
                    .child(action(
                        "edit-vivid",
                        "鲜明",
                        Action::Filter([3, 12, 30]),
                        None,
                        true,
                    ))
                    .child(action(
                        "edit-mono",
                        "黑白",
                        Action::Filter([0, 0, -100]),
                        None,
                        true,
                    ))
                    .child(action(
                        "edit-soft",
                        "柔和",
                        Action::Filter([5, -15, -12]),
                        None,
                        true,
                    )),
            );
        for (i, (label, dec, inc)) in [
            ("亮度", "降低亮度", "提高亮度"),
            ("对比度", "降低对比度", "提高对比度"),
            ("饱和度", "降低饱和度", "提高饱和度"),
        ]
        .into_iter()
        .enumerate()
        {
            let value = edits.levels[i];
            let percent = (value as f32 + 100.) / 200.;
            let width = TOOLS - 2. * 14. - 2. * 32. - 2. * 6. - if compact { 76. } else { 0. };
            let x = percent * width;
            let bar = div()
                .id(("edit-slider", i))
                .relative()
                .cursor_pointer()
                .flex_none()
                .w(px(width))
                .h(px(28.))
                .aria_label(label)
                .child(track(e.sliders[i].clone()))
                .child(rect(0., 12., width, 4.).rounded_full().bg(rgb(p.line)))
                .child(
                    rect(x.min(width / 2.), 12., (x - width / 2.).abs(), 4.)
                        .rounded_full()
                        .bg(rgb(p.accent)),
                )
                .child(
                    rect(x - 7., 7., 14., 14.)
                        .rounded_full()
                        .bg(rgb(p.accent))
                        .border_2()
                        .border_color(rgb(p.panel)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |app, ev: &MouseDownEvent, w, cx| {
                        if !app.busy
                            && app.prompt.is_none()
                            && let Some(e) = &mut app.viewer.editor
                        {
                            w.focus(&app.focus, cx);
                            app.viewer.notice = None;
                            e.drag = Some((e.history.now, Drag::Slider(i)));
                            app.edit_motion(ev.position, false, cx);
                        }
                    }),
                );
            let levels = row()
                .child(action(
                    dec,
                    dec,
                    Action::Level(i, -5),
                    Some(Icon::Minus),
                    false,
                ))
                .child(bar)
                .child(action(
                    inc,
                    inc,
                    Action::Level(i, 5),
                    Some(Icon::Plus),
                    false,
                ));
            let number = div().text_color(rgb(p.muted)).child(value.to_string());
            tools = tools.child(if compact {
                row()
                    .text_size(px(12.))
                    .child(div().w(px(38.)).child(label))
                    .child(levels.w(px(136.)))
                    .child(number.w(px(32.)).text_right())
            } else {
                div()
                    .flex()
                    .flex_none()
                    .flex_col()
                    .text_size(px(13.))
                    .child(row().px(px(4.)).child(label).child(number))
                    .child(levels)
            });
        }
        let width = f32::from(size.width) - PAGE_INSET * 2. - TOOLS - GAP;
        let height = f32::from(size.height) - EDGE * 2. - REGULAR - 14. - STATUS;
        let (w, h) = edits.size();
        let k = ((width - 40.) / w as f32).min((height - 40.) / h as f32);
        let image = e
            .rendered
            .as_ref()
            .map(|(_, image)| image)
            .unwrap_or(&self.viewer.picture.as_ref().unwrap().image);
        let photo = div()
            .id("edit-photo")
            .relative()
            .cursor_crosshair()
            .flex_none()
            .w(px(w as f32 * k))
            .h(px(h as f32 * k))
            .child(track(e.photo.clone()))
            .child(
                img(image.clone())
                    .size_full()
                    .object_fit(gpui::ObjectFit::Fill),
            )
            .child(crop_overlay(e, k))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|app, ev: &MouseDownEvent, w, cx| {
                    if !app.busy
                        && app.prompt.is_none()
                        && let Some(e) = &mut app.viewer.editor
                    {
                        app.viewer.notice = None;
                        w.focus(&app.focus, cx);
                        e.begin_crop(ev.position);
                        cx.notify();
                    }
                }),
            );
        let mut stage = div()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(p.stage))
            .child(photo);
        let warning = self.viewer.notice.clone().or_else(|| {
            (!edits.within_limits())
                .then(|| "请将 PNG 选区缩至单边 65535 像素、总计 7.68 亿像素以内。".into())
        });
        if let Some(msg) = warning {
            stage = stage.child(
                div()
                    .absolute()
                    .left(px(10.))
                    .top(px(8.))
                    .right(px(10.))
                    .p(px(8.))
                    .bg(rgb(p.panel))
                    .rounded(px(CONTROL_RADIUS))
                    .text_size(px(13.))
                    .text_color(rgb(p.warning))
                    .child(msg),
            );
        }
        let status = row()
            .flex_none()
            .px(px(14.))
            .h(px(STATUS))
            .text_color(rgb(p.muted))
            .text_size(px(12.))
            .child(if e.job.is_some() {
                "正在更新预览…"
            } else {
                "拖动边框裁剪，拖动选区移动"
            })
            .child(format!("{} × {} px  ·  PNG", edits.crop.w, edits.crop.h));
        let left = div()
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .rounded(px(PANEL_RADIUS))
            .overflow_hidden()
            .bg(rgb(p.panel))
            .child(stage)
            .child(status);
        let release =
            |app: &mut Launcher, ev: &MouseUpEvent, _: &mut Window, cx: &mut Context<Launcher>| {
                app.edit_motion(ev.position, true, cx);
            };
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .px(px(PAGE_INSET))
            .py(px(EDGE))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(header)
            .child(
                div()
                    .flex()
                    .gap(px(GAP))
                    .flex_1()
                    .min_h_0()
                    .child(left)
                    .child(tools),
            )
            .on_mouse_move(cx.listener(|app, ev: &MouseMoveEvent, _, cx| {
                app.edit_motion(ev.position, !ev.dragging(), cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(release))
    }
}
