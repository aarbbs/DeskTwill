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
mod classify;
mod history;
mod privacy;
pub use history::{Impact, MAX_HISTORY, MIB, Usage};
pub use privacy::{Guard, Session, valid_account};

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
    Code,
    Links,
    Private,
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
    pub protected: bool,
}

pub struct Store(Connection, std::cell::OnceCell<Vec<u8>>, Session);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginRelease {
    pub version: String,
    pub published: String,
    pub changes: String,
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
        if !tx.column_exists(None, "clips", "kind")? {
            tx.execute_batch("ALTER TABLE clips ADD COLUMN kind TEXT NOT NULL DEFAULT '';")?;
        }
        // Include image dimensions in the ordered index so search never reads
        // image blobs. Upgrade the index once on profiles created before this change.
        if tx.query_row(
            "SELECT count(*) FROM pragma_index_info('recent_clips')",
            [],
            |r| r.get::<_, i64>(0),
        )? != 5
        {
            tx.execute_batch("DROP INDEX IF EXISTS recent_clips")?;
        }
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS recent_clips ON clips(recency DESC, id DESC, width, height, kind);
             CREATE TRIGGER IF NOT EXISTS clip_annotated AFTER UPDATE OF preview ON clips BEGIN
                 UPDATE clip_capacity SET bytes=bytes+length(new.preview)-length(old.preview) WHERE image=0;
             END;
             CREATE TABLE IF NOT EXISTS plugin_releases (
                 id TEXT NOT NULL, version TEXT NOT NULL, published TEXT NOT NULL,
                 changes TEXT NOT NULL, PRIMARY KEY(id, version)
             );
             CREATE TABLE IF NOT EXISTS app_options (
            name TEXT PRIMARY KEY, value TEXT NOT NULL
        );",
        )?;
        history::initialize(&tx)?;
        tx.commit()?;
        Ok(Self(db, Default::default(), Session::default()))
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

    // Keep local release notes across upgrades even for disabled plugins.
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

    pub fn plugin_history(&self, id: &str) -> Result<Vec<PluginRelease>> {
        let mut query = self.0.prepare(
            "SELECT version,published,changes
             FROM plugin_releases WHERE id=?1",
        )?;
        let mut releases = query
            .query_map([id], |row| {
                Ok(PluginRelease {
                    version: row.get(0)?,
                    published: row.get(1)?,
                    changes: row.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        releases.sort_by_cached_key(|r| std::cmp::Reverse(semver::Version::parse(&r.version).ok()));
        Ok(releases)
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
        if !enabled {
            self.2.clear();
        }
        Ok(())
    }

    pub fn clear(&mut self) -> Result<()> {
        let tx = self.0.transaction()?;
        tx.execute_batch("UPDATE preferences SET generation=generation+1; DELETE FROM clips;")?;
        self.2.clear();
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
    #[cfg(test)]
    pub fn record(&mut self, generation: i64, clip: Clip) -> Result<bool> {
        self.record_source(generation, clip, "位图")
    }

    pub fn record_source(
        &mut self,
        generation: i64,
        clip: Clip,
        source: &'static str,
    ) -> Result<bool> {
        let kind;
        let (data, preview, w, h) = match clip {
            Clip::Text(text) => {
                ensure!(text.len() <= MAX_TEXT);
                if text.trim().is_empty() {
                    return Ok(false);
                }
                kind = classify::classify(&text);
                if classify::guarded(kind) && kind != classify::PERSONAL {
                    let blob = protect(text.as_bytes(), true)?;
                    // Serialize with pause / clear before publishing in memory.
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
                    self.2.push(kind, blob);
                    return Ok(true);
                }
                let preview = if kind == classify::PERSONAL {
                    b"******".to_vec()
                } else {
                    text.as_bytes()[..text.floor_char_boundary(256.min(text.len()))].to_owned()
                };
                (text.into_bytes(), preview, 0, 0)
            }
            Clip::Image(image) => {
                kind = source;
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
                "SELECT id,payload,kind FROM clips WHERE (tag=?1 OR tag IS NULL) AND width=?2 AND height=?3 ORDER BY recency DESC,id DESC")?;
            let mut rows = candidates.query(params![tag, w, h])?;
            let mut found = None;
            while let Some(row) = rows.next()? {
                if protect(row.get_ref(1)?.as_blob()?, false).is_ok_and(|old| old == data) {
                    let previous = row.get_ref(2)?.as_str()?;
                    found = Some((
                        row.get::<_, i64>(0)?,
                        previous != kind && previous != classify::MARKED,
                    ));
                    break;
                }
            }
            found
        };
        let changed = if let Some((id, updated)) = existing {
            if updated {
                tx.execute("UPDATE clips SET kind=?2 WHERE id=?1", params![id, kind])?;
            }
            Self::promote(&tx, id)? || updated
        } else {
            let payload = protect(&data, true)?;
            let preview = protect(&preview, true)?;
            tx.execute(
                "INSERT INTO clips(payload,preview,width,height,recency,tag,kind)
                 VALUES(?1,?2,?3,?4,(SELECT coalesce(max(recency),0)+1 FROM clips),?5,?6)",
                params![payload, preview, w, h, tag, kind],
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
        let classified = matches!(filter, Filter::Private | Filter::Links | Filter::Code);
        let sql = if filter == Filter::Notes {
            let columns = if searching { ",body,0,0" } else { "" };
            format!(
                "SELECT id,pinned{columns} FROM notes ORDER BY pinned DESC, updated DESC, id DESC"
            )
        } else {
            let condition = match filter {
                Filter::Images => "WHERE width>0",
                Filter::Text | Filter::Private | Filter::Links | Filter::Code => "WHERE width=0",
                _ => "",
            };
            let columns = if searching || classified {
                ",kind,width,height"
            } else {
                ""
            };
            format!("SELECT id,0{columns} FROM clips {condition} ORDER BY recency DESC, id DESC")
        };
        let mut statement = self.0.prepare_cached(&sql)?;
        let mut rows = statement.query([])?;
        let mut keys = if matches!(filter, Filter::All | Filter::Text | Filter::Private) {
            self.2.keys(&needle)
        } else {
            Vec::new()
        };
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
            let mut private_hit = None;
            if (classified || searching) && filter != Filter::Notes {
                let kind = row.get_ref(2)?.as_str()?;
                let kind = if kind.is_empty() && row.get::<_, u32>(3)? == 0 {
                    self.old_kind(key.id)?
                } else {
                    kind
                };
                let private = classify::guarded(kind);
                if match filter {
                    Filter::Private => !private,
                    Filter::Links => kind != classify::LINK,
                    Filter::Code => !kind.starts_with("code:"),
                    _ => false,
                } {
                    continue;
                }
                if searching && private {
                    private_hit = Some(classify::label(kind).contains(&needle));
                }
            }
            if !searching {
                keys.push(key);
                continue;
            }
            let width: u32 = row.get(3)?;
            let item = if let Some(hit) = private_hit {
                Pending::Matched(hit)
            } else if width != 0 {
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
        if id < 0 {
            return self.temporary_preview(id);
        }
        let sql = if filter == Filter::Notes {
            "SELECT body,0,0,strftime('%m-%d %H:%M',updated,'unixepoch','localtime'),'' FROM notes WHERE id=?1"
        } else {
            "SELECT preview,width,height,strftime('%m-%d %H:%M',created,'unixepoch','localtime'),kind FROM clips WHERE id=?1"
        };
        let mut statement = self.0.prepare_cached(sql)?;
        let mut rows = statement.query([id])?;
        let row = rows.next()?.context("记录已删除")?;
        let width: u32 = row.get(1)?;
        let height: u32 = row.get(2)?;
        let kind = row.get_ref(4)?.as_str()?;
        let kind = if filter != Filter::Notes && kind.is_empty() && width == 0 {
            self.old_kind(id)?
        } else {
            kind
        };
        let stamp: String = row.get(3)?;
        if classify::guarded(kind) {
            return Ok(Entry {
                title: format!("{} · ••••••", classify::label(kind)),
                time: stamp,
                thumbnail: None,
                protected: true,
            });
        }
        let bytes = protect(row.get_ref(0)?.as_blob()?, false)?;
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
            time: if filter == Filter::Notes {
                stamp
            } else {
                format!("{} · {stamp}", classify::label(kind))
            },
            thumbnail,
            protected: false,
        })
    }

    pub fn reader(dir: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(
            database_path(dir),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        db.busy_timeout(Duration::from_millis(500))?;
        Ok(Self(db, Default::default(), Session::default()))
    }

    pub fn clip(&self, id: i64) -> Result<Clip> {
        let (data, w, h, kind): (Vec<u8>, u32, u32, String) = self.0.query_row(
            "SELECT payload,width,height,kind FROM clips WHERE id=?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
        ensure!(!classify::guarded(&kind));
        let data = protect(&data, false)?;
        if w == 0 {
            let text = String::from_utf8(data)?;
            ensure!(!kind.is_empty() || !classify::guarded(classify::classify(&text)));
            Ok(Clip::Text(text))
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
        if !notes && id < 0 {
            self.2.remove(id);
            return Ok(());
        }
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
    fn opening_a_profile_leaves_retired_plugin_storage_untouched() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        // A fresh profile does not create the retired table. Simulate a previous
        // install with an opaque payload, then reopen and save a local release.
        db.0.execute_batch(
            "CREATE TABLE plugin_packages (id TEXT PRIMARY KEY, module BLOB NOT NULL);
             INSERT INTO plugin_packages VALUES ('old', x'012345');",
        )?;
        let note = db.save_note(None, "保留这条便签")?;
        drop(db);
        let db = Store::open(dir.path())?;
        db.remember_release("clipboard", "1.2.0", "2026-12-29", "更新")?;
        let payload: Vec<u8> = db.0.query_row(
            "SELECT module FROM plugin_packages WHERE id='old'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(payload, [0x01, 0x23, 0x45]);
        assert_eq!(db.note(note)?, "保留这条便签");
        Ok(())
    }

    #[test]
    fn local_plugin_history_survives_reopen_and_keeps_original_notes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = Store::open(dir.path())?;
        db.remember_release("notes", "1.0.9", "2026-12-28", "首次发布")?;
        db.remember_release("notes", "1.0.10", "2026-12-29", "更新")?;
        db.remember_release("notes", "1.0.9", "2026-12-29", "重复写入")?;
        drop(db);
        let db = Store::open(dir.path())?;
        let log = db.plugin_history("notes")?;
        assert_eq!(log.len(), 2);
        assert_eq!(log[0].version, "1.0.10");
        assert_eq!(log[1].changes, "首次发布");
        assert!(db.plugin_history("clipboard")?.is_empty());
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
mod lab;
