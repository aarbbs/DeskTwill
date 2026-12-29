use super::*;

pub(in crate::ui::launcher) static NOTES: Plugin = Plugin {
    id: "notes",
    version: "1.0.0",
    title: "便签",
    description: "随手记下想法，自动保存到本机，支持搜索和置顶。",
    change: None,
    icon: Icon::Note,
    section: Section::Notes,
    enabled_by_default: true,
    render: Launcher::library_panel,
    home_label: Some("新建便签"),
    pages: &[(Page::Keys, "快捷键", Icon::Keys)],
    keys: 5..6,
    shortcut: Some((5, Command::New)),
    consent: None,
    load: |_, _| Ok(()),
};
