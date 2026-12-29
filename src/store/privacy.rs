use super::{classify::*, *};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::Instant,
};

const MAX_TEMPORARY: usize = 32;
const OTP_LIFE: Duration = Duration::from_secs(180);
const SECRET_LIFE: Duration = Duration::from_secs(900);

// Never put this queue in the database, the search cache, or a channel.
// It belongs to one launcher, with clones for its listener and background reads.
#[derive(Clone, Default)]
pub struct Session {
    state: Arc<Mutex<Queue>>,
}

#[derive(Default)]
struct Queue {
    next: i64,
    items: VecDeque<Temporary>,
    // Only static categories; the corresponding text never enters this map.
    classified: HashMap<i64, &'static str>,
}

struct Temporary {
    id: i64,
    kind: &'static str,
    data: Vec<u8>,
    account: Option<Vec<u8>>,
    expires: Instant,
}

#[derive(Debug, PartialEq)]
pub struct Guard {
    pub label: String,
    pub has_account: bool,
    pub can_label: bool,
    pub expires: Option<Instant>,
}

impl Guard {
    fn new(kind: &str, has_account: bool, expires: Option<Instant>) -> Self {
        Self {
            label: label(kind).into(),
            has_account,
            can_label: matches!(kind, PASSWORD | MARKED | PERSONAL),
            expires,
        }
    }
}

impl Temporary {
    fn guard(&self) -> Guard {
        Guard::new(self.kind, self.account.is_some(), Some(self.expires))
    }
}

impl Session {
    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        let mut queue = self.state.lock().unwrap();
        let now = Instant::now();
        queue.items.retain(|item| item.expires > now);
        queue
    }

    pub fn next_expiry(&self) -> Option<Instant> {
        self.queue().items.iter().map(|i| i.expires).min()
    }
    pub fn count(&self) -> usize {
        self.queue().items.len()
    }

    pub fn clear(&self) {
        let mut queue = self.queue();
        queue.items.clear();
        queue.classified.clear();
    }

    pub(super) fn push(&self, kind: &'static str, data: Vec<u8>) {
        let mut q = self.queue();
        q.next -= 1;
        let id = q.next;
        let lifetime = if kind == OTP { OTP_LIFE } else { SECRET_LIFE };
        q.items.push_front(Temporary {
            id,
            kind,
            data,
            account: None,
            expires: Instant::now() + lifetime,
        });
        q.items.truncate(MAX_TEMPORARY);
    }

    fn get<T>(&self, id: i64, f: impl FnOnce(&mut Temporary) -> T) -> Result<T> {
        self.queue()
            .items
            .iter_mut()
            .find(|i| i.id == id)
            .map(f)
            .context("临时记录已失效")
    }

    pub fn remove(&self, id: i64) {
        self.queue().items.retain(|item| item.id != id);
    }

    pub(super) fn keys(&self, needle: &str) -> Vec<EntryKey> {
        self.queue()
            .items
            .iter()
            .filter(|item| needle.is_empty() || label(item.kind).contains(needle))
            .map(|item| EntryKey {
                id: item.id,
                pinned: false,
            })
            .collect()
    }
}

impl Store {
    pub fn session(&self) -> Session {
        self.2.clone()
    }

    pub fn with_session(mut self, session: Session) -> Self {
        self.2 = session;
        self
    }

    pub(super) fn temporary_preview(&self, id: i64) -> Result<Entry> {
        self.2.get(id, |item| {
            let secs = item
                .expires
                .saturating_duration_since(Instant::now())
                .as_secs();
            Entry {
                title: format!("{} · ••••••", label(item.kind)),
                time: format!("临时 · {} 分钟内失效", secs.div_ceil(60).max(1)),
                thumbnail: None,
                protected: true,
            }
        })
    }

    // Unclassified records may predate the detector. Never decide from their
    // 256-byte preview, even if the visible prefix looks harmless.
    pub(super) fn old_kind(&self, id: i64) -> Result<&'static str> {
        if let Some(kind) = self.2.state.lock().unwrap().classified.get(&id) {
            return Ok(*kind);
        }
        let bytes: Vec<u8> = self
            .0
            .prepare_cached("SELECT payload FROM clips WHERE id=?1")?
            .query_row([id], |r| r.get(0))?;
        let kind = classify(std::str::from_utf8(&protect(&bytes, false)?)?);
        self.2.state.lock().unwrap().classified.insert(id, kind);
        Ok(kind)
    }

    pub fn guard(&self, id: i64) -> Result<Option<Guard>> {
        if id < 0 {
            return self.2.get(id, |i| Some(i.guard()));
        }
        let (kind, image): (String, bool) = self
            .0
            .prepare_cached("SELECT kind,width>0 FROM clips WHERE id=?1")?
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if image {
            return Ok(None);
        }
        let kind = if kind.is_empty() {
            self.old_kind(id)?
        } else {
            &kind
        };
        Ok(guarded(kind).then(|| Guard::new(kind, kind == MARKED, None)))
    }

    // The account is a separate, user-supplied annotation. Never combine it
    // with the copied text, and never derive it from another clipboard entry.
    pub fn annotate(&self, id: i64, account: &str) -> Result<()> {
        ensure!(valid_account(account));
        let blob = protect(account.trim().as_bytes(), true)?;
        if id < 0 {
            self.2.get(id, |item| {
                ensure!(item.guard().can_label);
                item.account = Some(blob);
                Ok(())
            })?
        } else {
            ensure!(
                self.0.execute(
                    "UPDATE clips SET kind='marked',preview=?2 WHERE id=?1 AND width=0",
                    params![id, blob],
                )? == 1
            );
            Ok(())
        }
    }

    pub fn account(&self, id: i64) -> Result<Option<String>> {
        let blob = if id < 0 {
            self.2.get(id, |item| item.account.clone())?
        } else {
            self.0
                .query_row(
                    "SELECT preview FROM clips WHERE id=?1 AND kind='marked'",
                    [id],
                    |row| row.get::<_, Vec<u8>>(0),
                )
                .optional()?
        };
        blob.map(|value| Ok(String::from_utf8(protect(&value, false)?)?))
            .transpose()
    }

    pub fn private_text(&self, id: i64, show_account: bool) -> Result<String> {
        let data = if id < 0 {
            self.2.get(id, |item| item.data.clone())?
        } else {
            ensure!(self.guard(id)?.is_some());
            self.0
                .query_row("SELECT payload FROM clips WHERE id=?1", [id], |r| r.get(0))?
        };
        let text = String::from_utf8(protect(&data, false)?)?;
        if show_account && let Some(name) = self.account(id)? {
            return Ok(format!("账号备注　{name}\n\n{text}"));
        }
        Ok(text)
    }
}

pub fn valid_account(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 128 && !value.contains(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn temporary_capacity_evicts_only_the_oldest_and_never_reuses_ids() {
        let session = Session::default();
        for _ in 0..=MAX_TEMPORARY {
            session.push(OTP, vec![]);
        }
        assert_eq!(session.count(), MAX_TEMPORARY);
        assert!(session.get(-1, |_| ()).is_err());
        let last = session.keys("")[0].id;
        session.clear();
        session.push(PASSWORD, vec![]);
        assert!(session.keys("")[0].id < last);
    }

    #[test]
    fn temporary_items_never_enter_history_and_expire_on_read() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut db = Store::open(dir.path())?;
        db.set_recording(true)?;
        let generation = db.recording()?.unwrap();
        let reader = Store::reader(dir.path())?.with_session(db.session());
        let start = Instant::now();
        for text in ["验证码 001234", "Example!1234", "api_key=synthetic"] {
            assert!(db.record(generation, Clip::Text(text.into()))?);
        }
        let items = reader.index(Filter::Private, "")?;
        assert_eq!(items.len(), 3);
        assert!(reader.index(Filter::All, "synthetic")?.is_empty());
        assert_eq!(reader.index(Filter::Private, "验证码")?.len(), 1);
        assert_eq!(db.usage()?.stored.count, 0);
        assert!(Store::open(dir.path())?.index(Filter::All, "")?.is_empty());
        for item in &items {
            let entry = reader.preview(Filter::All, item.id)?;
            assert!(entry.protected && !entry.title.contains("1234"));
            assert!(reader.clip(item.id).is_err());
            assert!(reader.guard(item.id)?.is_some());
        }
        let otp = items[2].id;
        let password = items[1].id;
        assert!(!reader.guard(otp)?.unwrap().can_label);
        assert!(db.annotate(otp, "note").is_err());
        db.annotate(password, "demo@example.org")?;
        assert_eq!(reader.private_text(password, false)?, "Example!1234");
        assert!(
            reader
                .private_text(password, true)?
                .contains("demo@example.org")
        );
        assert!(
            !reader
                .preview(Filter::All, password)?
                .title
                .contains("demo")
        );
        assert!(reader.guard(password)?.unwrap().expires.unwrap() >= start + SECRET_LIFE);
        assert!(reader.guard(otp)?.unwrap().expires.unwrap() <= Instant::now() + OTP_LIFE);
        db.2.get(otp, |item| item.expires = Instant::now())?;
        assert!(reader.private_text(otp, true).is_err());
        assert_eq!(reader.index(Filter::All, "")?.len(), 2);
        db.delete(false, password)?;
        assert!(reader.guard(password).is_err());
        db.clear()?;
        assert!(reader.index(Filter::All, "")?.is_empty());
        assert!(!db.record(generation, Clip::Text("012345".into()))?);
        assert!(db.record(db.recording()?.unwrap(), Clip::Text("012345".into()))?);
        db.set_recording(false)?;
        assert!(reader.index(Filter::All, "")?.is_empty());
        Ok(())
    }

    #[test]
    fn marking_a_missed_password_is_sticky_and_excludes_cached_hits() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Store::open(root.path())?;
        db.set_recording(true)?;
        let g = db.recording()?.unwrap();
        db.record(g, Clip::Text("synthetic".into()))?;
        let mut cache = SearchCache::default();
        let id = db.search(Filter::Text, "synthetic", &mut cache, || false, |_| {})?[0].id;
        assert!(db.annotate(id, "  ").is_err());
        assert!(db.annotate(id, &"a".repeat(129)).is_err());
        db.annotate(id, "work account")?;
        db.record(g, Clip::Text("synthetic".into()))?;
        assert!(
            db.search(Filter::Text, "synthetic", &mut cache, || false, |_| {})?
                .is_empty()
        );
        assert_eq!(db.index(Filter::Private, "")?[0].id, id);
        assert!(db.clip(id).is_err());
        let db = Store::open(root.path())?;
        assert_eq!(db.private_text(id, false)?, "synthetic");
        assert!(db.private_text(id, true)?.contains("work account"));
        let bytes: i64 = db.0.query_row(
            "SELECT length(payload)+length(preview) FROM clips",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(db.usage()?.stored.bytes, bytes);
        Ok(())
    }

    #[test]
    fn classify_before_preview_search_and_conversion_even_for_existing_rows() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Store::open(root.path())?;
        db.set_recording(true)?;
        let g = db.recording()?.unwrap();
        let payload = format!("{}\npassword=demo", "sample".repeat(80));
        db.0.execute(
            "INSERT INTO clips(payload,preview,width,height) VALUES(?1,?2,0,0)",
            params![
                protect(payload.as_bytes(), true)?,
                protect(b"sample", true)?
            ],
        )?;
        let id = db.0.last_insert_rowid();
        assert!(db.preview(Filter::All, id)?.protected);
        assert!(db.clip(id).is_err());
        assert!(db.index(Filter::Text, "sample")?.is_empty());
        assert_eq!(db.private_text(id, false)?, payload);
        for text in ["https://example.org", "fn main() {}", "person@example.org"] {
            db.record(g, Clip::Text(text.into()))?;
        }
        assert_eq!(db.index(Filter::Links, "")?.len(), 1);
        assert_eq!(db.index(Filter::Private, "")?.len(), 2);
        assert_eq!(db.index(Filter::All, "example")?.len(), 1);
        let code = db.index(Filter::Code, "main")?[0].id;
        assert!(db.preview(Filter::All, code)?.time.contains("Rust"));
        for format in ["PNG", "DIB 24 位"] {
            db.record_source(
                g,
                Clip::Image(Bitmap {
                    width: 1,
                    height: 1,
                    bytes: vec![1, 2, 3, 255],
                }),
                format,
            )?;
            let images = db.index(Filter::Images, "")?;
            assert_eq!(images.len(), 1);
            assert!(db.preview(Filter::All, images[0].id)?.time.contains(format));
        }
        Ok(())
    }
}
