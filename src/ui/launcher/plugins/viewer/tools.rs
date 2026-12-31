//! The main page only holds conversion options. Browsing lives in the picture process.
use super::*;
use crate::viewer::edit::{Edits, Format};

#[derive(Default)]
pub(super) struct Conversion {
    source: Option<PathBuf>,
    pub(super) format: Format,
}
impl Conversion {
    pub(super) fn ready(&self) -> bool {
        self.source
            .as_ref()
            .is_some_and(|p| !self.format.matches(p))
    }
}

impl Launcher {
    pub(super) fn select_conversion(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !IMAGES.accepts(&path) {
            self.viewer.notice = Some("请为格式转换选择支持的图片文件。".into());
        } else {
            self.viewer.conversion.source = Some(path);
            self.viewer.notice = None;
        }
        cx.notify();
    }

    pub(super) fn convert_picture(&mut self, w: &Window, cx: &mut Context<Self>) {
        let conversion = &self.viewer.conversion;
        let Some(path) = conversion.source.clone() else {
            return;
        };
        let format = conversion.format;
        let owner = native::hwnd(w);
        self.busy = true;
        self.viewer.notice = Some(format!("请选择 {} 副本的保存位置…", format.name()));
        cx.spawn(async move |this, cx| {
            let result = match IMAGES.pick(owner, Some((path.clone(), format))).await {
                Ok(Some(dest)) => {
                    let _ = this.update(cx, |app, cx| {
                        app.viewer.notice = Some(format!("正在转换为 {}…", format.name()));
                        cx.notify();
                    });
                    cx.background_executor()
                        .spawn(async move {
                            let pic = Decoder::default().load(&path, None)?;
                            Edits::new(&pic).save_as(&pic, &dest, format)?;
                            Ok(Some(dest))
                        })
                        .await
                }
                other => other,
            };
            let _ = this.update(cx, |app, cx| {
                app.busy = false;
                app.viewer.notice = match result {
                    Ok(Some(path)) => Some(format!(
                        "已保存 {} 副本 · {}",
                        format.name(),
                        path.display()
                    )),
                    Err(e) => Some(format!("转换未完成，原图已保留。{e}")),
                    Ok(None) => None,
                };
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn tool_button(
        &self,
        cx: &Context<Self>,
        action: Op,
        id: &'static str,
        label: &'static str,
        glyph: Option<Icon>,
        style: crate::ui::theme::Button,
    ) -> gpui::Stateful<Div> {
        let style = palette(cx).available(style, self.viewer.can(action, self.busy));
        div()
            .id(id)
            .aria_label(label)
            .action_button(
                style,
                2,
                cx.listener(move |app, _, w, cx| app.viewer_action(action, w, cx)),
            )
            .flex_none()
            .h(px(32.))
            .px(px(12.))
            .rounded(px(CONTROL_RADIUS))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .text_size(px(13.))
            .when_some(glyph, |s, g| s.child(icon(g, 16., style.fg)))
            .child(label)
    }

    pub(super) fn defaults_guide(&self, cx: &Context<Self>) -> Div {
        let p = palette(cx);

        div()
            .h(px(64.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(14.))
            .rounded(px(PANEL_RADIUS))
            .bg(rgb(p.blue.1))
            .child(icon(Icon::Picture, 21., p.blue.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("用 DeskTwill 打开所有支持的图片格式"),
                    )
                    .child(
                        div()
                            .text_color(rgb(p.muted))
                            .text_size(px(12.))
                            .child("在 Windows「默认应用」中为每种格式选择 DeskTwill。"),
                    ),
            )
            .child(self.tool_button(
                cx,
                Op::SkipDefaults,
                "viewer-skip-defaults",
                "暂不设置",
                None,
                p.quiet,
            ))
            .child(self.tool_button(
                cx,
                Op::Defaults,
                "viewer-defaults",
                "去设置",
                Some(Icon::Settings),
                p.primary,
            ))
    }

    pub(super) fn image_tools(
        &self,
        plugin: &'static Plugin,
        size: gpui::Size<gpui::Pixels>,
        cx: &Context<Self>,
    ) -> Div {
        let p = palette(cx);
        let guide = !self.prefs.viewer_defaults_seen;
        let header = div()
            .flex()
            .gap(px(8.))
            .when(!guide, |s| {
                s.child(self.tool_button(
                    cx,
                    Op::Defaults,
                    "viewer-defaults",
                    "设置默认应用",
                    Some(Icon::Settings),
                    p.quiet,
                ))
            })
            .child(
                self.tool_button(
                    cx,
                    Op::Open,
                    "viewer-open",
                    "打开图片",
                    Some(Icon::Folder),
                    p.primary,
                )
                .aria_keyshortcuts("Control+O"),
            );
        let panel = || {
            div()
                .flex_none()
                .rounded(px(PANEL_RADIUS))
                .bg(rgb(p.panel))
                .px(px(18.))
                .py(px(16.))
                .flex()
                .gap(px(14.))
        };
        let heading = |name: &'static str, glyph, color: (u32, u32)| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(36.))
                        .rounded(px(8.))
                        .bg(rgb(color.1))
                        .child(icon(glyph, 20., color.0)),
                )
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(px(16.))
                        .child(name),
                )
        };
        let running = self.pictures.running();
        let view = panel()
            .items_center()
            .child(heading("看图与编辑", Icon::Picture, p.blue))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_size(px(13.))
                    .text_color(rgb(p.muted))
                    .child(if running {
                        "切换工具时，当前图片和编辑进度会保留。"
                    } else {
                        "拖入图片，在独立窗口浏览、裁剪和调色。"
                    }),
            )
            .child(self.tool_button(
                cx,
                Op::Window,
                "picture-window",
                if running {
                    "返回看图窗口"
                } else {
                    "打开看图窗口"
                },
                Some(Icon::Next),
                p.secondary,
            ))
            .id("picture-drop")
            .on_drop(cx.listener(|app, files: &ExternalPaths, _, cx| {
                if !app.busy && app.prompt.is_none() {
                    if let [path] = files.paths() {
                        app.queue_image(path.clone(), cx);
                    } else {
                        app.viewer.notice = Some("请一次拖入一张图片。".into());
                        cx.notify();
                    }
                }
            }));
        let c = &self.viewer.conversion;
        let source = c.source.as_ref().map(|s| s.to_string_lossy().into_owned());
        let format = c.format;
        let row = || div().flex().flex_none().items_center().gap(px(12.));
        let info = if c.source.is_some() && !c.ready() {
            "当前文件已是此格式，请选择其他格式。"
        } else {
            match format {
                Format::Png => "无损，保留透明度。支持单边 65535 像素、总计 7.68 亿像素。",
                Format::Jpeg => "质量 92，透明区域填白。单边最多 16384 像素，总计 6400 万像素。",
                Format::Webp => "无损，保留透明度。单边最多 16383 像素，总计 6400 万像素。",
                Format::Bmp => "未压缩，文件较大。单边最多 16384 像素，总计 6400 万像素。",
            }
        };
        let conversion = panel()
            .flex_col()
            .child(
                row()
                    .child(heading("图片格式转换", Icon::Refresh, p.indigo))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(13.))
                            .text_color(rgb(p.muted))
                            .child("只转换静态画面，另存副本，不保留原始元数据。"),
                    ),
            )
            .child(
                row()
                    .child(div().child("源图片").w(px(60.)))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .rounded(px(6.))
                            .px(px(12.))
                            .py(px(8.))
                            .bg(rgb(p.base))
                            .text_size(px(13.))
                            .truncate()
                            .text_color(rgb(if source.is_some() { p.text } else { p.muted }))
                            .child(clipped_text(
                                "conversion-source",
                                source.unwrap_or_else(|| "拖入一张图片，或从本机选择".into()),
                            )),
                    )
                    .child(self.tool_button(
                        cx,
                        Op::Select,
                        "conversion-select",
                        "选择图片",
                        Some(Icon::Folder),
                        p.secondary,
                    )),
            )
            .child(
                row()
                    .child(div().child("输出格式").w(px(60.)))
                    .child(div().flex().gap(px(4.)).children(Format::ALL.map(|f| {
                        self.tool_button(
                            cx,
                            Op::Output(f),
                            f.extension(),
                            f.name(),
                            None,
                            if f == format { p.selected } else { p.segment },
                        )
                        .aria_toggled((f == format).into())
                        .when(f == format, |s| {
                            s.bg(rgb(p.blue.1)).text_color(rgb(p.blue.0))
                        })
                    })))
                    .child(div().flex_1())
                    .child(self.tool_button(
                        cx,
                        Op::Convert,
                        "conversion-save",
                        "转换并保存",
                        Some(Icon::Save),
                        p.primary,
                    )),
            )
            .child(
                div()
                    .ml(px(72.))
                    .text_size(px(12.))
                    .text_color(rgb(p.muted))
                    .child(info),
            )
            .id("conversion-drop")
            .on_drop(cx.listener(|app, files: &ExternalPaths, _, cx| {
                if !app.busy && app.prompt.is_none() {
                    if let [path] = files.paths() {
                        app.select_conversion(path.clone(), cx);
                    } else {
                        app.viewer.notice = Some("请一次拖入一张图片。".into());
                        cx.notify();
                    }
                }
            }));
        let content = div()
            .id("image-tools-list")
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(if size.height < px(500.) { 10. } else { 14. }))
            .overflow_y_scroll()
            .when(guide, |s| s.child(self.defaults_guide(cx)))
            .when_some(self.viewer.notice.clone(), |s, msg| {
                s.child(
                    div()
                        .flex_none()
                        .text_size(px(13.))
                        .text_color(rgb(p.accent))
                        .child(msg),
                )
            })
            .child(view)
            .child(conversion);
        self.plugin_frame(plugin, header, cx).child(content)
    }
}
