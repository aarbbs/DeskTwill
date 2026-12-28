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
    pub plugins: std::collections::BTreeMap<String, bool>,
    pub plugin_seen: std::collections::BTreeMap<String, String>,
    pub sidebar_order: Vec<String>,
    pub sidebar_hidden: std::collections::BTreeSet<String>,
    pub refresh_market: bool,
    pub closing: Closing,
    pub keys: [String; 6],
    pub capture: CaptureOptions,
    pub auto_update: bool,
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
            plugins: Default::default(),
            plugin_seen: Default::default(),
            sidebar_order: Vec::new(),
            sidebar_hidden: Default::default(),
            refresh_market: false,
            closing: Closing::Ask,
            keys: DEFAULTS.map(String::from),
            capture: CaptureOptions::default(),
            auto_update: false,
        }
    }
}
impl Options {
    pub fn load(db: &Store) -> anyhow::Result<Self> {
        let Some(raw) = db.option("desktop.v1")? else {
            return Ok(Self::default());
        };
        let mut prefs: Self = serde_json::from_str(&raw)?;
        if prefs
            .keys
            .iter()
            .enumerate()
            .any(|(i, key)| !valid(key, i == 0) || prefs.keys[..i].contains(key))
        {
            prefs.keys = DEFAULTS.map(String::from);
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
