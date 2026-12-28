//! First-party plug-ins are statically linked. Registration and permission
//! review never start a service. Only an existing grant can start one on load.
use super::*;
use anyhow::Result;

#[derive(Clone, Copy)]
pub(super) struct Consent {
    // Bump the scope when the requested access changes.
    pub(super) scope: &'static str,
    pub(super) title: &'static str,
    pub(super) detail: &'static str,
    pub(super) current: fn(&Library) -> bool,
    pub(super) apply: fn(&mut Library, bool, &mut Context<Launcher>) -> Result<()>,
}
pub(super) const HISTORY: Consent = Consent {
    scope: "desktwill.clipboard/read.v1",
    current: |library| library.recording,
    apply: Library::set_recording,
    title: "启用剪贴板历史",
    detail: "在本机加密保存新复制的文字和图片，可能含密码或验证码。",
};

pub(super) struct Change {
    pub(super) published: &'static str,
    pub(super) added: bool,
    pub(super) summary: &'static str,
}

pub(in crate::ui) struct Plugin {
    pub(super) id: &'static str,
    pub(super) version: &'static str,
    pub(super) title: &'static str,
    pub(super) description: &'static str,
    pub(super) change: Option<Change>,
    pub(super) icon: Icon,
    pub(super) section: Section,
    pub(super) shortcut: Option<(usize, Command)>,
    pub(super) consent: Option<Consent>,
    load: fn(&mut Library, &mut Context<Launcher>) -> Result<()>,
}
impl Plugin {
    pub(super) fn colors(&self, p: &Palette) -> (u32, u32) {
        (p.muted, p.base)
    }

    pub(super) fn remember(&self, db: &crate::store::Store) -> Result<()> {
        if let Some(change) = &self.change {
            db.remember_release(self.id, self.version, change.published, change.summary)?;
        }
        Ok(())
    }

    pub(in crate::ui) fn enabled(&self, prefs: &Options) -> bool {
        prefs.plugins.get(self.id) == Some(&true)
    }
}

pub(in crate::ui) static CAPTURE: Plugin = Plugin {
    id: "capture",
    version: "1.0.0",
    title: "截图",
    description: "截取窗口或选区，支持滚动长图、录屏和提取文字。",
    change: None,
    icon: Icon::Capture,
    section: Section::Capture,
    shortcut: None,
    consent: None,
    load: |_, _| Ok(()),
};
pub(super) static NOTES: Plugin = Plugin {
    id: "notes",
    version: "1.0.0",
    title: "便签",
    description: "随手记下想法，自动保存到本机，支持搜索和置顶。",
    change: None,
    icon: Icon::Note,
    section: Section::Notes,
    shortcut: Some((5, Command::New)),
    consent: None,
    load: |_, _| Ok(()),
};
pub(super) static CLIPS: Plugin = Plugin {
    id: "clipboard",
    version: "1.2.0",
    title: "剪贴板",
    description: "查找并复用复制过的文字和图片。记录内容需单独授权。",
    change: Some(Change {
        published: "2026-12-29",
        added: false,
        summary: "文字和图片分别设置保留条数，历史记录不再设置空间上限。",
    }),
    icon: Icon::History,
    section: Section::History,
    shortcut: Some((4, Command::Go(Section::History))),
    consent: Some(HISTORY),
    load: |library, cx| {
        if library.database()?.recording()?.is_some() {
            library.listen(cx)?;
        }
        Ok(())
    },
};
// The catalog order is also the initial home and sidebar order.
pub(super) const CATALOG: [&Plugin; 3] = [&CAPTURE, &NOTES, &CLIPS];

pub(in crate::ui) fn defaults() -> std::collections::BTreeMap<String, bool> {
    CATALOG.into_iter().map(|p| (p.id.into(), true)).collect()
}

pub(super) fn active(prefs: &Options) -> impl Iterator<Item = &'static Plugin> {
    CATALOG.into_iter().filter(|p| p.enabled(prefs))
}

pub(super) fn load(
    library: &mut Library,
    prefs: &Options,
    cx: &mut Context<Launcher>,
) -> Result<()> {
    for plugin in CATALOG {
        if prefs.plugins.contains_key(plugin.id) {
            plugin.remember(library.database()?)?;
        }
        if !plugin.enabled(prefs) {
            continue;
        }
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
        assert!(NOTES.enabled(&p) && CLIPS.enabled(&p) && CAPTURE.enabled(&p));
        assert!(NOTES.consent.is_none());
        assert_eq!(pending(&p).unwrap().scope, HISTORY.scope);
        p.reviewed.push(HISTORY.scope.to_owned());
        assert!(pending(&p).is_none());
        assert_ne!(NOTES.shortcut.unwrap().0, CLIPS.shortcut.unwrap().0);
    }
    #[test]
    fn migrate_overrides_and_allow_uninstalling_every_plugin() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = crate::store::Store::open(dir.path())?;
        let fresh = Options::load(&db)?;
        assert_eq!(
            active(&fresh).map(|p| p.id).collect::<Vec<_>>(),
            ["capture", "notes", "clipboard"]
        );
        db.put("desktop.v1", r#"{"plugins":{"notes":false}}"#)?;
        let mut p = Options::load(&db)?;
        assert!(!NOTES.enabled(&p) && CLIPS.enabled(&p) && CAPTURE.enabled(&p));
        assert!(p.plugins.contains_key(NOTES.id));
        CLIPS.remember(&db)?;
        CLIPS.remember(&db)?;
        assert_eq!(db.plugin_history("clipboard")?.len(), 1);
        p.plugins.clear();
        p.save(&db)?;
        let empty = Options::load(&db)?;
        assert!(empty.plugins.is_empty() && pending(&empty).is_none());
        Ok(())
    }
    #[test]
    fn plugin_choices_survive_restart_without_granting_access() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = crate::store::Store::open(dir.path())?;
        db.put("desktop.v1", r#"{"onboarded":true}"#)?;
        let mut prefs = Options::load(&db)?;
        assert_eq!(active(&prefs).count(), 3);
        prefs.plugins.insert(CLIPS.id.into(), false);
        prefs.save(&db)?;
        let mut prefs = Options::load(&db)?;
        assert!(pending(&prefs).is_none());
        assert_eq!(
            active(&prefs).map(|p| p.id).collect::<Vec<_>>(),
            [CAPTURE.id, NOTES.id]
        );
        prefs.plugins.insert(CLIPS.id.into(), true);
        assert_eq!(pending(&prefs).unwrap().scope, HISTORY.scope);
        assert!(db.recording()?.is_none());
        Ok(())
    }
}
