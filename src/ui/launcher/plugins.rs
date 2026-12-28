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

pub(super) struct Plugin {
    pub title: &'static str,
    pub icon: Icon,
    pub view: Filter,
    pub shortcut: usize,
    pub quick: fn() -> Command,
    pub consent: Option<Consent>,
    load: fn(&mut Library, &mut Context<Launcher>) -> Result<()>,
}
pub(super) static NOTES: Plugin = Plugin {
    title: "便签",
    icon: Icon::Note,
    view: Filter::Notes,
    shortcut: 5,
    quick: || Command::New,
    consent: None,
    load: |_, _| Ok(()),
};
pub(super) static CLIPS: Plugin = Plugin {
    title: "剪贴板",
    icon: Icon::History,
    view: Filter::All,
    shortcut: 4,
    quick: || Command::Enter(&CLIPS),
    consent: Some(HISTORY),
    load: |library, cx| {
        if library.database()?.recording()?.is_some() {
            library.listen(cx)?;
        }
        Ok(())
    },
};
pub(super) const DEFAULTS: [&Plugin; 2] = [&NOTES, &CLIPS];

pub(super) fn load(library: &mut Library, cx: &mut Context<Launcher>) -> Result<()> {
    let prefs = Options::load(library.database()?).unwrap_or_default();
    for plugin in DEFAULTS {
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
    DEFAULTS
        .into_iter()
        .filter_map(|p| p.consent)
        .find(|p| !prefs.reviewed.iter().any(|old| old == p.scope))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn loading_views_never_implies_read_access() {
        let mut p = Options::default();
        assert_eq!(DEFAULTS[0].title, "便签");
        assert!(DEFAULTS[0].consent.is_none());
        assert_eq!(pending(&p).unwrap().scope, HISTORY.scope);
        p.reviewed.push(HISTORY.scope.to_owned());
        assert!(pending(&p).is_none());
        assert_ne!(DEFAULTS[0].shortcut, DEFAULTS[1].shortcut);
    }
}
