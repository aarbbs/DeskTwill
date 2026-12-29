use super::*;

pub(in crate::ui) static CAPTURE: Plugin = Plugin {
    id: "capture",
    version: "1.0.0",
    title: "截图",
    description: "截取窗口或选区，支持滚动长图、录屏和提取文字。",
    change: None,
    icon: Icon::Capture,
    section: Section::Capture,
    enabled_by_default: true,
    render: |app, plugin, _, cx| {
        app.plugin_frame(plugin, div(), cx)
            .when_else(
                app.guide,
                |s| s.child(shortcut_guide(palette(cx))),
                |s| s.child(app.capture_button(cx)).child(app.modes(cx)),
            )
            .child(app.footer(cx))
    },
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
