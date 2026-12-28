//! The host and plugin catalog have independent budgets across restarts.
use crate::store::Store;
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

const KEY: &str = "update.checks.v1";
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::ui) struct Checks {
    pub app: Schedule,
    last_version: Option<semver::Version>,
    pub notified: Option<semver::Version>,
    pub market: Schedule,
    // A reminder only. Always get fresh asset metadata before installation.
    pub available: Option<semver::Version>,
    // Persist only availability, never system server names, ports or credentials.
    had_system_proxy: Option<bool>,
    #[serde(skip)]
    routes: Option<u64>,
}

impl Checks {
    pub fn load(db: Option<&Store>, network: &super::Network) -> Self {
        let mut checks: Self = db
            .and_then(|d| d.option(KEY).ok().flatten())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if checks
            .available
            .as_ref()
            .is_some_and(|v| *v <= semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap())
        {
            checks.available = None;
        }
        checks.observe(network.fingerprint(), network.system_enabled());
        checks
    }

    // A new profile has no earlier version and should only show onboarding.
    pub fn upgraded(&mut self) -> bool {
        let current = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
        self.last_version
            .replace(current.clone())
            .is_some_and(|v| v.cmp_precedence(&current).is_lt())
    }

    pub fn save(&self, db: Option<&Store>) {
        if let Some(db) = db
            && let Ok(json) = serde_json::to_string(self)
        {
            let _ = db.put(KEY, &json);
        }
    }

    pub fn detect_change(&mut self, network: &super::Network) {
        if self.market.failures == 0 && self.app.failures == 0 {
            return;
        }
        self.observe(network.fingerprint(), network.system_enabled());
    }

    fn observe(&mut self, key: u64, enabled: bool) {
        let changed = self.routes.replace(key).is_some_and(|old| old != key);
        let toggled = self
            .had_system_proxy
            .replace(enabled)
            .is_some_and(|old| old != enabled);
        if changed || toggled {
            for s in [&mut self.market, &mut self.app] {
                if s.failures != 0 {
                    s.retry_now = true;
                }
            }
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub(in crate::ui) struct Schedule {
    last: u64,
    failures: u8,
    #[serde(skip)]
    retry_now: bool,
}

impl Schedule {
    fn delay(&self, hours: u64) -> u64 {
        match self.failures {
            0 => hours * 3600,
            1 => 5 * 60,
            2 => 15 * 60,
            3 => 3600,
            _ => 3 * 3600,
        }
    }

    fn due_at(&self, time: u64, hours: u64) -> bool {
        self.last == 0
            || self.retry_now
            || time < self.last
            || time - self.last >= self.delay(hours)
    }

    pub fn market_due(&self) -> bool {
        self.due_at(now(), 6)
    }
    pub fn app_due(&self) -> bool {
        self.due_at(now(), 24)
    }
    pub fn started(&self) -> bool {
        self.last != 0
    }

    pub fn failed(&self) -> bool {
        self.failures > 0
    }

    pub fn record(&mut self, success: bool) {
        self.last = now();
        self.retry_now = false;
        self.failures = if success {
            0
        } else {
            self.failures.saturating_add(1)
        };
    }

    pub fn status(&self) -> String {
        if !self.started() {
            return "尚未检查".into();
        }
        let elapsed = now().saturating_sub(self.last);
        if self.failures != 0 {
            let mins = self.delay(0).saturating_sub(elapsed).div_ceil(60);
            return if mins == 0 || self.retry_now {
                "等待重试".into()
            } else {
                format!("约 {mins} 分钟后重试")
            };
        }
        match elapsed {
            0..60 => "刚刚检查".into(),
            60..3600 => format!("{} 分钟前检查", elapsed / 60),
            3600..86400 => format!("{} 小时前检查", elapsed / 3600),
            _ => format!("{} 天前检查", elapsed / 86400),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn changes_only_appear_once_and_never_on_first_run() -> anyhow::Result<()> {
        let mut checks = Checks::default();
        assert!(!checks.upgraded());
        checks.last_version = Some("0.0.1".parse()?);
        assert!(checks.upgraded());
        let mut loaded: Checks = serde_json::from_str(&serde_json::to_string(&checks)?)?;
        assert!(!loaded.upgraded());
        loaded.last_version = Some("100.0.0".parse()?);
        assert!(!loaded.upgraded());
        Ok(())
    }

    #[test]
    fn separate_intervals_backoff_clock_rollback_and_recovery() {
        let mut s = Schedule::default();
        assert!(s.market_due() && s.app_due());
        s.record(true);
        assert!(!s.due_at(s.last + 21599, 6));
        assert!(s.due_at(s.last + 21600, 6));
        assert!(!s.due_at(s.last + 21600, 24));
        assert!(s.due_at(s.last + 86400, 24));
        assert!(s.due_at(s.last - 1, 24));
        for seconds in [300, 900, 3600, 10800, 10800] {
            s.record(false);
            assert!(!s.due_at(s.last + seconds - 1, 6));
            assert!(s.due_at(s.last + seconds, 6));
        }
        s.record(true);
        assert_eq!(s.failures, 0);
    }

    #[test]
    fn system_proxy_enabled_between_sessions_advances_retry_without_storing_addresses() {
        let mut checks = Checks::default();
        checks.app.record(true);
        checks.market.record(false);
        checks.observe(5, false);
        let mut restored: Checks =
            serde_json::from_str(&serde_json::to_string(&checks).unwrap()).unwrap();
        restored.observe(10, true);
        assert!(restored.market.market_due());
        assert!(!restored.app.app_due());
        restored.market.record(false);
        restored.observe(10, true);
        assert!(!restored.market.market_due());
    }

    #[test]
    fn restart_keeps_budget_and_proxy_change_only_retries_failures() -> anyhow::Result<()> {
        use super::super::{Network, Route};
        let initial = Network::normalized(Route::Direct, "")?;
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        let mut checks = Checks::load(Some(&db), &initial);
        checks.market.record(false);
        checks.app.record(true);
        checks.save(Some(&db));
        let mut restored = Checks::load(Some(&db), &initial);
        assert!(!restored.app.app_due() && !restored.market.market_due());
        restored.detect_change(&Network::normalized(Route::Manual, "localhost:8080")?);
        assert!(!restored.app.app_due() && restored.market.market_due());
        restored.market.record(false);
        assert!(!restored.market.market_due());
        Ok(())
    }
}
