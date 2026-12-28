use super::*;

pub const MAX_HISTORY: i64 = 10_000;
pub const MIB: i64 = 1 << 20;
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Impact {
    pub count: i64,
    pub bytes: i64,
}
#[derive(Clone, Copy, Debug)]
pub struct Usage {
    pub limit: i64,
    pub stored: Impact,
}

impl Default for Usage {
    fn default() -> Self {
        Self {
            limit: HISTORY_LIMIT,
            stored: Impact::default(),
        }
    }
}

pub(super) fn initialize(tx: &Connection) -> Result<()> {
    if !tx.column_exists(None, "clips", "tag")? {
        tx.execute_batch("ALTER TABLE clips ADD COLUMN tag BLOB;")?;
    }
    // Payloads and previews are immutable. All connections account for inserts and
    // deletes (including a trim or clear) in the same transaction as the data.
    tx.execute_batch("CREATE INDEX IF NOT EXISTS lookup_clip ON clips(tag);
        CREATE INDEX IF NOT EXISTS clip_by_type ON clips((width>0),recency,id);
        CREATE TABLE IF NOT EXISTS clip_stats (
            id INTEGER PRIMARY KEY CHECK(id=1), secret BLOB NOT NULL
        );
        CREATE TABLE IF NOT EXISTS clip_capacity(image INTEGER PRIMARY KEY,max_entries INTEGER NOT NULL,
            entries INTEGER NOT NULL,bytes INTEGER NOT NULL);")?;
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM clip_capacity)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        let saved: Option<String> = tx
            .query_row(
                "SELECT value FROM app_options WHERE name='history_limit'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let limit = saved
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|n| (1..=MAX_HISTORY).contains(n));
        for (image, default) in [(false, HISTORY_LIMIT), (true, 100)] {
            tx.execute(
                "INSERT INTO clip_capacity(image,max_entries,entries,bytes)
                SELECT ?1,?2,count(*),coalesce(sum(length(payload)+length(preview)),0)
                FROM clips WHERE (width>0)=?1",
                params![image, limit.unwrap_or(default)],
            )?;
        }
        tx.execute_batch("DROP TRIGGER IF EXISTS clip_added;
        DROP TRIGGER IF EXISTS clip_removed;

        CREATE TRIGGER clip_added AFTER INSERT ON clips BEGIN
            UPDATE clip_capacity SET entries=entries+1,bytes=bytes+length(new.payload)+length(new.preview) WHERE image=(new.width>0);
        END;
        CREATE TRIGGER clip_removed AFTER DELETE ON clips BEGIN
            UPDATE clip_capacity SET entries=entries-1,bytes=bytes-length(old.payload)-length(old.preview) WHERE image=(old.width>0);
        END;")?;
    }
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM clip_stats)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        let mut key = [0u8; 32];
        // SAFETY: key is a writable 32-byte buffer, using the system RNG.
        ensure!(
            unsafe {
                BCryptGenRandom(
                    null_mut(),
                    key.as_mut_ptr(),
                    32,
                    BCRYPT_USE_SYSTEM_PREFERRED_RNG,
                )
            } == 0
        );
        tx.execute(
            "INSERT INTO clip_stats(id,secret) VALUES(1,?1)",
            [protect(&key, true)?],
        )?;
    }
    Ok(())
}

impl Store {
    // A per-profile, DPAPI-wrapped key keeps the lookup index from exposing plain
    // hashes of clipboard text. A candidate must still match the complete payload.
    pub(super) fn tag(&self, data: &[u8]) -> Result<[u8; 32]> {
        if self.1.get().is_none() {
            let blob: Vec<u8> = self
                .0
                .query_row("SELECT secret FROM clip_stats", [], |r| r.get(0))?;
            let key = protect(&blob, false)?;
            ensure!(key.len() == 32);
            self.1
                .set(key)
                .map_err(|_| anyhow::anyhow!("无法初始化历史索引"))?;
        }
        let key = self.1.get().unwrap();
        let mut tag = [0u8; 32];
        // SAFETY: the slices live through the call; lengths are checked.
        ensure!(
            unsafe {
                BCryptHash(
                    BCRYPT_HMAC_SHA256_ALG_HANDLE,
                    key.as_ptr(),
                    32,
                    data.as_ptr(),
                    data.len().try_into()?,
                    tag.as_mut_ptr(),
                    32,
                )
            } == 0
        );
        Ok(tag)
    }

    fn excess_count(db: &Connection, image: bool, limit: i64) -> Result<i64> {
        Ok(db.query_row(
            "SELECT max(0, entries - ?2) FROM clip_capacity WHERE image=?1",
            params![image, limit],
            |r| r.get(0),
        )?)
    }
    pub fn usage(&self) -> Result<Usage> {
        self.category_usage(false)
    }
    pub fn category_usage(&self, image: bool) -> Result<Usage> {
        Ok(self.0.query_row(
            "SELECT max_entries,entries,bytes FROM clip_capacity WHERE image=?1",
            [image],
            |r| {
                Ok(Usage {
                    limit: r.get(0)?,
                    stored: Impact {
                        count: r.get(1)?,
                        bytes: r.get(2)?,
                    },
                })
            },
        )?)
    }
    pub fn excess(&self, limit: i64) -> Result<i64> {
        Self::excess_count(&self.0, false, limit)
    }

    // Bytes describe the records in the deletion prompt. Only the count determines retention.
    fn removal(db: &Connection, image: bool, limit: i64) -> Result<Impact> {
        let count = Self::excess_count(db, image, limit)?;
        if count == 0 {
            return Ok(Impact::default());
        }
        let bytes = db.query_row(
            "SELECT sum(size) FROM (SELECT length(payload)+length(preview) AS size
             FROM clips WHERE (width>0)=?1 ORDER BY recency,id LIMIT ?2)",
            params![image, count],
            |r| r.get(0),
        )?;
        Ok(Impact { count, bytes })
    }
    fn remove_oldest(db: &Connection, image: bool, n: i64) -> Result<()> {
        if n > 0 {
            ensure!(db.execute("DELETE FROM clips WHERE id IN (SELECT id FROM clips WHERE (width>0)=?2 ORDER BY recency, id LIMIT ?1)",params![n,image])? as i64==n);
        }
        Ok(())
    }
    pub(super) fn trim(db: &Connection, image: bool, limit: i64) -> Result<()> {
        Self::remove_oldest(db, image, Self::excess_count(db, image, limit)?)
    }
    pub fn set_limit(&mut self, limit: i64, approved: i64) -> Result<LimitChange> {
        // The welcome flow changes only the count and confirms the count.
        let change = self.set_category_limit(
            false,
            limit,
            Impact {
                count: approved,
                bytes: i64::MAX,
            },
        )?;
        Ok(match change {
            Ok(n) => LimitChange::Applied(n),
            Err(impact) => LimitChange::NeedsConfirmation(impact.count),
        })
    }
    pub fn set_category_limit(
        &mut self,
        image: bool,
        limit: i64,
        approved: Impact,
    ) -> Result<std::result::Result<i64, Impact>> {
        ensure!(
            (1..=MAX_HISTORY).contains(&limit),
            "请输入 1 到 10000 的整数"
        );
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let impact = Self::removal(&tx, image, limit)?;
        if impact.count > approved.count || impact.bytes > approved.bytes {
            return Ok(Err(impact));
        }
        tx.execute(
            "UPDATE clip_capacity SET max_entries=?1 WHERE image=?2",
            params![limit, image],
        )?;
        Self::remove_oldest(&tx, image, impact.count)?;
        tx.commit()?;
        Ok(Ok(impact.count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_category_retains_records_by_count_only() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Store::open(root.path())?;
        let images = db.category_usage(true)?;
        assert_eq!(images.limit, 100);
        for i in 1..=4 {
            db.0.execute("INSERT INTO clips(payload,preview,width,height,recency) VALUES(zeroblob(?1),zeroblob(1),?2,?2,?3)",params![9*MIB,i%2==0,i])?;
        }
        // Two large text records must both survive, regardless of aggregate size.
        Store::trim(&db.0, false, HISTORY_LIMIT)?;
        assert_eq!(db.usage()?.stored.count, 2);
        assert_eq!(db.set_category_limit(true, 50, Impact::default())?, Ok(0));
        let impact = db
            .set_category_limit(true, 1, Impact::default())?
            .unwrap_err();
        assert_eq!(
            impact,
            Impact {
                count: 1,
                bytes: 9 * MIB + 1
            }
        );
        assert_eq!(db.category_usage(true)?.stored.count, 2);
        assert_eq!(db.set_category_limit(true, 1, impact)?, Ok(1));
        assert_eq!(db.usage()?.stored.count, 2);
        assert_eq!(db.set_limit(1, 1)?, LimitChange::Applied(1));
        drop(db);
        let db = Store::open(root.path())?;
        assert_eq!(db.category_usage(true)?.limit, 1);
        assert_eq!(db.index(Filter::Images, "")?[0].id, 4);
        assert_eq!(db.index(Filter::Text, "")?[0].id, 3);
        Ok(())
    }
    #[test]
    fn policy_counts_bytes_and_rechecks_after_recency_changes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Store::open(root.path())?;
        let text = db.usage()?;
        assert_eq!(text.limit, HISTORY_LIMIT);
        assert!(db.set_limit(MAX_HISTORY + 1, 0).is_err());
        assert!(db.set_limit(0, 0).is_err());
        db.set_limit(MAX_HISTORY, 0)?;
        db.set_recording(true)?;
        for n in [10, 20, 30] {
            db.0.execute(
                "INSERT INTO clips(payload,preview,width,height,recency)
                          VALUES(zeroblob(?1-1),zeroblob(1),0,0,?1)",
                [n],
            )?;
        }
        assert_eq!(
            db.usage()?.stored,
            Impact {
                count: 3,
                bytes: 60
            }
        );
        let proposed = db
            .set_category_limit(false, 2, Default::default())?
            .unwrap_err();
        assert_eq!(
            proposed,
            Impact {
                count: 1,
                bytes: 10
            }
        );
        assert!(db.reuse(1)?);
        let updated = db.set_category_limit(false, 2, proposed)?.unwrap_err();
        assert_eq!(
            updated,
            Impact {
                count: 1,
                bytes: 20
            }
        );
        assert_eq!(db.limit()?, MAX_HISTORY);
        assert_eq!(db.set_category_limit(false, 2, updated)?, Ok(1));
        drop(db);
        let mut db = Store::open(root.path())?;
        assert_eq!(
            db.usage()?.stored,
            Impact {
                count: 2,
                bytes: 40
            }
        );
        assert_eq!(db.limit()?, 2);
        db.clear()?;
        assert_eq!(db.usage()?.stored, Impact::default());
        Ok(())
    }

    #[test]
    fn partial_results_preserve_recency_and_cancellation_stops_decoding() -> Result<()> {
        let root = tempfile::tempdir()?;
        let mut db = Store::open(root.path())?;
        db.set_recording(true)?;
        let gen_id = db.recording()?.unwrap();
        for n in 0..70 {
            db.record(gen_id, Clip::Text(format!("Desk {n}")))?;
        }
        let mut cache = SearchCache::default();
        let cancel = std::cell::Cell::new(false);
        let mut ids = Vec::new();
        let result = db.search(
            Filter::Text,
            "DESK",
            &mut cache,
            || cancel.get(),
            |keys| {
                ids.extend(keys.iter().map(|k| k.id));
                cancel.set(true);
            },
        )?;
        assert!(result.is_empty());
        assert_eq!(ids, (7..=70).rev().collect::<Vec<_>>());
        assert_eq!(cache.values.len(), 64);
        let all = db.search(Filter::Text, "desk", &mut cache, || false, |_| {})?;
        assert_eq!(all.len(), 70);
        assert_eq!(cache.values.len(), 70);
        assert_eq!(all.last().unwrap().id, 1);
        Ok(())
    }
}
