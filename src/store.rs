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
pub const HISTORY_LIMIT: i64 = 100;
const HISTORY_BYTES: i64 = 128 * 1024 * 1024;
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

pub struct Store(Connection);

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        ensure!(dir.is_absolute(), "本地数据目录不可用");
        std::fs::create_dir_all(dir)?;
        let mut db = Connection::open(database_path(dir))?;
        db.busy_timeout(Duration::from_millis(500))?;
        db.execute_batch("PRAGMA secure_delete = ON;")?;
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
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS app_options (
            name TEXT PRIMARY KEY, value TEXT NOT NULL
        );",
        )?;
        tx.commit()?;
        Ok(Self(db))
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
        Self::read_limit(&self.0)
    }

    fn read_limit(conn: &Connection) -> Result<i64> {
        let v: Option<String> = conn
            .query_row(
                "SELECT value FROM app_options WHERE name='history_limit'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(v.and_then(|raw| raw.parse().ok())
            .filter(|n| matches!(n, 25 | 50 | 100))
            .unwrap_or(HISTORY_LIMIT))
    }

    pub fn excess(&self, limit: i64) -> Result<i64> {
        Self::count_excess(&self.0, limit)
    }

    fn count_excess(conn: &Connection, limit: i64) -> Result<i64> {
        Ok(
            conn.query_row("SELECT max(0, count(*) - ?1) FROM clips", [limit], |row| {
                row.get(0)
            })?,
        )
    }

    // The clipboard listener writes through a separate connection. Count and
    // trim under the same write lock, and never delete more than was shown.
    pub fn set_limit(&mut self, limit: i64, approved: i64) -> Result<LimitChange> {
        ensure!(matches!(limit, 25 | 50 | 100));
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let remove = Self::count_excess(&tx, limit)?;
        if remove > approved {
            return Ok(LimitChange::NeedsConfirmation(remove));
        }
        tx.execute(
            "INSERT OR REPLACE INTO app_options(name,value) VALUES('history_limit',?1)",
            [limit.to_string()],
        )?;
        if remove > 0 {
            // The byte budget is enforced on insert. A preference change
            // should remove exactly the excess oldest records, if any.
            tx.execute(
                "DELETE FROM clips WHERE id IN (SELECT id FROM clips ORDER BY id LIMIT ?1)",
                [remove],
            )?;
        }
        tx.commit()?;
        Ok(LimitChange::Applied(remove))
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
        let payload = protect(&data, true)?;
        let preview = protect(&preview, true)?;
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
        let previous: Option<Vec<u8>> = tx
            .query_row(
                "SELECT payload FROM clips WHERE id=(SELECT max(id) FROM clips)
             AND width=?1 AND height=?2 AND length(payload)=?3",
                params![w, h, payload.len() as i64],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(bytes) = previous
            && protect(&bytes, false).is_ok_and(|old| old == data)
        {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO clips(payload,preview,width,height) VALUES(?1,?2,?3,?4)",
            params![payload, preview, w, h],
        )?;
        Self::trim(&tx, Self::read_limit(&tx)?)?;
        tx.commit()?;
        Ok(true)
    }

    fn trim(tx: &Connection, limit: i64) -> Result<()> {
        tx.execute(
            "DELETE FROM clips WHERE id IN (
                SELECT id FROM (
                    SELECT id, row_number() OVER recent AS position,
                        sum(length(payload)+length(preview)) OVER recent AS bytes
                    FROM clips WINDOW recent AS (ORDER BY id DESC)
                ) WHERE position>?1 OR bytes>?2
             )",
            params![limit, HISTORY_BYTES],
        )?;
        Ok(())
    }

    // Keep only ordered keys. Unfiltered notes can use the covering recent_notes
    // index without reading, decrypting or retaining a single note body.
    pub fn index(&self, filter: Filter, query: &str) -> Result<Vec<EntryKey>> {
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
            let columns = if searching {
                ",CASE WHEN width=0 THEN payload END,width,height"
            } else {
                ""
            };
            format!("SELECT id,0{columns} FROM clips {condition} ORDER BY id DESC")
        };
        let mut statement = self.0.prepare_cached(&sql)?;
        let mut rows = statement.query([])?;
        let mut keys = Vec::new();
        while let Some(row) = rows.next()? {
            if searching {
                // Never create a plaintext search index or decode image payloads.
                let width: u32 = row.get(3)?;
                let matched = if width == 0 {
                    let text = protect(row.get_ref(2)?.as_blob()?, false)?;
                    std::str::from_utf8(&text)?
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .to_lowercase()
                        .contains(&needle)
                } else {
                    format!("图片  {width} × {}", row.get::<_, u32>(4)?).contains(&needle)
                };
                if !matched {
                    continue;
                }
            }
            keys.push(EntryKey {
                id: row.get(0)?,
                pinned: row.get(1)?,
            });
        }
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
        Ok(Self(db))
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
        assert!(!db.record(generation, Clip::Text("测试内容".into()))?);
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
        assert_eq!(db.preview(Filter::Text, items[0].id)?.title, "第 100 条");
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
