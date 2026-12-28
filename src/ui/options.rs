//! Preferences shared by the desktop windows.
use crate::{
    hotkey::{DEFAULTS, valid},
    store::Store,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub(super) enum Closing {
    #[default]
    Ask,
    Exit,
    Tray,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Options {
    pub onboarded: bool,
    pub reviewed: Vec<String>,
    #[serde(rename = "installed_plugins")]
    pub plugins: std::collections::BTreeMap<String, bool>,
    pub plugin_seen: std::collections::BTreeMap<String, String>,
    pub sidebar_order: Vec<String>,
    pub sidebar_hidden: std::collections::BTreeSet<String>,
    pub network: super::updates::Network,
    pub closing: Closing,
    pub keys: [String; 6],
    pub capture: CaptureOptions,
    #[serde(alias = "auto_update")]
    pub auto_check: bool,
    pub manual_only: bool,
    pub notify_update: bool,
    pub show_changes: bool,
    pub channel: super::updates::Channel,
    pub download: super::updates::Download,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct CaptureOptions {
    pub double: bool,
    pub pointer: bool,
    pub language: u8,
}
impl Default for CaptureOptions {
    fn default() -> Self {
        Self {
            double: true,
            pointer: false,
            language: 0,
        }
    }
}
impl gpui::Global for CaptureOptions {}
impl Default for Options {
    fn default() -> Self {
        Self {
            onboarded: false,
            reviewed: Vec::new(),
            plugins: super::launcher::plugins::defaults(),
            plugin_seen: Default::default(),
            sidebar_order: Vec::new(),
            sidebar_hidden: Default::default(),
            network: Default::default(),
            closing: Closing::Ask,
            keys: DEFAULTS.map(String::from),
            capture: CaptureOptions::default(),
            auto_check: true,
            manual_only: false,
            notify_update: true,
            show_changes: true,
            channel: Default::default(),
            download: Default::default(),
        }
    }
}
impl Options {
    pub fn load(db: &Store) -> anyhow::Result<Self> {
        let Some(raw) = db.option("desktop.v1")? else {
            return Ok(Self::default());
        };
        let mut prefs: Self = serde_json::from_str(&raw)?;
        // The original map held overrides only. The new one is the complete
        // installation list, so an explicitly empty list must stay empty.
        #[derive(Deserialize)]
        struct Legacy {
            plugins: Option<std::collections::BTreeMap<String, bool>>,
        }
        if let Some(overrides) = serde_json::from_str::<Legacy>(&raw)?.plugins {
            prefs.plugins.extend(overrides);
        }
        // Older builds allowed editor shortcuts such as Ctrl+Shift+Z. Repair
        // only the affected slots and never displace another valid binding.
        for i in 0..prefs.keys.len() {
            let key = &prefs.keys[i];
            if valid(key, i == 0) && !prefs.keys[..i].contains(key) {
                continue;
            }
            let replacement = std::iter::once(DEFAULTS[i])
                .chain(DEFAULTS)
                .chain(["Ctrl + Shift + X", "Ctrl + Alt + A", "Ctrl + Shift + F9"])
                .find(|candidate| {
                    valid(candidate, i == 0) && !prefs.keys.iter().any(|key| key == candidate)
                })
                .expect("more fallback combinations than other slots");
            prefs.keys[i] = replacement.to_owned();
        }
        prefs.capture.language = prefs.capture.language.min(2);
        Ok(prefs)
    }
    pub fn save(&self, db: &Store) -> anyhow::Result<()> {
        db.put("desktop.v1", &serde_json::to_string(self)?)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn update_choices_default_on_and_can_be_turned_off() -> anyhow::Result<()> {
        let mut prefs: Options = serde_json::from_str("{}")?;
        assert!(
            prefs.notify_update && prefs.show_changes && prefs.auto_check && !prefs.manual_only
        );
        prefs.auto_check = false;
        prefs.show_changes = false;
        prefs.notify_update = false;
        prefs.channel = super::super::updates::Channel::Beta;
        let reloaded: Options = serde_json::from_str(&serde_json::to_string(&prefs)?)?;
        assert!(!reloaded.auto_check && !reloaded.notify_update && !reloaded.show_changes);
        assert!(reloaded.channel == super::super::updates::Channel::Beta);
        Ok(())
    }
    #[test]
    fn obsolete_capture_option_does_not_reset_other_preferences() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        db.put(
            "desktop.v1",
            r#"{"onboarded":true,"capture":{"retry":true,"double":false,"pointer":true}}"#,
        )?;
        let p = Options::load(&db)?;
        assert!(p.onboarded && !p.capture.double && p.capture.pointer);
        p.save(&db)?;
        assert!(!db.option("desktop.v1")?.unwrap().contains("retry"));
        Ok(())
    }
    #[test]
    fn reserved_redo_migrates_without_resetting_custom_shortcuts() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        let mut p = Options::default();
        p.keys[0] = "Ctrl + Alt + G".into();
        p.keys[1] = "Ctrl + N".into(); // Occupies the old default for New.
        p.keys[5] = "Ctrl + Shift + Z".into();
        p.save(&db)?;
        let next = Options::load(&db)?;
        assert_eq!(&next.keys[..5], &p.keys[..5]);
        assert!(valid(&next.keys[5], false) && !next.keys[..5].contains(&next.keys[5]));
        Ok(())
    }

    #[test]
    fn settings_roundtrip_preserves_notes() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        let note = db.save_note(None, "existing")?;
        let mut p = Options::load(&db)?;
        assert!(!p.onboarded);
        assert_eq!(p.closing, Closing::Ask);
        p.onboarded = true;
        p.closing = Closing::Tray;
        p.keys[0] = "Ctrl + Alt + G".into();
        p.capture.pointer = true;
        p.capture.language = 1;
        p.save(&db)?;
        let p = Options::load(&Store::open(dir.path())?)?;
        assert!(p.onboarded && p.capture.pointer);
        assert_eq!(p.closing, Closing::Tray);
        assert_eq!(p.keys[0], "Ctrl + Alt + G");
        assert_eq!(db.note(note)?, "existing");
        assert!(db.recording()?.is_none());
        Ok(())
    }
}
