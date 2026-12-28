//! One local database per Windows user. Content and previews are DPAPI blobs.
use crate::frame::Bitmap;
use anyhow::{Context as _, Result, ensure};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::Duration,
};
use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::*};

pub const MAX_PIXELS: u64 = 16_000_000;
pub const MAX_TEXT: usize = 1024 * 1024;
pub const HISTORY_LIMIT: i64 = 500;
mod history;
pub use history::{Impact, MAX_HISTORY, MIB, Usage};

#[derive(Default)]
pub struct SearchCache {
    // Clip ids are immutable and never reused. Each cache belongs to a single
    // history view. Never retain a plaintext search index on disk.
    values: std::collections::HashMap<i64, String>,
    bytes: usize,
}
impl SearchCache {
    fn remember(&mut self, id: i64, value: String) {
        if self.bytes + value.len() <= 12 * 1024 * 1024 {
            self.bytes += value.len();
            self.values.insert(id, value);
        }
    }
}
// One reader owns the SQLite snapshot. Distribute only bounded batches of
// encrypted bytes to a short-lived pool, then merge in exact recency order.
enum Pending {
    Matched(bool),
    Encrypted(Vec<u8>),
}
fn flush_batch(
    batch: &mut Vec<(EntryKey, Pending)>,
    cache: &mut SearchCache,
    needle: &str,
    pool: &mut Option<rayon::ThreadPool>,
    keys: &mut Vec<EntryKey>,
) -> Result<()> {
    use rayon::prelude::*;
    let pending: Vec<_> = batch
        .iter()
        .filter_map(|(_, item)| match item {
            Pending::Encrypted(bytes) => Some(bytes.as_slice()),
            _ => None,
        })
        .collect();
    let mut decoded = if pending.len() >= 12 {
        if pool.is_none() {
            let threads = std::thread::available_parallelism()
                .map_or(2, usize::from)
                .min(4);
            *pool = Some(
                rayon::ThreadPoolBuilder::new()
                    .num_threads(threads)
                    .build()?,
            );
        }
        pool.as_ref().unwrap().install(|| {
            pending
                .par_iter()
                .map(|bytes| normalize(bytes))
                .collect::<Result<Vec<_>>>()
        })?
    } else {
        pending
            .into_iter()
            .map(normalize)
            .collect::<Result<Vec<_>>>()?
    }
    .into_iter();
    for (key, item) in batch.drain(..) {
        let hit = match item {
            Pending::Matched(hit) => hit,
            Pending::Encrypted(_) => {
                let value = decoded.next().unwrap();
                let hit = value.contains(needle);
                cache.remember(key.id, value);
                hit
            }
        };
        if hit {
            keys.push(key);
        }
    }
    Ok(())
}
fn normalize(encrypted: &[u8]) -> Result<String> {
    let text = protect(encrypted, false)?;
    Ok(std::str::from_utf8(&text)?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase())
}
const THUMB: u32 = 88;

pub fn profile_dir(root: &Path) -> PathBuf {
    root.join("DeskTwill")
}

fn database_path(dir: &Path) -> PathBuf {
    dir.join("desktwill.sqlite3")
}

fn protect(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr().cast_mut(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    // No machine-wide flag, no prompts. Windows owns the output until LocalFree.
    unsafe {
        let success = if encrypt {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        ensure!(
            success != 0 && !output.pbData.is_null(),
            "无法处理当前用户的加密数据"
        );
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        LocalFree(output.pbData.cast());
        Ok(bytes)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum LimitChange {
    NeedsConfirmation(i64),
    Applied(i64),
}

pub enum Clip {
    Text(String),
    Image(Bitmap),
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Text,
    Images,
    Notes,
}

#[derive(Clone, Copy)]
pub struct EntryKey {
    pub id: i64,
    pub pinned: bool,
}

pub struct Entry {
    pub title: String,
    pub time: String,
    pub thumbnail: Option<Bitmap>,
}

pub struct Store(Connection, std::cell::OnceCell<Vec<u8>>);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginRelease {
    pub version: String,
    pub published: String,
    pub changes: String,
    pub installed_on: Option<String>,
    pub was_installed: bool,
    pub sequence: Option<u32>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReleaseNote {
    pub sequence: u32,
    pub version: semver::Version,
    pub published: String,
    pub changes: String,
    pub sha256: String,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        ensure!(dir.is_absolute(), "本地数据目录不可用");
        std::fs::create_dir_all(dir)?;
        let mut db = Connection::open(database_path(dir))?;
        db.busy_timeout(Duration::from_millis(500))?;
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA secure_delete = ON;")?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        match tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i32>(0))? {
            0 => tx.execute_batch(
                "CREATE TABLE preferences (
                    id INTEGER PRIMARY KEY CHECK(id = 1),
                    enabled INTEGER NOT NULL DEFAULT 0,
                    generation INTEGER NOT NULL DEFAULT 0
                 );
                 INSERT INTO preferences(id) VALUES(1);
                 CREATE TABLE notes (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    body BLOB NOT NULL,
                    pinned INTEGER NOT NULL DEFAULT 0,
                    updated INTEGER NOT NULL DEFAULT (unixepoch())
                 );
                 CREATE INDEX recent_notes ON notes(pinned DESC, updated DESC, id DESC);
                 CREATE TABLE clips (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    payload BLOB NOT NULL,
                    preview BLOB NOT NULL,
                    width INTEGER NOT NULL,
                    height INTEGER NOT NULL,
                    created INTEGER NOT NULL DEFAULT (unixepoch())
                 );
                 PRAGMA user_version = 1;",
            )?,
            1 => (),
            _ => anyhow::bail!("请升级 DeskTwill 后再打开本地数据"),
        }
        // Additive, so an existing v1 profile remains usable with the previous binary.
        // Old rows tie at zero and retain their original id order. A separate
        // sequence keeps preview/selection ids stable even within one second.
        if !tx.column_exists(None, "clips", "recency")? {
            tx.execute_batch("ALTER TABLE clips ADD COLUMN recency INTEGER NOT NULL DEFAULT 0;")?;
        }
        // Include image dimensions in the ordered index so search never reads
        // image blobs. Upgrade the index once on profiles created before this change.
        if tx.query_row(
            "SELECT count(*) FROM pragma_index_info('recent_clips')",
            [],
            |r| r.get::<_, i64>(0),
        )? == 2
        {
            tx.execute_batch("DROP INDEX recent_clips")?;
        }
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS recent_clips ON clips(recency DESC, id DESC, width, height);
             CREATE TABLE IF NOT EXISTS plugin_packages (
                 id TEXT PRIMARY KEY, version TEXT NOT NULL, manifest TEXT NOT NULL,
                 module BLOB NOT NULL, enabled INTEGER NOT NULL DEFAULT 1
             );
             CREATE TABLE IF NOT EXISTS plugin_releases (
                 id TEXT NOT NULL, version TEXT NOT NULL, published TEXT NOT NULL,
                 changes TEXT NOT NULL, installed_at INTEGER, was_installed INTEGER NOT NULL DEFAULT 1,
                 sequence INTEGER, PRIMARY KEY(id, version)
             );
             CREATE TABLE IF NOT EXISTS app_options (
            name TEXT PRIMARY KEY, value TEXT NOT NULL
        );",
        )?;
        // The earlier table contained only real local installs, even for legacy
        // packages whose installation dates were unknown.
        if !tx.column_exists(None, "plugin_releases", "was_installed")? {
            tx.execute_batch(
                "ALTER TABLE plugin_releases ADD COLUMN was_installed INTEGER NOT NULL DEFAULT 1;
                 ALTER TABLE plugin_releases ADD COLUMN sequence INTEGER;",
            )?;
        }
        history::initialize(&tx)?;
        tx.commit()?;
        Ok(Self(db, Default::default()))
    }

    pub fn option(&self, name: &str) -> Result<Option<String>> {
        Ok(self
            .0
            .query_row("SELECT value FROM app_options WHERE name=?1", [name], |r| {
                r.get(0)
            })
            .optional()?)
    }

    pub fn put(&self, name: &str, value: &str) -> Result<()> {
        self.0.execute(
            "INSERT OR REPLACE INTO app_options(name,value) VALUES(?1,?2)",
            params![name, value],
        )?;
        Ok(())
    }

    pub fn limit(&self) -> Result<i64> {
        Self::read_limit(&self.0, false)
    }

    // Keep code out of the startup query. No per-plugin paths or file extraction.
    pub fn packages(&self) -> Result<Vec<(String, String, String, bool)>> {
        let mut query = self
            .0
            .prepare("SELECT id,version,manifest,enabled FROM plugin_packages")?;
        Ok(query
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }

    pub fn module(&self, id: &str, version: &str) -> Result<Vec<u8>> {
        Ok(self.0.query_row(
            "SELECT module FROM plugin_packages WHERE id=?1 AND version=?2 AND enabled AND length(module)<=1048576",
            [id, version], |r| r.get(0),
        )?)
    }

    // Backfill the installed manifest on migration. Built-in tools also keep their
    // release notes across host upgrades. Never invent an installation timestamp.
    pub fn remember_release(
        &self,
        id: &str,
        version: &str,
        published: &str,
        changes: &str,
    ) -> Result<()> {
        self.0.execute(
            "INSERT INTO plugin_releases(id,version,published,changes) VALUES(?1,?2,?3,?4)
             ON CONFLICT(id,version) DO NOTHING",
            params![id, version, published, changes],
        )?;
        Ok(())
    }

    pub fn needs_history(&self, id: &str, version: &str) -> Result<bool> {
        Ok(self.0.query_row(
            "SELECT sequence IS NULL FROM plugin_releases WHERE id=?1 AND version=?2",
            [id, version],
            |row| row.get(0),
        )?)
    }

    pub fn plugin_history(&self, id: &str) -> Result<Vec<PluginRelease>> {
        let mut query = self.0.prepare(
            "SELECT version,published,changes,date(installed_at,'unixepoch','localtime'),was_installed,sequence
             FROM plugin_releases WHERE id=?1",
        )?;
        let mut releases = query
            .query_map([id], |row| {
                Ok(PluginRelease {
                    version: row.get(0)?,
                    published: row.get(1)?,
                    changes: row.get(2)?,
                    installed_on: row.get(3)?,
                    was_installed: row.get(4)?,
                    sequence: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        releases.sort_by_cached_key(|r| std::cmp::Reverse(semver::Version::parse(&r.version).ok()));
        Ok(releases)
    }

    fn write_releases(
        tx: &rusqlite::Transaction<'_>,
        id: &str,
        notes: &[ReleaseNote],
        installing: bool,
    ) -> Result<()> {
        // Never turn a downloaded note into an install event. Preserve the
        // original snapshot and timestamp on repeated imports and reinstalls.
        let mut insert = tx.prepare(
            "INSERT INTO plugin_releases(id,version,published,changes,sequence,was_installed,installed_at)
             VALUES(?1,?2,?3,?4,?5,?6,CASE WHEN ?6 THEN unixepoch() END)
             ON CONFLICT(id,version) DO UPDATE SET
                sequence=excluded.sequence,
                installed_at=CASE WHEN was_installed THEN installed_at ELSE excluded.installed_at END,
                was_installed=max(was_installed,excluded.was_installed)
             WHERE sequence IS NULL OR (excluded.was_installed AND NOT was_installed)"
        )?;
        for (index, note) in notes.iter().enumerate() {
            let installed = installing && index + 1 == notes.len();
            insert.execute(params![
                id,
                note.version.to_string(),
                note.published,
                note.changes,
                note.sequence,
                installed
            ])?;
        }
        Ok(())
    }

    pub fn complete_history(&self, id: &str, notes: &[ReleaseNote]) -> Result<()> {
        let version = notes.last().context("没有更新日志")?.version.to_string();
        let tx = self.0.unchecked_transaction()?;
        ensure!(tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM plugin_packages WHERE id=?1 AND version=?2)",
            params![id, version],
            |row| row.get::<_, bool>(0)
        )?);
        Self::write_releases(&tx, id, notes, false)?;
        tx.commit()?;
        Ok(())
    }

    // The validated module, manifest and entire release history commit together.
    // Don't resurrect an uninstall or overwrite a concurrent upgrade.
    pub fn install_package(
        &self,
        id: &str,
        notes: &[ReleaseNote],
        manifest: &str,
        module: &[u8],
        previous: Option<&str>,
    ) -> Result<()> {
        let version = notes.last().context("没有更新日志")?.version.to_string();
        let tx = self.0.unchecked_transaction()?;
        if let Some(old) = previous {
            ensure!(tx.execute(
                "UPDATE plugin_packages SET version=?2,manifest=?3,module=?4 WHERE id=?1 AND version=?5",
                params![id, version, manifest, module, old],
            )? == 1);
        } else {
            tx.execute(
                "INSERT INTO plugin_packages(id,version,manifest,module) VALUES(?1,?2,?3,?4)",
                params![id, version, manifest, module],
            )?;
        }
        Self::write_releases(&tx, id, notes, true)?;
        tx.commit()?;
        Ok(())
    }

    pub fn set_package_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        ensure!(
            self.0.execute(
                "UPDATE plugin_packages SET enabled=?2 WHERE id=?1",
                params![id, enabled]
            )? == 1
        );
        Ok(())
    }

    pub fn uninstall_package(&self, id: &str, version: &str) -> Result<()> {
        ensure!(
            self.0.execute(
                "DELETE FROM plugin_packages WHERE id=?1 AND version=?2",
                [id, version]
            )? == 1
        );
        Ok(())
    }

    fn read_limit(conn: &Connection, image: bool) -> Result<i64> {
        Ok(conn.query_row(
            "SELECT max_entries FROM clip_capacity WHERE image=?1",
            [image],
            |r| r.get(0),
        )?)
    }

    pub fn recording(&self) -> Result<Option<i64>> {
        Ok(self
            .0
            .query_row(
                "SELECT generation FROM preferences WHERE enabled=1",
                [],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn set_recording(&self, enabled: bool) -> Result<()> {
        self.0.execute(
            "UPDATE preferences SET enabled=?1, generation=generation+1",
            [enabled],
        )?;
        Ok(())
    }

    pub fn clear(&mut self) -> Result<()> {
        let tx = self.0.transaction()?;
        tx.execute_batch("UPDATE preferences SET generation=generation+1; DELETE FROM clips;")?;
        tx.commit()?;
        Ok(())
    }

    // Only touch metadata after a successful full-entry copy. A paused,
    // deleted or cleared entry must never be recreated by a late copy.
    pub fn reuse(&self, id: i64) -> Result<bool> {
        Self::promote(&self.0, id)
    }

    fn promote(db: &Connection, id: i64) -> Result<bool> {
        // No write or list refresh for another copy of the head within the
        // timestamp's resolution. A different row must still move immediately.
        Ok(db.execute(
            "UPDATE clips SET recency=(SELECT max(recency)+1 FROM clips), created=unixepoch()
             WHERE id=?1 AND (SELECT enabled FROM preferences)
             AND (created<>unixepoch() OR id<>(SELECT id FROM clips ORDER BY recency DESC,id DESC LIMIT 1))",
            [id],
        )? != 0)
    }

    // A sequence captured before pause/clear may still be encoding on another thread.
    pub fn record(&mut self, generation: i64, clip: Clip) -> Result<bool> {
        let (data, preview, w, h) = match clip {
            Clip::Text(text) => {
                ensure!(text.len() <= MAX_TEXT);
                if text.trim().is_empty() {
                    return Ok(false);
                }
                let preview =
                    text.as_bytes()[..text.floor_char_boundary(256.min(text.len()))].to_owned();
                (text.into_bytes(), preview, 0, 0)
            }
            Clip::Image(image) => {
                let (w, h) = (image.width, image.height);
                ensure!(w > 0 && h > 0 && w as u64 * h as u64 <= MAX_PIXELS);
                let mut rgba = image::RgbaImage::from_raw(w, h, image.bytes)
                    .ok_or_else(|| anyhow::anyhow!("图片数据不完整"))?;
                // A small, fixed-size BGRA canvas avoids decoding full images for the list.
                let scale = THUMB as f32 / w.max(h) as f32;
                let sw = ((w as f32 * scale).round() as u32).clamp(1, THUMB);
                let sh = ((h as f32 * scale).round() as u32).clamp(1, THUMB);
                let small = image::imageops::thumbnail(&rgba, sw, sh);
                let mut preview = image::RgbaImage::new(THUMB, THUMB);
                image::imageops::replace(
                    &mut preview,
                    &small,
                    ((THUMB - sw) / 2).into(),
                    ((THUMB - sh) / 2).into(),
                );
                for px in rgba.pixels_mut() {
                    px.0.swap(0, 2);
                }
                let mut data = Vec::new();
                PngEncoder::new(&mut data).write_image(&rgba, w, h, ExtendedColorType::Rgba8)?;
                (data, preview.into_raw(), w, h)
            }
        };
        let tag = self.tag(&data)?;
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !tx.query_row(
            "SELECT enabled AND generation=?1 FROM preferences",
            [generation],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(false);
        }
        let existing = {
            let mut candidates=tx.prepare_cached(
                "SELECT id,payload FROM clips WHERE (tag=?1 OR tag IS NULL) AND width=?2 AND height=?3 ORDER BY recency DESC,id DESC")?;
            let mut rows = candidates.query(params![tag, w, h])?;
            let mut found = None;
            while let Some(row) = rows.next()? {
                if protect(row.get_ref(1)?.as_blob()?, false).is_ok_and(|old| old == data) {
                    found = Some(row.get::<_, i64>(0)?);
                    break;
                }
            }
            found
        };
        let changed = if let Some(id) = existing {
            Self::promote(&tx, id)?
        } else {
            let payload = protect(&data, true)?;
            let preview = protect(&preview, true)?;
            tx.execute(
                "INSERT INTO clips(payload,preview,width,height,recency,tag)
                 VALUES(?1,?2,?3,?4,(SELECT coalesce(max(recency),0)+1 FROM clips),?5)",
                params![payload, preview, w, h, tag],
            )?;
            Self::trim(&tx, w > 0, Self::read_limit(&tx, w > 0)?)?;
            true
        };
        tx.commit()?;
        Ok(changed)
    }

    // Keep only ordered keys. Unfiltered notes can use the covering recent_notes
    // index without reading, decrypting or retaining a single note body.
    #[cfg(test)]
    pub fn index(&self, filter: Filter, query: &str) -> Result<Vec<EntryKey>> {
        self.search(filter, query, &mut SearchCache::default(), || false, |_| {})
    }
    pub fn search(
        &self,
        filter: Filter,
        query: &str,
        cache: &mut SearchCache,
        cancelled: impl Fn() -> bool,
        mut partial: impl FnMut(&[EntryKey]),
    ) -> Result<Vec<EntryKey>> {
        let needle = query.trim().to_lowercase();
        let searching = !needle.is_empty();
        let sql = if filter == Filter::Notes {
            let columns = if searching { ",body,0,0" } else { "" };
            format!(
                "SELECT id,pinned{columns} FROM notes ORDER BY pinned DESC, updated DESC, id DESC"
            )
        } else {
            let condition = match filter {
                Filter::Images => "WHERE width>0",
                Filter::Text => "WHERE width=0",
                _ => "",
            };
            let columns = if searching { ",NULL,width,height" } else { "" };
            format!("SELECT id,0{columns} FROM clips {condition} ORDER BY recency DESC, id DESC")
        };
        let mut statement = self.0.prepare_cached(&sql)?;
        let mut rows = statement.query([])?;
        let mut keys = Vec::new();
        let mut batch = Vec::new();
        let mut bytes = 0;
        let mut pool = None;
        let mut sent = false;
        while let Some(row) = rows.next()? {
            if cancelled() {
                return Ok(Vec::new());
            }
            let key = EntryKey {
                id: row.get(0)?,
                pinned: row.get(1)?,
            };
            if !searching {
                keys.push(key);
                continue;
            }
            let width: u32 = row.get(3)?;
            let item = if width != 0 {
                Pending::Matched(
                    format!("图片  {width} × {}", row.get::<_, u32>(4)?).contains(&needle),
                )
            } else if filter == Filter::Notes {
                Pending::Matched(normalize(row.get_ref(2)?.as_blob()?)?.contains(&needle))
            } else if let Some(value) = cache.values.get(&key.id) {
                Pending::Matched(value.contains(&needle))
            } else {
                let data: Vec<u8> = self
                    .0
                    .prepare_cached("SELECT payload FROM clips WHERE id=?1")?
                    .query_row([key.id], |r| r.get(0))?;
                bytes += data.len();
                Pending::Encrypted(data)
            };
            batch.push((key, item));
            if batch.len() >= 64 || bytes >= 1024 * 1024 {
                flush_batch(&mut batch, cache, &needle, &mut pool, &mut keys)?;
                bytes = 0;
                if !sent && !keys.is_empty() {
                    partial(&keys);
                    sent = true;
                }
            }
        }
        flush_batch(&mut batch, cache, &needle, &mut pool, &mut keys)?;
        Ok(keys)
    }

    pub fn preview(&self, filter: Filter, id: i64) -> Result<Entry> {
        let sql = if filter == Filter::Notes {
            "SELECT body,0,0,strftime('%m-%d %H:%M',updated,'unixepoch','localtime') FROM notes WHERE id=?1"
        } else {
            "SELECT preview,width,height,strftime('%m-%d %H:%M',created,'unixepoch','localtime') FROM clips WHERE id=?1"
        };
        let mut statement = self.0.prepare_cached(sql)?;
        let mut rows = statement.query([id])?;
        let row = rows.next()?.context("记录已删除")?;
        let bytes = protect(row.get_ref(0)?.as_blob()?, false)?;
        let width: u32 = row.get(1)?;
        let height: u32 = row.get(2)?;
        let (title, thumbnail) = if width == 0 {
            let mut title = String::new();
            for word in std::str::from_utf8(&bytes)?.split_whitespace() {
                if !title.is_empty() {
                    title.push(' ');
                }
                let n = word.floor_char_boundary(256 - title.len());
                title.push_str(&word[..n]);
                if n < word.len() || title.len() >= 256 {
                    break;
                }
            }
            (title, None)
        } else {
            ensure!(bytes.len() == (THUMB * THUMB * 4) as usize);
            (
                format!("图片  {width} × {height}"),
                Some(Bitmap {
                    width: THUMB,
                    height: THUMB,
                    bytes,
                }),
            )
        };
        Ok(Entry {
            title,
            time: row.get(3)?,
            thumbnail,
        })
    }

    pub fn reader(dir: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(
            database_path(dir),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.busy_timeout(Duration::from_millis(500))?;
        Ok(Self(db, Default::default()))
    }

    pub fn load_clip(dir: &Path, id: i64) -> Result<Clip> {
        Self::reader(dir)?.clip(id)
    }

    pub fn clip(&self, id: i64) -> Result<Clip> {
        let (data, w, h): (Vec<u8>, u32, u32) = self.0.query_row(
            "SELECT payload,width,height FROM clips WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        let data = protect(&data, false)?;
        if w == 0 {
            Ok(Clip::Text(String::from_utf8(data)?))
        } else {
            ensure!(w as u64 * h as u64 <= MAX_PIXELS);
            let mut image =
                image::load_from_memory_with_format(&data, image::ImageFormat::Png)?.into_rgba8();
            ensure!(image.dimensions() == (w, h));
            for px in image.pixels_mut() {
                px.0.swap(0, 2);
            }
            Ok(Clip::Image(Bitmap {
                width: w,
                height: h,
                bytes: image.into_raw(),
            }))
        }
    }

    pub fn note(&self, id: i64) -> Result<String> {
        let data: Vec<u8> = self
            .0
            .query_row("SELECT body FROM notes WHERE id=?1", [id], |r| r.get(0))?;
        Ok(String::from_utf8(protect(&data, false)?)?)
    }

    pub fn save_note(&self, id: Option<i64>, text: &str) -> Result<i64> {
        ensure!(!text.trim().is_empty(), "便签不能为空");
        let body = protect(text.as_bytes(), true)?;
        if let Some(id) = id {
            ensure!(
                self.0.execute(
                    "UPDATE notes SET body=?1,updated=unixepoch() WHERE id=?2",
                    params![body, id]
                )? == 1
            );
            Ok(id)
        } else {
            self.0
                .execute("INSERT INTO notes(body) VALUES(?1)", [body])?;
            Ok(self.0.last_insert_rowid())
        }
    }

    pub fn toggle_pin(&self, id: i64) -> Result<()> {
        ensure!(
            self.0
                .execute("UPDATE notes SET pinned=NOT pinned WHERE id=?1", [id])?
                == 1
        );
        Ok(())
    }

    pub fn delete(&self, notes: bool, id: i64) -> Result<()> {
        self.0.execute(
            if notes {
                "DELETE FROM notes WHERE id=?1"
            } else {
                "DELETE FROM clips WHERE id=?1"
            },
            [id],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_is_independent_and_never_adopts_a_sibling_database() -> Result<()> {
        let root = tempfile::tempdir()?;
        let other = root.path().join("OtherApp");
        let previous = Store::open(&other)?;
        previous.save_note(None, "私有便签")?;
        previous.set_recording(true)?;
        std::fs::write(other.join("theme.txt"), "dark")?;
        let dir = profile_dir(root.path());
        assert_eq!(dir, root.path().join("DeskTwill"));
        let current = Store::open(&dir)?;
        assert!(dir.join("desktwill.sqlite3").is_file());
        assert!(current.recording()?.is_none());
        assert_eq!(current.index(Filter::Notes, "")?.len(), 0);
        assert_eq!(previous.index(Filter::Notes, "")?.len(), 1);
        Ok(())
    }

    #[test]
    fn failed_release_note_rolls_back_the_entire_plugin_update() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        let manifest = r#"{"published":"2026-12-28","changes":"首次发布"}"#;
        let note = |patch| ReleaseNote {
            sequence: patch as u32 + 1,
            version: semver::Version::new(1, 0, patch),
            published: "2026-12-28".into(),
            changes: "发布说明".into(),
            sha256: "f".repeat(64),
        };
        db.install_package("test", &[note(0)], manifest, b"old", None)?;
        db.0.execute_batch(
            "CREATE TRIGGER refuse_log BEFORE INSERT ON plugin_releases WHEN NEW.version='1.0.2'
            BEGIN SELECT RAISE(ABORT,'log write failed'); END;",
        )?;
        assert!(
            db.install_package(
                "test",
                &[note(0), note(1), note(2)],
                manifest,
                b"new",
                Some("1.0.0")
            )
            .is_err()
        );
        assert!(
            db.install_package(
                "second",
                &[note(0), note(1), note(2)],
                manifest,
                b"new",
                None
            )
            .is_err()
        );
        assert_eq!(db.packages()?.len(), 1);
        assert_eq!(db.module("test", "1.0.0")?, b"old");
        let log = db.plugin_history("test")?;
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].version, "1.0.0");
        assert!(db.plugin_history("second")?.is_empty());
        Ok(())
    }

    #[test]
    fn notes_and_images_survive_reopening_and_history_is_opt_in() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path().join("示例数据");
        let mut db = Store::open(&dir)?;
        assert_eq!(db.recording()?, None);
        assert!(!db.record(0, Clip::Text("未开启".into()))?);
        assert!(db.save_note(None, "   ").is_err());
        let id = db.save_note(None, "编辑前")?;
        let text = "本地便签\n第二行🙂";
        assert_eq!(db.save_note(Some(id), text)?, id);
        db.toggle_pin(id)?;
        db.save_note(None, "另一条")?;
        db.set_recording(true)?;
        let generation = db.recording()?.unwrap();
        let image = Bitmap {
            width: 2,
            height: 1,
            bytes: vec![13, 14, 15, 255, 4, 7, 10, 255],
        };
        assert!(db.record(generation, Clip::Image(image.clone()))?);
        assert!(db.record(generation, Clip::Text("测试内容".into()))?);
        let first = db.index(Filter::Text, "")?[0].id;
        db.record(generation, Clip::Text("测试内容".into()))?;
        assert_eq!(db.index(Filter::Text, "")?[0].id, first);
        drop(db);
        let mut db = Store::open(&dir)?;
        assert_eq!(db.recording()?, Some(generation));
        assert_eq!(db.index(Filter::All, "")?.len(), 2);
        let images = db.index(Filter::Images, "")?;
        assert_eq!(images.len(), 1);
        assert!(
            db.preview(Filter::Images, images[0].id)?
                .thumbnail
                .is_some()
        );
        let Clip::Image(copy) = db.clip(images[0].id)? else {
            panic!()
        };
        assert_eq!(image.bytes, copy.bytes);
        let texts = db.index(Filter::Text, "")?;
        let Clip::Text(copy) = db.clip(texts[0].id)? else {
            panic!()
        };
        assert_eq!(copy, "测试内容");
        db.delete(false, texts[0].id)?;
        assert_eq!(db.index(Filter::All, "")?.len(), 1);
        db.clear()?;
        assert!(!db.record(generation, Clip::Text("清空前已开始处理".into()))?);
        let next = db.recording()?.unwrap();
        db.set_recording(false)?;
        assert!(!db.record(next, Clip::Text("已暂停".into()))?);
        assert_eq!(db.index(Filter::All, "")?.len(), 0);
        let notes = db.index(Filter::Notes, "")?;
        assert_eq!(notes.len(), 2);
        assert!(notes[0].pinned);
        assert_eq!(db.note(id)?, text);
        let stored: Vec<u8> =
            db.0.query_row("SELECT body FROM notes WHERE id=?1", [id], |r| r.get(0))?;
        assert!(!stored.windows(text.len()).any(|v| v == text.as_bytes()));
        db.delete(true, id)?;
        assert!(db.note(id).is_err());
        Ok(())
    }

    #[test]
    fn reuse_keeps_identity_and_only_matches_complete_contents() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Store::open(dir.path())?;
        db.set_recording(true)?;
        let g = db.recording()?.unwrap();
        let text = |end| Clip::Text(format!("{}{}", "相同预览".repeat(30), end));
        let image = |alpha| {
            Clip::Image(Bitmap {
                width: 1,
                height: 1,
                bytes: vec![15, 26, 37, alpha],
            })
        };
        db.record(g, text('甲'))?;
        db.record(g, image(127))?;
        db.record(g, text('乙'))?;
        db.record(g, image(255))?;
        let order = |db: &Store| -> Result<Vec<i64>> {
            Ok(db.index(Filter::All, "")?.iter().map(|k| k.id).collect())
        };
        let ids = order(&db)?;
        assert_eq!(ids.len(), 4);
        db.0.execute("UPDATE clips SET created=0", [])?;
        assert!(db.record(g, text('甲'))?);
        assert_eq!(order(&db)?, [ids[3], ids[0], ids[1], ids[2]]);
        assert_eq!(db.index(Filter::Text, "相同预览")?[0].id, ids[3]);
        assert!(db.record(g, image(127))?);
        assert_eq!(db.index(Filter::Images, "")?[0].id, ids[2]);
        assert!(db.reuse(ids[1])?);
        db.0.execute("UPDATE clips SET created=0 WHERE id=?1", [ids[1]])?;
        assert!(db.reuse(ids[1])?);
        let db = Store::open(dir.path())?;
        assert_eq!(order(&db)?, [ids[1], ids[2], ids[3], ids[0]]);
        let updated: i64 =
            db.0.query_row("SELECT count(*) FROM clips WHERE created>0", [], |r| {
                r.get(0)
            })?;
        assert_eq!(updated, 3);
        db.set_recording(false)?;
        assert!(!db.reuse(ids[0])?);
        assert_eq!(order(&db)?[0], ids[1]);
        db.set_recording(true)?;
        db.delete(false, ids[0])?;
        assert!(!db.reuse(ids[0])?);
        Ok(())
    }

    #[test]
    fn legacy_history_and_both_limit_paths_respect_last_use() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Store::open(dir.path())?;
        db.set_recording(true)?;
        let g = db.recording()?.unwrap();
        for i in 0..26 {
            db.record(g, Clip::Text(format!("记录 {i}")))?;
        }
        let ids = db.index(Filter::All, "")?;
        db.0.execute_batch("DROP INDEX recent_clips; DROP INDEX clip_by_type; ALTER TABLE clips DROP COLUMN recency;")?;
        drop(db);
        let mut db = Store::open(dir.path())?;
        assert_eq!(db.index(Filter::All, "")?[0].id, ids[0].id);
        assert!(db.reuse(ids[25].id)?);
        assert_eq!(db.set_limit(25, 1)?, LimitChange::Applied(1));
        assert!(db.clip(ids[24].id).is_err());
        assert!(db.record(g, Clip::Text("记录 2".into()))?);
        assert_eq!(db.index(Filter::All, "")?.len(), 25);
        db.record(g, Clip::Text("新内容".into()))?;
        assert!(db.clip(ids[22].id).is_err());
        let after = db.index(Filter::All, "")?;
        assert_eq!(after.len(), 25);
        assert_eq!(after[1].id, ids[23].id);
        assert_eq!(after[2].id, ids[25].id);
        Ok(())
    }

    #[test]
    fn limit_is_shared_by_connections_and_search_is_read_only() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut first = Store::open(dir.path())?;
        let mut worker = Store::open(dir.path())?;
        let note = first.save_note(None, "中文 Test")?;
        first.set_recording(true)?;
        let g = worker.recording()?.unwrap();
        for i in 0..30 {
            worker.record(g, Clip::Text(format!("{}-{i}", "长".repeat(100))))?;
        }
        assert_eq!(first.excess(25)?, 5);
        assert_eq!(first.set_limit(50, 0)?, LimitChange::Applied(0));
        assert_eq!(first.set_limit(25, 0)?, LimitChange::NeedsConfirmation(5));
        assert_eq!(worker.limit()?, 50);
        assert_eq!(worker.index(Filter::All, "")?.len(), 30);
        worker.record(g, Clip::Text("arrived during confirmation".into()))?;
        assert_eq!(first.set_limit(25, 5)?, LimitChange::NeedsConfirmation(6));
        assert_eq!(worker.index(Filter::All, "")?.len(), 31);
        assert_eq!(first.set_limit(25, 6)?, LimitChange::Applied(6));
        assert_eq!(first.set_limit(100, 0)?, LimitChange::Applied(0));
        assert_eq!(first.set_limit(25, 0)?, LimitChange::Applied(0));
        assert_eq!(worker.index(Filter::All, "")?.len(), 25);
        assert!(first.set_limit(0, 0).is_err());
        worker.record(g, Clip::Text("new".into()))?;
        assert_eq!(first.index(Filter::All, "")?.len(), 25);
        assert_eq!(first.index(Filter::All, "长-29")?.len(), 1);
        assert_eq!(first.index(Filter::Notes, "test")?[0].id, note);
        assert_eq!(first.note(note)?, "中文 Test");
        Ok(())
    }

    #[test]
    fn newest_first_bounded_history_and_full_index() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Store::open(dir.path())?;
        db.set_recording(true)?;
        let generation = db.recording()?.unwrap();
        for i in 0..=HISTORY_LIMIT {
            assert!(db.record(generation, Clip::Text(format!("第 {i} 条")))?);
        }
        let items = db.index(Filter::Text, "")?;
        assert_eq!(items.len(), HISTORY_LIMIT as usize);
        assert_eq!(db.index(Filter::All, "第")?.len(), items.len());
        assert_eq!(
            db.preview(Filter::Text, items[0].id)?.title,
            format!("第 {HISTORY_LIMIT} 条")
        );
        assert_eq!(
            db.preview(Filter::All, items.last().unwrap().id)?.title,
            "第 1 条"
        );
        Ok(())
    }

    #[test]
    fn note_index_is_complete_and_preview_decryption_is_lazy() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        let first = db.save_note(None, "置顶\n便签")?;
        db.toggle_pin(first)?;
        for n in 0..40 {
            db.save_note(None, &format!("日期 {n}"))?;
        }
        assert_eq!(db.index(Filter::Notes, "日期")?.len(), 40);
        // An unreadable off-screen body must not hide other entries.
        db.0.execute("INSERT INTO notes(body) VALUES(x'00')", [])?;
        let keys = db.index(Filter::Notes, "")?;
        assert_eq!(keys.len(), 42);
        assert_eq!(keys[0].id, first);
        assert_eq!(db.preview(Filter::Notes, first)?.title, "置顶 便签");
        assert!(db.preview(Filter::Notes, keys[1].id).is_err());
        Ok(())
    }

    #[test]
    fn unsupported_schema_and_invalid_directory_are_never_replaced() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("desktwill.sqlite3");
        Connection::open(&path)?.execute_batch("PRAGMA user_version=42;")?;
        assert!(Store::open(dir.path()).is_err());
        assert!(Store::open(&path).is_err());
        assert!(Store::open(Path::new("relative")).is_err());
        let version: i32 =
            Connection::open(path)?.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        assert_eq!(version, 42);
        Ok(())
    }
}
#[cfg(test)]
pub(crate) mod lab;
