//! First-party plug-ins are statically linked. Registration and permission
//! review never start a service. Only an existing grant can start one on load.
use super::*;
use anyhow::Result;
use settings::Page;

mod capture;
mod clipboard;
mod notes;
mod viewer;
pub(in crate::ui) use viewer::VIEWER;
pub(super) use viewer::{Leave, Session, Viewer};

pub(in crate::ui) use capture::CAPTURE;
pub(super) use clipboard::{CLIPS, HISTORY};
pub(super) use notes::NOTES;

#[derive(Clone, Copy)]
pub(super) struct Consent {
    // Bump the scope when the requested access changes.
    pub(super) scope: &'static str,
    pub(super) title: &'static str,
    pub(super) detail: &'static str,
    pub(super) current: fn(&Library) -> bool,
    pub(super) apply: fn(&mut Library, bool, &mut Context<Launcher>) -> Result<()>,
}
#[cfg_attr(test, derive(Clone))]
pub(super) struct Change {
    pub(super) published: &'static str,
    pub(super) summary: &'static str,
}

#[cfg_attr(test, derive(Clone))]
pub(in crate::ui) struct Plugin {
    pub(super) id: &'static str,
    pub(super) version: &'static str,
    pub(super) title: &'static str,
    pub(super) description: &'static str,
    pub(super) change: Option<Change>,
    pub(super) icon: Icon,
    pub(super) section: Section,
    enabled_by_default: bool,
    pub(super) render:
        fn(&mut Launcher, &'static Plugin, gpui::Size<gpui::Pixels>, &mut Context<Launcher>) -> Div,
    pub(super) home_label: Option<&'static str>,
    pub(super) pages: &'static [(Page, &'static str, Icon)],
    pub(super) keys: std::ops::Range<usize>,
    pub(super) shortcut: Option<(usize, Command)>,
    pub(super) consent: Option<Consent>,
    load: fn(&mut Library, &mut Context<Launcher>) -> Result<()>,
}
impl Plugin {
    pub(super) fn colors(&self, p: &Palette) -> (u32, u32) {
        match self.section {
            Section::Notes => (p.warning, p.warning_bg),
            Section::History => p.indigo,
            Section::Viewer => p.blue,
            _ => (p.success, p.success_bg),
        }
    }

    pub(super) fn remember(&self, db: &crate::store::Store) -> Result<()> {
        if let Some(change) = &self.change {
            db.remember_release(self.id, self.version, change.published, change.summary)?;
        }
        Ok(())
    }

    pub(in crate::ui) fn enabled(&self, prefs: &Options) -> bool {
        prefs.plugins.get(self.id).copied().unwrap_or(false)
    }
}

// Catalog order drives the local market. Defaults apply only to fresh profiles.
pub(super) const CATALOG: &[&Plugin] = &[&CAPTURE, &NOTES, &CLIPS, &VIEWER];

pub(super) fn for_section(section: Section) -> Option<&'static Plugin> {
    CATALOG.iter().copied().find(|p| p.section == section)
}

pub(in crate::ui) fn defaults() -> std::collections::BTreeMap<String, bool> {
    CATALOG
        .iter()
        .map(|p| (p.id.into(), p.enabled_by_default))
        .collect()
}

pub(super) fn active(prefs: &Options) -> impl Iterator<Item = &'static Plugin> {
    CATALOG.iter().copied().filter(|p| p.enabled(prefs))
}

pub(super) fn load(
    library: &mut Library,
    prefs: &Options,
    cx: &mut Context<Launcher>,
) -> Result<()> {
    for plugin in CATALOG {
        plugin.remember(library.database()?)?;
        if !plugin.enabled(prefs) {
            continue;
        }
        // An explicit clipboard recording grant may predate the welcome prompt.
        // Any broader scope must be reviewed before the service starts.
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
impl Launcher {
    pub(super) fn open_entry(
        &mut self,
        plugin: &Plugin,
        origin: Section,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.library.confirming() || !plugin.enabled(&self.prefs) {
            return;
        }
        self.library_command(Command::Go(plugin.section), w, cx);
        if self.library.section == plugin.section {
            self.library.return_to = origin;
        }
    }

    pub(super) fn set_plugin_enabled(
        &mut self,
        plugin: &Plugin,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if plugin.enabled(&self.prefs) == enabled {
            return Ok(());
        }
        if !enabled && let Some(consent) = plugin.consent {
            (consent.apply)(&mut self.library, false, cx)?;
        }
        let mut prefs = self.prefs.clone();
        prefs.plugins.insert(plugin.id.into(), enabled);
        self.apply_options(prefs, cx)?;
        if !enabled {
            self.library.unload(plugin.section);
            if plugin.section == Section::Viewer {
                self.viewer.clear(cx);
            }
        } else if plugin.consent.is_none() {
            // Re-enabling a sensitive plugin never grants access to its service.
            (plugin.load)(&mut self.library, cx)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catalog_has_unique_id_title_and_destination() {
        let prefs = Options::default();
        for (i, plugin) in CATALOG.iter().enumerate() {
            assert!(!matches!(plugin.section, Section::Home | Section::Market));
            assert!(CATALOG[..i].iter().all(|p| p.id != plugin.id
                && p.title != plugin.title
                && p.section != plugin.section));
            assert!(semver::Version::parse(plugin.version).is_ok());
        }
        assert!(
            prefs
                .plugins
                .keys()
                .all(|key| CATALOG.iter().any(|p| p.id == key))
        );
    }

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
    fn all_plugins_can_stay_disabled_across_restarts() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = crate::store::Store::open(dir.path())?;
        let fresh = Options::load(&db)?;
        assert_eq!(
            active(&fresh).map(|p| p.id).collect::<Vec<_>>(),
            ["capture", "notes", "clipboard", "viewer"]
        );
        let mut p = fresh;
        CLIPS.remember(&db)?;
        CLIPS.remember(&db)?;
        assert_eq!(db.plugin_history("clipboard")?.len(), 1);
        for enabled in p.plugins.values_mut() {
            *enabled = false;
        }
        p.save(&db)?;
        let empty = Options::load(&db)?;
        assert!(active(&empty).next().is_none() && pending(&empty).is_none());
        Ok(())
    }
    #[test]
    fn only_explicitly_enabled_catalog_entries_are_active() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = crate::store::Store::open(dir.path())?;
        db.put(
            "desktop.v1",
            r#"{"installed_plugins":{"notes":true,"capture":false,"absent":true}}"#,
        )?;
        let prefs = Options::load(&db)?;
        prefs.save(&db)?;
        drop(db);
        let db = crate::store::Store::open(dir.path())?;
        let prefs = Options::load(&db)?;
        assert!(!CAPTURE.enabled(&prefs));
        assert!(NOTES.enabled(&prefs));
        assert!(!CLIPS.enabled(&prefs));
        assert_eq!(active(&prefs).map(|p| p.id).collect::<Vec<_>>(), [NOTES.id]);
        assert!(pending(&prefs).is_none());
        Ok(())
    }

    #[test]
    fn plugin_choices_survive_restart_without_granting_access() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = crate::store::Store::open(dir.path())?;
        db.put("desktop.v1", r#"{"onboarded":true}"#)?;
        let mut prefs = Options::load(&db)?;
        assert_eq!(active(&prefs).count(), 4);
        prefs.plugins.insert(CLIPS.id.into(), false);
        prefs.save(&db)?;
        let mut prefs = Options::load(&db)?;
        assert!(pending(&prefs).is_none());
        assert_eq!(
            active(&prefs).map(|p| p.id).collect::<Vec<_>>(),
            [CAPTURE.id, NOTES.id, VIEWER.id]
        );
        prefs.plugins.insert(CLIPS.id.into(), true);
        assert_eq!(pending(&prefs).unwrap().scope, HISTORY.scope);
        assert!(db.recording()?.is_none());
        Ok(())
    }
}
