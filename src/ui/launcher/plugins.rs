//! First-party plug-ins are statically linked. Registration and permission
//! review never start a service. Only an existing grant can start one on load.
use super::*;
use anyhow::Result;

#[derive(Clone, Copy)]
pub(super) struct Consent {
    // Bump the scope when the requested access changes.
    pub scope: &'static str,
    pub title: &'static str,
    pub detail: &'static str,
    pub current: fn(&Library) -> bool,
    pub apply: fn(&mut Library, bool, &mut Context<Launcher>) -> Result<()>,
}
pub(super) const HISTORY: Consent = Consent {
    scope: "desktwill.clipboard/read.v1",
    current: |library| library.recording,
    apply: Library::set_recording,
    title: "启用剪贴板历史",
    detail: "在本机加密保存新复制的文字和图片，可能含密码或验证码。",
};

pub(super) struct Change {
    pub published: &'static str,
    pub added: bool,
    pub summary: &'static str,
}

pub(super) struct Plugin {
    pub id: &'static str,
    pub version: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub change: Option<Change>,
    pub icon: Icon,
    pub section: Section,
    default_enabled: bool,
    pub shortcut: Option<(usize, Command)>,
    pub consent: Option<Consent>,
    load: fn(&mut Library, &mut Context<Launcher>) -> Result<()>,
}
impl Plugin {
    pub fn colors(&self, p: &Palette) -> (u32, u32) {
        match self.section {
            Section::Notes => (p.warning, p.warning_bg),
            Section::History => (p.success, p.success_bg),
            _ => (p.accent, p.stage),
        }
    }

    pub fn enabled(&self, prefs: &Options) -> bool {
        prefs
            .plugins
            .get(self.id)
            .copied()
            .unwrap_or(self.default_enabled)
    }
}
pub(super) static NOTES: Plugin = Plugin {
    id: "notes",
    version: "1.0.0",
    title: "便签",
    description: "随手记下想法，自动保存到本机，支持搜索和置顶。",
    change: None,
    icon: Icon::Note,
    section: Section::Notes,
    default_enabled: true,
    shortcut: Some((5, Command::New)),
    consent: None,
    load: |_, _| Ok(()),
};
pub(super) static CLIPS: Plugin = Plugin {
    id: "clipboard",
    version: "1.1.0",
    title: "剪贴板",
    description: "查找并复用复制过的文字和图片。记录内容需单独授权。",
    change: Some(Change {
        published: "2026-12-28",
        added: false,
        summary: "重复复制时将原记录移到最前，也可以只复制选中的文字。",
    }),
    icon: Icon::History,
    section: Section::History,
    default_enabled: true,
    shortcut: Some((4, Command::Go(Section::History))),
    consent: Some(HISTORY),
    load: |library, cx| {
        if library.database()?.recording()?.is_some() {
            library.listen(cx)?;
        }
        Ok(())
    },
};
pub(super) static COUNTER: Plugin = Plugin {
    id: "text-count",
    version: "1.0.0",
    title: "字数统计",
    description: "输入或粘贴文本，实时统计字符、行数和 UTF-8 字节数。",
    change: Some(Change {
        published: "2026-12-28",
        added: true,
        summary: "实时统计字符、非空白字符、行数和 UTF-8 字节数。",
    }),
    icon: Icon::Text,
    section: Section::Counter,
    default_enabled: false,
    shortcut: None,
    consent: None,
    load: |_, _| Ok(()),
};
pub(super) const CATALOG: [&Plugin; 3] = [&NOTES, &CLIPS, &COUNTER];

pub(super) fn active(prefs: &Options) -> impl Iterator<Item = &'static Plugin> {
    CATALOG.into_iter().filter(|p| p.enabled(prefs))
}

pub(super) fn load(
    library: &mut Library,
    prefs: &Options,
    cx: &mut Context<Launcher>,
) -> Result<()> {
    for plugin in active(prefs) {
        // The legacy v1 checkbox was already an explicit grant. Any new
        // scope needs its own review before its service may be started.
        if plugin.consent.is_none_or(|c| {
            c.scope == "desktwill.clipboard/read.v1"
                || prefs.reviewed.iter().any(|scope| scope == c.scope)
        }) {
            (plugin.load)(library, cx)?;
        }
    }
    Ok(())
}
pub(super) fn pending(prefs: &Options) -> Option<Consent> {
    active(prefs)
        .filter_map(|p| p.consent)
        .find(|p| !prefs.reviewed.iter().any(|old| old == p.scope))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loading_views_never_implies_read_access() {
        let mut p = Options::default();
        assert!(NOTES.enabled(&p) && CLIPS.enabled(&p) && !COUNTER.enabled(&p));
        assert!(NOTES.consent.is_none());
        assert_eq!(pending(&p).unwrap().scope, HISTORY.scope);
        p.reviewed.push(HISTORY.scope.to_owned());
        assert!(pending(&p).is_none());
        assert_ne!(NOTES.shortcut.unwrap().0, CLIPS.shortcut.unwrap().0);
    }
    #[test]
    fn plugin_choices_survive_restart_without_granting_access() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = crate::store::Store::open(dir.path())?;
        db.put("desktop.v1", r#"{"onboarded":true}"#)?;
        let mut prefs = Options::load(&db)?;
        assert_eq!(active(&prefs).count(), 2);
        prefs.plugins.insert(CLIPS.id.into(), false);
        prefs.plugins.insert(COUNTER.id.into(), true);
        prefs.save(&db)?;
        let mut prefs = Options::load(&db)?;
        assert!(pending(&prefs).is_none());
        assert_eq!(
            active(&prefs).map(|p| p.id).collect::<Vec<_>>(),
            [NOTES.id, COUNTER.id]
        );
        prefs.plugins.insert(CLIPS.id.into(), true);
        assert_eq!(pending(&prefs).unwrap().scope, HISTORY.scope);
        assert!(db.recording()?.is_none());
        Ok(())
    }
}
