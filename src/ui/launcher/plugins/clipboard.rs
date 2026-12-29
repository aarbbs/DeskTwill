use super::*;

pub(in crate::ui::launcher) const HISTORY: Consent = Consent {
    scope: "desktwill.clipboard/read.v1",
    current: |library| library.recording,
    apply: Library::set_recording,
    title: "启用剪贴板历史",
    detail: "本机加密保存文字和图片。识别出的密码与验证码仅暂存，可能漏识别。",
};

pub(in crate::ui::launcher) static CLIPS: Plugin = Plugin {
    id: "clipboard",
    version: "1.3.0",
    title: "剪贴板",
    description: "查找和复用文字、图片。记录内容需单独授权。",
    change: Some(Change {
        published: "2026-12-30",
        summary: "识别代码语言、链接和图片格式。敏感内容默认隐藏，验证码和密码仅在内存中暂存。",
    }),
    icon: Icon::History,
    section: Section::History,
    enabled_by_default: true,
    render: Launcher::library_panel,
    home_label: None,
    pages: &[
        (Page::Privacy, "记录与隐私", Icon::Shield),
        (Page::Keys, "快捷键", Icon::Keys),
    ],
    keys: 4..5,
    shortcut: Some((4, Command::Go(Section::History))),
    consent: Some(HISTORY),
    load: |library, cx| {
        if library.database()?.recording()?.is_some() {
            library.listen(cx)?;
        }
        Ok(())
    },
};
