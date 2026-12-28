use super::{super::text_field::Field, packages::Manifest, *};
use crate::{clipboard, store::Clip};

#[derive(Default)]
pub(super) struct Tool {
    pub input: Field,
    plugin: Option<Manifest>,
    result: Option<String>,
    output_layout: super::super::text_field::FieldLayout,
    task: Option<Task<()>>,
}

impl Tool {
    pub(super) fn id(&self) -> Option<&str> {
        self.plugin.as_ref().map(|plugin| plugin.id.as_str())
    }

    pub(super) fn edited(&mut self) {
        self.input.reveal = true;
        self.task = None;
        self.result = None;
    }
}

impl Launcher {
    pub(super) fn open_tool(
        &mut self,
        plugin: Manifest,
        origin: Section,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.library.composing() || self.prompt.is_some() {
            return;
        }
        if self.library.tool.id() == Some(&plugin.id) {
            if self.settings.visible {
                self.leave_settings(w, cx);
            }
            return;
        }
        self.library_command(Command::Go(Section::Tool), w, cx);
        if self.library.section == Section::Tool {
            self.library.return_to = origin;
            self.library.tool = Tool {
                plugin: Some(plugin),
                ..Default::default()
            };
            self.library.notice = None;
            cx.notify();
        }
    }

    pub(super) fn run_tool(&mut self, cx: &mut Context<Self>) {
        let tool = &self.library.tool;
        if tool.task.is_some() || self.library.composing() {
            return;
        }
        let Some(plugin) = tool.plugin.clone() else {
            return;
        };
        let input = tool.input.buffer.value().to_owned();
        if input.is_empty() {
            return;
        }
        let Some(dir) = self.library.dir.clone() else {
            self.library.notice = Some(("本地数据不可用", true));
            return;
        };
        self.library.notice = Some(("正在处理…", false));
        self.library.tool.result = None;
        // Editing or leaving drops this task so stale output cannot reach another tool.
        self.library.tool.task = Some(cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let bytes = crate::store::Store::reader(&dir)
                        .and_then(|db| db.module(&plugin.id, &plugin.version.to_string()))
                        .map_err(|_| anyhow::anyhow!("无法读取插件，请返回市场检查安装状态"))?;
                    plugin.run(&bytes, &input)
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.library.tool.task = None;
                match result {
                    Ok(text) => {
                        this.library.tool.result = Some(text);
                        this.library.notice = Some(("处理完成", false));
                    }
                    Err(error) => this.library.notice = Some((packages::run_error(&error), true)),
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn tool_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let input = self.field(false, cx);
        let tool = &self.library.tool;
        let Some(plugin) = &tool.plugin else {
            return div();
        };
        let button = |id: &'static str, label: &'static str, style| {
            div()
                .id(id)
                .aria_label(label)
                .keyboard_button(style, 2)
                .h(px(COMPACT))
                .px(px(14.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .child(label)
        };
        let heading = |label: &'static str| {
            div()
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .child(label)
        };
        let (status, error) = self
            .library
            .notice
            .unwrap_or(("输入最多 64 KiB，输出最多 256 KiB。离开插件后清空。", false));
        let result = tool.result.as_deref();
        let truncated = result.is_some_and(|s| s.len() > 16 * 1024);
        let can_clear = !tool.input.buffer.value().is_empty() && !self.library.composing();
        let can_run = can_clear && tool.task.is_none();
        let can_copy = result.is_some_and(|s| !s.is_empty());
        let bar = || {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .h(px(REGULAR))
        };
        let number = self
            .market
            .duplicate_numbers()
            .get(plugin.id.as_str())
            .copied();
        self.plugin_frame(
            &navigation::display_name(&plugin.name, number),
            &plugin.version,
            div(),
            cx,
        )
        .child(
            bar()
                .child(heading("原文"))
                .child(
                    button("plugin-clear", "清空", p.available(p.quiet, can_clear)).when(
                        can_clear,
                        |s| {
                            s.on_click(cx.listener(|this, _, w, cx| {
                                if !this.library.composing() {
                                    this.library.tool.input = Field::default();
                                    this.library.tool.edited();
                                    this.library.notice = None;
                                    w.focus(&this.focus, cx);
                                    w.notify_text_input_changed(&this.focus);
                                    cx.notify();
                                }
                            }))
                        },
                    ),
                )
                .child(
                    button(
                        "plugin-run",
                        if tool.task.is_some() {
                            "处理中…"
                        } else {
                            "运行"
                        },
                        p.available(p.primary, can_run),
                    )
                    .aria_keyshortcuts("Control+Enter")
                    .when(tool.task.is_none(), |s| {
                        s.gap(px(8.)).child(compact_keycap("Ctrl+Enter", p))
                    })
                    .when(can_run, |s| {
                        s.on_click(cx.listener(|this, _, w, cx| {
                            w.focus(&this.focus, cx);
                            this.run_tool(cx);
                            cx.notify();
                        }))
                    }),
                ),
        )
        .child(div().flex_1().min_h_0().child(input))
        .child(
            bar().child(heading("结果")).child(
                button(
                    "plugin-copy",
                    "复制结果",
                    if can_copy { p.selected } else { p.disabled },
                )
                .when(can_copy, |s| {
                    s.on_click(cx.listener(|this, _, w, cx| {
                        if let Some(text) = this.library.tool.result.clone() {
                            this.library.notice = Some(
                                if clipboard::copy(native::hwnd(w), Clip::Text(text)).is_ok() {
                                    ("已复制结果", false)
                                } else {
                                    ("复制失败，请重试", true)
                                },
                            );
                            cx.notify();
                        }
                    }))
                }),
            ),
        )
        .child(
            div()
                .id("plugin-output")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .bg(rgb(p.panel))
                .border_1()
                .border_color(rgb(p.line))
                .rounded(px(10.))
                .p(px(14.))
                .text_color(rgb(if can_copy { p.text } else { p.muted }))
                .text_size(px(15.))
                .line_height(px(24.))
                .child(tool.output_layout.element(
                    match result {
                        None => "运行后在这里查看结果",
                        Some("") => "结果为空",
                        Some(text) => {
                            &text[..text.floor_char_boundary((16 * 1024).min(text.len()))]
                        }
                    },
                    None,
                )),
        )
        .child(
            div()
                .text_size(px(13.))
                .text_color(rgb(if error { p.error } else { p.muted }))
                .child(if truncated {
                    format!("{status} · 仅预览前 16 KiB，复制可获取全文")
                } else {
                    status.to_owned()
                }),
        )
    }
}
