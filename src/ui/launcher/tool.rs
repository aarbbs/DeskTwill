use super::{super::text_field::Field, packages::Manifest, *};
use crate::{clipboard, store::Clip};

#[derive(Default)]
pub(super) struct Tool {
    pub input: Field,
    plugin: Option<Manifest>,
    pub(super) return_to: Section,
    result: Option<String>,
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
            self.library.tool = Tool {
                plugin: Some(plugin),
                return_to: origin,
                ..Default::default()
            };
            self.library.notice = None;
            cx.notify();
        }
    }

    fn run_tool(&mut self, cx: &mut Context<Self>) {
        let tool = &self.library.tool;
        if tool.task.is_some() || self.library.composing() {
            return;
        }
        let Some(plugin) = tool.plugin.clone() else {
            return;
        };
        let input = tool.input.buffer.value().to_owned();
        if input.is_empty() {
            self.library.notice = Some(("请先输入要处理的文本", false));
            return;
        }
        let Ok(bytes) = self
            .library
            .database()
            .and_then(|db| db.module(&plugin.id, &plugin.version.to_string()))
        else {
            self.library.notice = Some(("无法读取插件，请返回市场检查安装状态", true));
            return;
        };
        self.library.notice = Some(("正在处理…", false));
        self.library.tool.result = None;
        // Editing or leaving drops this task so stale output cannot reach another tool.
        self.library.tool.task = Some(cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { plugin.run(&bytes, &input) })
                .await;
            let _ = view.update(cx, |this, cx| {
                this.library.tool.task = None;
                match result {
                    Ok(text) => {
                        this.library.tool.result = Some(text);
                        this.library.notice = Some(("处理完成", false));
                    }
                    Err(_) => {
                        this.library.notice = Some(("插件运行失败或超出限制，原文已保留", true))
                    }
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
                .tab_index(2)
                .button(style)
                .h(px(32.))
                .px(px(14.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .focus_visible(|s| s.border_2().border_color(rgb(p.accent)))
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
            .unwrap_or(("仅处理本页输入的文本，最多 16 KiB。离开插件后清空。", false));
        let result = tool.result.as_deref();
        let can_copy = result.is_some_and(|s| !s.is_empty());
        let bar = || {
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(10.))
                .h(px(36.))
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .px(px(22.))
            .pt(px(10.))
            .pb(px(18.))
            .gap(px(12.))
            .child(
                bar()
                    .child(
                        div()
                            .text_size(px(21.))
                            .font_weight(FontWeight::BOLD)
                            .child(plugin.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(p.muted))
                            .child(format!("v{}", plugin.version)),
                    )
                    .child(div().flex_1())
                    .child(
                        button(
                            "plugin-back",
                            match tool.return_to {
                                Section::Tools => "返回全部工具",
                                Section::Market => "返回市场",
                                _ => "返回首页",
                            },
                            p.quiet,
                        )
                        .on_click(
                            cx.listener(|this, _, w, cx| {
                                this.library_command(Command::Back, w, cx)
                            }),
                        ),
                    ),
            )
            .child(
                bar()
                    .child(heading("原文"))
                    .child(
                        button("plugin-clear", "清空", p.quiet).on_click(cx.listener(
                            |this, _, w, cx| {
                                if !this.library.composing() {
                                    this.library.tool.input = Field::default();
                                    this.library.tool.edited();
                                    this.library.notice = None;
                                    w.focus(&this.focus, cx);
                                    w.notify_text_input_changed(&this.focus);
                                    cx.notify();
                                }
                            },
                        )),
                    )
                    .child(
                        button(
                            "plugin-run",
                            if tool.task.is_some() {
                                "处理中…"
                            } else {
                                "运行"
                            },
                            p.primary,
                        )
                        .on_click(cx.listener(|this, _, w, cx| {
                            w.focus(&this.focus, cx);
                            this.run_tool(cx);
                            cx.notify();
                        })),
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
                    .child(match result {
                        None => "运行后在这里查看结果".to_owned(),
                        Some("") => "结果为空".to_owned(),
                        Some(text) => text.to_owned(),
                    }),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(if error { p.error } else { p.muted }))
                    .child(status),
            )
    }
}
