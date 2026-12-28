//! The v1 market ships data and WebAssembly, never native libraries or commands.
use super::{desktop, plugins, updates};
use crate::{
    annotation::text::MAX_BYTES,
    store::{ReleaseNote, Store},
};
use anyhow::{Context as _, Result, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::Read};
use wasmi::{Config, EnforcedLimits, Engine, Linker, Module, StoreLimitsBuilder};

const CACHE: &str = "market.index.v1";
const MAX_INDEX: usize = 256 * 1024;
const MAX_MODULE: usize = 1024 * 1024;
const MAX_HISTORY: usize = 1024 * 1024;
pub(super) const API: u32 = 1;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    schema: u32,
    id: String,
    releases: Vec<ReleaseNote>,
}

fn check_release(version: &Version, date: &str, changes: &str, sha256: &str) -> Result<()> {
    ensure!(version.pre.is_empty() && version.build.is_empty());
    ensure!(sha256.len() == 64 && sha256.bytes().all(|b| b.is_ascii_hexdigit()));
    ensure!(
        !changes.trim().is_empty()
            && changes.chars().count() <= 80
            && !changes.contains(char::is_control)
    );
    ensure!(
        date.len() == 10
            && date.bytes().enumerate().all(|(i, b)| {
                if matches!(i, 4 | 7) {
                    b == b'-'
                } else {
                    b.is_ascii_digit()
                }
            })
    );
    let year = date[..4].parse::<u32>()?;
    let month = date[5..7].parse::<u32>()?;
    let days = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100)) => {
            29
        }
        2 => 28,
        _ => 0,
    };
    ensure!(year > 0 && (1..=days).contains(&date[8..].parse::<u32>()?));
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub id: String,
    pub name: String,
    pub version: Version,
    pub api: u32,
    pub published: String,
    pub description: String,
    pub changes: String,
    pub sha256: String,
}

impl Manifest {
    fn validate(&self) -> Result<()> {
        let id = self.id.as_bytes();
        ensure!(
            !id.is_empty()
                && id.len() <= 48
                && id[0].is_ascii_lowercase()
                && id
                    .iter()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
                && !plugins::CATALOG.iter().any(|p| p.id == self.id)
        );
        ensure!(self.api > 0);
        check_release(&self.version, &self.published, &self.changes, &self.sha256)?;
        for (value, limit) in [(&self.name, 24), (&self.description, 80)] {
            ensure!(
                !value.trim().is_empty()
                    && value.chars().count() <= limit
                    && !value.contains(char::is_control)
            );
        }
        Ok(())
    }

    fn history_path(&self) -> String {
        format!("history/{}.json", self.id)
    }

    // A cached catalog may point to an earlier release. Only accept the
    // contiguous prefix ending at this exact artifact and its published note.
    fn parse_history(&self, bytes: &[u8]) -> Result<Vec<ReleaseNote>> {
        ensure!(bytes.len() <= MAX_HISTORY);
        let mut archive: Archive = serde_json::from_slice(bytes)?;
        ensure!(archive.schema == 1 && archive.id == self.id);
        let mut last = None;
        for (index, note) in archive.releases.iter().enumerate() {
            check_release(&note.version, &note.published, &note.changes, &note.sha256)?;
            ensure!(note.sequence as usize == index + 1 && last.is_none_or(|v| v < &note.version));
            last = Some(&note.version);
        }
        let target = archive
            .releases
            .iter()
            .position(|r| r.version == self.version)
            .context("日志缺少目标版本")?;
        let note = &archive.releases[target];
        ensure!(
            note.sha256.eq_ignore_ascii_case(&self.sha256)
                && note.published == self.published
                && note.changes == self.changes
        );
        archive.releases.truncate(target + 1);
        Ok(archive.releases)
    }

    fn local_history(&self) -> Result<Vec<ReleaseNote>> {
        self.parse_history(&local(&self.history_path(), MAX_HISTORY)?)
    }

    pub fn history(&self) -> Result<Vec<ReleaseNote>> {
        self.validate()?;
        self.local_history()
            .or_else(|_| self.parse_history(&fetch(&self.history_path(), MAX_HISTORY)?))
    }

    fn path(&self) -> String {
        format!("packages/{}-{}.wasm", self.id, self.version)
    }

    fn matches(&self, bytes: &[u8]) -> Result<bool> {
        Ok(bytes.len() <= MAX_MODULE && updates::digest(bytes)?.eq_ignore_ascii_case(&self.sha256))
    }

    pub fn download(&self) -> Result<Verified> {
        self.validate()?;
        ensure!(self.api == API);
        let path = self.path();
        let bytes = match local(&path, MAX_MODULE) {
            Ok(bytes) if self.matches(&bytes)? => bytes,
            _ => fetch(&path, MAX_MODULE)?,
        };
        self.verify(bytes, self.history()?)
    }

    fn verify(&self, bytes: Vec<u8>, notes: Vec<ReleaseNote>) -> Result<Verified> {
        self.validate()?;
        ensure!(self.api == API && self.matches(&bytes)?);
        ensure!(notes.last().is_some_and(|r| r.version == self.version
            && r.sequence as usize == notes.len()
            && r.sha256.eq_ignore_ascii_case(&self.sha256)));
        // Check exports, resource limits and the empty-input contract before committing.
        ensure!(execute(&bytes, "")?.is_empty());
        Ok(Verified(self.clone(), bytes, notes))
    }

    pub fn run(&self, bytes: &[u8], text: &str) -> Result<String> {
        ensure!(self.api == API && self.matches(bytes)?);
        execute(bytes, text)
    }
}

fn execute(bytes: &[u8], input: &str) -> Result<String> {
    ensure!(input.len() <= MAX_BYTES && bytes.len() <= MAX_MODULE);
    let mut config = Config::default();
    config
        .consume_fuel(true)
        .enforced_limits(EnforcedLimits::strict())
        .wasm_multi_memory(false)
        .set_max_recursion_depth(128);
    let engine = Engine::new(&config);
    let module = Module::new(&engine, bytes)?;
    ensure!(module.imports().next().is_none(), "不支持宿主导入");
    let limits = StoreLimitsBuilder::new()
        .memory_size(8 * 1024 * 1024)
        .memories(1)
        .instances(1)
        .tables(1)
        .table_elements(4096)
        .trap_on_grow_failure(true)
        .build();
    let mut store = wasmi::Store::new(&engine, limits);
    store.limiter(|limits| limits);
    store.set_fuel(20_000_000)?;
    let instance = Linker::new(&engine).instantiate_and_start(&mut store, &module)?;
    let memory = instance.get_memory(&store, "memory").context("缺少内存")?;
    let buffer = instance.get_typed_func::<(), i32>(&store, "buffer")?;
    let transform = instance.get_typed_func::<i32, i32>(&store, "transform")?;
    let start = usize::try_from(buffer.call(&mut store, ())?)?;
    ensure!(start + MAX_BYTES <= memory.data_size(&store));
    memory.write(&mut store, start, input.as_bytes())?;
    let len = usize::try_from(transform.call(&mut store, input.len() as i32)?)?;
    ensure!(len <= MAX_BYTES);
    let mut result = vec![0; len];
    memory.read(&store, start, &mut result)?;
    let result = String::from_utf8(result)?;
    ensure!(!result.contains('\0'));
    Ok(result.replace("\r\n", "\n").replace('\r', "\n"))
}

// Installation accepts only a module that passed the digest and ABI checks.
pub(super) struct Verified(Manifest, Vec<u8>, Vec<ReleaseNote>);

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Catalog {
    schema: u32,
    plugins: Vec<Manifest>,
}

impl Catalog {
    fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() <= MAX_INDEX);
        let catalog: Self = serde_json::from_slice(bytes)?;
        ensure!(catalog.schema == 1 && catalog.plugins.len() <= 256);
        let mut ids = std::collections::HashSet::new();
        for plugin in &catalog.plugins {
            plugin.validate()?;
            ensure!(ids.insert(&plugin.id));
        }
        Ok(catalog)
    }

    pub fn refresh() -> Result<Self> {
        Self::parse(&fetch("index.json", MAX_INDEX)?)
    }
}

fn local(file: &str, limit: usize) -> Result<Vec<u8>> {
    ensure!(!desktop::isolated());
    let path = std::env::current_exe()?
        .parent()
        .context("程序目录")?
        .join("market")
        .join(file);
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit);
    Ok(bytes)
}

fn fetch(file: &str, limit: usize) -> Result<Vec<u8>> {
    #[cfg(test)]
    if let Some(bytes) = FIXTURE.lock().unwrap().get(file) {
        return Ok(bytes.clone());
    }
    updates::market_file(file, limit)
}

#[derive(Default)]
pub(super) struct Depot {
    pub catalog: BTreeMap<String, Manifest>,
    pub installed: BTreeMap<String, (Manifest, bool)>,
    pub offline: bool,
}

impl Depot {
    pub fn load(db: &Store) -> Result<Self> {
        let mut depot = Self::default();
        for p in plugins::CATALOG {
            if let Some(change) = &p.change {
                db.remember_release(p.id, p.version, change.published, change.summary)?;
            }
        }
        for (id, version, json, enabled) in db.packages()? {
            if let Ok(m) = serde_json::from_str::<Manifest>(&json)
                && m.validate().is_ok()
                && m.id == id
                && m.version.to_string() == version
            {
                db.remember_release(&id, &version, &m.published, &m.changes)?;
                // An old installation can upgrade its log from an offline bundle
                // without network access, reinstalling the module or changing its date.
                if db.needs_history(&id, &version)?
                    && let Ok(notes) = m.local_history()
                {
                    let _ = db.complete_history(&id, &notes);
                }
                depot.installed.insert(id, (m, enabled));
            }
        }
        let cached = db
            .option(CACHE)?
            .and_then(|raw| Catalog::parse(raw.as_bytes()).ok());
        depot.offline = cached.is_none();
        if let Some(index) =
            cached.or_else(|| Catalog::parse(&local("index.json", MAX_INDEX).ok()?).ok())
        {
            depot.catalog = index
                .plugins
                .into_iter()
                .map(|m| (m.id.clone(), m))
                .collect();
        }
        Ok(depot)
    }

    pub fn refresh(&mut self, db: &Store, index: Catalog) -> Result<()> {
        for m in &index.plugins {
            if let Some(old) = self.catalog.get(&m.id) {
                ensure!(
                    m.version > old.version
                        || (m.version == old.version && m.sha256 == old.sha256 && m.api == old.api)
                );
            }
        }
        db.put(CACHE, &serde_json::to_string(&index)?)?;
        self.catalog = index
            .plugins
            .into_iter()
            .map(|m| (m.id.clone(), m))
            .collect();
        self.offline = false;
        Ok(())
    }

    pub fn install(&mut self, db: &Store, Verified(m, bytes, notes): Verified) -> Result<()> {
        ensure!(self.catalog.get(&m.id) == Some(&m));
        let current = self.installed.get(&m.id);
        ensure!(current.is_none_or(|(old, _)| old.version < m.version));
        let enabled = current.is_none_or(|(_, enabled)| *enabled);
        let previous = current.map(|(old, _)| old.version.to_string());
        if let Some((old, _)) = current {
            ensure!(
                notes.iter().any(|note| note.version == old.version
                    && note.sha256.eq_ignore_ascii_case(&old.sha256))
            );
        }
        db.install_package(
            &m.id,
            &notes,
            &serde_json::to_string(&m)?,
            &bytes,
            previous.as_deref(),
        )?;
        self.installed.insert(m.id.clone(), (m, enabled));
        Ok(())
    }

    pub fn enable(&mut self, db: &Store, id: &str, value: bool) -> Result<()> {
        let (m, enabled) = self.installed.get_mut(id).context("插件未安装")?;
        ensure!(!value || m.api == API);
        db.set_package_enabled(id, value)?;
        *enabled = value;
        Ok(())
    }

    pub fn remove(&mut self, db: &Store, id: &str) -> Result<()> {
        let (m, _) = self.installed.get(id).context("插件未安装")?;
        db.uninstall_package(id, &m.version.to_string())?;
        self.installed.remove(id);
        Ok(())
    }
}

#[cfg(test)]
static FIXTURE: std::sync::Mutex<BTreeMap<String, Vec<u8>>> =
    std::sync::Mutex::new(BTreeMap::new());

#[cfg(test)]
const SAMPLE: &[u8] = include_bytes!("../../../market/packages/unique-lines-1.0.0.wasm");

#[cfg(test)]
const PATCH: &[u8] = include_bytes!("../../../market/packages/unique-lines-1.0.1.wasm");

#[cfg(test)]
const LOG: &[u8] = include_bytes!("../../../market/history/unique-lines.json");

#[cfg(test)]
fn sample_index(patched: bool) -> Catalog {
    // Keep the two fixture versions independent of the live catalog's contents.
    let sample = Manifest {
        id: "unique-lines".into(),
        name: "文本去重".into(),
        api: 1,
        version: Version::new(1, 0, u64::from(patched)),
        published: "2026-12-28".into(),
        description: "逐行去除重复内容，保留首次出现的顺序。".into(),
        changes: if patched {
            "兼容混用回车和换行的文本，保留首次出现的顺序。"
        } else {
            "支持逐行去重，保留第一次出现的内容和空行。"
        }
        .into(),
        sha256: updates::digest(if patched { PATCH } else { SAMPLE }).unwrap(),
    };
    Catalog {
        schema: 1,
        plugins: vec![sample],
    }
}

#[cfg(test)]
pub(in crate::ui) fn stage_sample(patched: bool, id: &str) {
    let mut index = sample_index(patched);
    index.plugins[0].id = id.into();
    let mut archive: Archive = serde_json::from_slice(LOG).unwrap();
    archive.id = id.into();
    let mut files = FIXTURE.lock().unwrap();
    files.insert(
        index.plugins[0].path(),
        if patched { PATCH } else { SAMPLE }.to_vec(),
    );
    files.insert(
        index.plugins[0].history_path(),
        serde_json::to_vec(&archive).unwrap(),
    );
    files.insert("index.json".into(), serde_json::to_vec(&index).unwrap());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index() -> Result<Catalog> {
        Catalog::parse(include_bytes!("../../../market/index.json"))
    }

    #[test]
    #[ignore = "explicit build.ps1 -CheckMarket after publishing"]
    fn published_market_installs_and_reopens() -> Result<()> {
        ensure!(FIXTURE.lock().unwrap().is_empty() && desktop::isolated());
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        let mut depot = Depot::load(&db)?;
        ensure!(depot.catalog.is_empty() && depot.installed.is_empty());
        updates::LIVE_MARKET.set(true);
        let live = Catalog::refresh().context("download published market/index.json")?;
        ensure!(
            !live.plugins.is_empty() && live.plugins == index()?.plugins,
            "published catalog differs from this checkout"
        );
        depot.refresh(&db, live)?;
        let expected = depot.catalog.clone();
        for m in expected.values() {
            let verified = m
                .download()
                .with_context(|| format!("fetch and verify {} plus release history", m.path()))?;
            let log = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("market")
                .join(m.history_path());
            let local = m.parse_history(&std::fs::read(log)?)?;
            ensure!(serde_json::to_vec(&verified.2)? == serde_json::to_vec(&local)?);
            // Exercise a real cached client as well as a fresh install. Both
            // versions are downloaded through the same public package path.
            if m.id == "unique-lines" && m.version > Version::new(1, 0, 0) {
                let previous = sample_index(false);
                let old = previous.plugins[0].clone();
                let legacy_dir = tempfile::tempdir()?;
                let legacy = Store::open(legacy_dir.path())?;
                let mut upgrading = Depot::load(&legacy)?;
                upgrading.refresh(&legacy, previous)?;
                upgrading.install(&legacy, old.download()?)?;
                upgrading.refresh(&legacy, index()?)?;
                upgrading.install(&legacy, m.download()?)?;
                let history = legacy.plugin_history(&m.id)?;
                ensure!(
                    history.len() == local.len()
                        && history.iter().filter(|r| r.was_installed).count() == 2
                );
                println!(
                    "Verified online upgrade from {} to {}",
                    old.version, m.version
                );
            }
            depot.install(&db, verified)?;
            ensure!(db.plugin_history(&m.id)?.len() == local.len());
            println!(
                "Verified {} v{} with {} releases",
                m.id,
                m.version,
                local.len()
            );
        }
        updates::LIVE_MARKET.set(false);
        drop(db);
        let db = Store::open(dir.path())?;
        let offline = Depot::load(&db)?;
        ensure!(offline.catalog == expected);
        for m in expected.values() {
            ensure!(offline.installed.get(&m.id) == Some(&(m.clone(), true)));
            let bytes = db.module(&m.id, &m.version.to_string())?;
            ensure!(m.run(&bytes, "")?.is_empty());
            if m.id == "unique-lines" {
                ensure!(m.run(&bytes, "甲\n乙\n甲")? == "甲\n乙");
            }
        }
        Ok(())
    }

    #[test]
    fn actual_market_package_runs_without_the_host_binary() -> Result<()> {
        let catalog = index()?;
        for m in catalog.plugins {
            let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("market")
                .join(m.path());
            let history = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("market")
                .join(m.history_path());
            let notes = m.parse_history(&std::fs::read(history)?)?;
            m.verify(std::fs::read(file)?, notes)?;
        }
        assert_eq!(execute(SAMPLE, "甲\n乙\n甲\n\n乙\n🙂\n")?, "甲\n乙\n\n🙂\n");
        assert_eq!(execute(SAMPLE, &"a\n".repeat(MAX_BYTES / 2))?, "a\n");
        assert!(execute(SAMPLE, &"a".repeat(MAX_BYTES + 1)).is_err());
        Ok(())
    }

    #[test]
    fn lifecycle_is_versioned_by_plugin_and_survives_offline_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        let mut depot = Depot::load(&db)?;
        depot.refresh(&db, sample_index(false))?;
        let m = depot.catalog["unique-lines"].clone();
        let old = m.version.to_string();
        assert!(db.plugin_history(&m.id)?.is_empty());
        depot.install(&db, m.verify(SAMPLE.to_vec(), m.parse_history(LOG)?)?)?;
        let initial = db.plugin_history(&m.id)?;
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0].changes, m.changes);
        assert!(initial[0].installed_on.is_some());
        assert!(
            depot
                .install(&db, m.verify(SAMPLE.to_vec(), m.parse_history(LOG)?)?)
                .is_err()
        );
        assert_eq!(m.run(SAMPLE, "甲\r甲\n乙")?, "甲\n甲\n乙");
        depot.refresh(&db, sample_index(true))?;
        let m = depot.catalog["unique-lines"].clone();
        assert!(m.verify(SAMPLE.to_vec(), m.parse_history(LOG)?).is_err());
        assert_eq!(db.plugin_history(&m.id)?, initial);
        assert_eq!(db.module(&m.id, &old)?, SAMPLE);
        depot.enable(&db, &m.id, false)?;
        depot.install(&db, m.verify(PATCH.to_vec(), m.parse_history(LOG)?)?)?;
        let mut depot = Depot::load(&Store::open(dir.path())?)?;
        assert_eq!(depot.installed[&m.id], (m.clone(), false));
        assert_eq!(depot.catalog[&m.id], m);
        assert!(depot.refresh(&db, sample_index(false)).is_err());
        assert!(db.module(&m.id, &m.version.to_string()).is_err());
        depot.enable(&db, &m.id, true)?;
        let module = db.module(&m.id, &m.version.to_string())?;
        assert_eq!(module, PATCH);
        assert_eq!(m.run(&module, "甲\r甲\n乙")?, "甲\n乙");
        assert!(m.run(b"changed", "x").is_err());
        depot.refresh(
            &db,
            Catalog {
                schema: 1,
                plugins: vec![],
            },
        )?;
        assert!(Depot::load(&db)?.installed.contains_key(&m.id));
        let log = Store::open(dir.path())?.plugin_history(&m.id)?;
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].changes, m.changes);
        assert_eq!(log[1], initial[0]);
        depot.remove(&db, &m.id)?;
        assert!(Depot::load(&db)?.installed.is_empty());
        depot.refresh(&db, sample_index(true))?;
        depot.install(&db, m.verify(PATCH.to_vec(), m.parse_history(LOG)?)?)?;
        assert_eq!(db.plugin_history(&m.id)?, log);
        Ok(())
    }

    #[test]
    fn first_install_and_skipped_versions_are_complete_after_offline_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        let mut depot = Depot::load(&db)?;
        depot.refresh(&db, sample_index(true))?;
        let m = depot.catalog["unique-lines"].clone();
        depot.install(&db, m.verify(PATCH.to_vec(), m.parse_history(LOG)?)?)?;
        let first = db.plugin_history(&m.id)?;
        assert_eq!(first.len(), 2);
        assert!(first[0].was_installed && first[0].installed_on.is_some());
        assert!(!first[1].was_installed && first[1].installed_on.is_none());
        assert_eq!(first[1].version, "1.0.0");
        assert!(db.module(&m.id, "1.0.0").is_err());
        drop(db);
        assert_eq!(Store::open(dir.path())?.plugin_history(&m.id)?, first);

        let second = tempfile::tempdir()?;
        let db = Store::open(second.path())?;
        let mut depot = Depot::load(&db)?;
        depot.refresh(&db, sample_index(false))?;
        let old = depot.catalog["unique-lines"].clone();
        depot.install(&db, old.verify(SAMPLE.to_vec(), old.parse_history(LOG)?)?)?;
        let original = db.plugin_history(&old.id)?.remove(0);
        // A synthetic release skips several SemVer numbers and reuses the
        // compiled fixture. No old module is needed for intermediate entries.
        let mut archive = Archive {
            schema: 1,
            id: m.id.clone(),
            releases: m.parse_history(LOG)?,
        };
        for patch in [9, 10] {
            let mut next = archive.releases[1].clone();
            next.sequence = archive.releases.len() as u32 + 1;
            next.version.patch = patch;
            next.changes = format!("测试变更 {patch}");
            archive.releases.push(next);
        }
        let mut latest = sample_index(true);
        latest.plugins[0].version.patch = 10;
        latest.plugins[0].changes = "测试变更 10".into();
        depot.refresh(&db, latest)?;
        let target = depot.catalog["unique-lines"].clone();
        let notes = target.parse_history(&serde_json::to_vec(&archive)?)?;
        assert_eq!(db.plugin_history(&m.id)?.len(), 1);
        depot.install(&db, target.verify(PATCH.to_vec(), notes)?)?;
        drop(db);
        let db = Store::open(second.path())?;
        let rows = db.plugin_history(&m.id)?;
        assert_eq!(
            rows.iter().map(|r| r.version.as_str()).collect::<Vec<_>>(),
            ["1.0.10", "1.0.9", "1.0.1", "1.0.0"]
        );
        assert!(rows[0].was_installed && rows[0].installed_on.is_some());
        assert!(
            rows[1..3]
                .iter()
                .all(|r| !r.was_installed && r.installed_on.is_none())
        );
        assert_eq!(rows[3], original);
        assert!(
            db.complete_history(&old.id, &old.parse_history(LOG)?)
                .is_err()
        );
        assert_eq!(db.plugin_history(&m.id)?, rows);
        Ok(())
    }

    #[test]
    fn previous_database_can_complete_history_without_reinstalling() -> Result<()> {
        let dir = tempfile::tempdir()?;
        drop(Store::open(dir.path())?);
        let m = sample_index(true).plugins.remove(0);
        let old = rusqlite::Connection::open(dir.path().join("desktwill.sqlite3"))?;
        old.execute_batch("DROP TABLE plugin_releases;
            CREATE TABLE plugin_releases(id TEXT NOT NULL, version TEXT NOT NULL, published TEXT NOT NULL,
                changes TEXT NOT NULL, installed_at INTEGER, PRIMARY KEY(id,version));")?;
        old.execute(
            "INSERT INTO plugin_packages(id,version,manifest,module) VALUES(?1,?2,?3,?4)",
            rusqlite::params![
                m.id,
                m.version.to_string(),
                serde_json::to_string(&m)?,
                PATCH
            ],
        )?;
        old.execute(
            "INSERT INTO plugin_releases VALUES(?1,?2,?3,?4,1234567890)",
            rusqlite::params![m.id, m.version.to_string(), m.published, m.changes],
        )?;
        drop(old);
        let db = Store::open(dir.path())?;
        let original = db.plugin_history(&m.id)?.remove(0);
        let version = m.version.to_string();
        assert!(db.needs_history(&m.id, &version)?);
        for _ in 0..2 {
            db.complete_history(&m.id, &m.parse_history(LOG)?)?;
        }
        let rows = db.plugin_history(&m.id)?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].installed_on, original.installed_on);
        assert!(rows[0].was_installed && !rows[1].was_installed);
        assert!(!db.needs_history(&m.id, &version)?);
        assert_eq!(db.module(&m.id, &version)?, PATCH);
        Ok(())
    }

    #[test]
    fn history_rejects_gaps_duplicates_and_wrong_artifacts() -> Result<()> {
        let m = sample_index(true).plugins.remove(0);
        let json: serde_json::Value = serde_json::from_slice(LOG)?;
        for (key, value) in [
            ("/id", "another-plugin".into()),
            ("/releases/1/sequence", 3.into()),
            ("/releases/0/version", "1.0.1".into()),
            ("/releases/0/published", "2026-02-30".into()),
            ("/releases/1/changes", "伪造说明".into()),
            ("/releases/1/sha256", "0".repeat(64).into()),
        ] {
            let mut bad = json.clone();
            *bad.pointer_mut(key).unwrap() = value;
            assert!(
                m.parse_history(&serde_json::to_vec(&bad)?).is_err(),
                "{key}"
            );
        }
        let mut missing = json;
        missing["releases"].as_array_mut().unwrap().remove(0);
        assert!(m.parse_history(&serde_json::to_vec(&missing)?).is_err());
        assert!(m.parse_history(&vec![b' '; MAX_HISTORY + 1]).is_err());
        Ok(())
    }

    #[test]
    fn existing_install_backfills_once_without_guessing_the_install_time() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        let manifest = sample_index(false).plugins.remove(0);
        let old = rusqlite::Connection::open(dir.path().join("desktwill.sqlite3"))?;
        old.execute_batch("DROP TABLE plugin_releases")?;
        old.execute(
            "INSERT INTO plugin_packages(id,version,manifest,module) VALUES(?1,?2,?3,?4)",
            rusqlite::params![
                manifest.id,
                manifest.version.to_string(),
                serde_json::to_string(&manifest)?,
                SAMPLE
            ],
        )?;
        drop(old);
        drop(db);
        let db = Store::open(dir.path())?;
        Depot::load(&db)?;
        Depot::load(&db)?;
        let log = db.plugin_history(&manifest.id)?;
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].changes, manifest.changes);
        assert!(log[0].installed_on.is_none());
        assert_eq!(db.plugin_history("clipboard")?.len(), 1);
        Ok(())
    }

    #[test]
    fn invalid_packages_and_catalogs_are_rejected() -> Result<()> {
        let mut catalog = sample_index(false);
        let mut plugin = catalog.plugins[0].clone();
        catalog.plugins.push(plugin.clone());
        assert!(Catalog::parse(&serde_json::to_vec(&catalog)?).is_err());
        for id in [
            "",
            "../escape",
            "notes",
            "text-count",
            "clipboard",
            "a?b",
            "a/b",
        ] {
            let mut bad = plugin.clone();
            bad.id = id.into();
            assert!(bad.validate().is_err());
        }
        plugin.sha256 = updates::digest(SAMPLE)?;
        let mut notes = plugin.parse_history(LOG)?;
        plugin.api = API + 1;
        assert!(plugin.verify(SAMPLE.to_vec(), notes.clone()).is_err());
        plugin.api = API;
        let empty_module = b"\0asm\x01\0\0\0";
        plugin.sha256 = updates::digest(empty_module)?;
        notes[0].sha256 = plugin.sha256.clone();
        assert!(plugin.verify(empty_module.to_vec(), notes).is_err());
        Ok(())
    }
}
