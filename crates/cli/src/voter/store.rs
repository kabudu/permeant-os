//! SQLite-backed OpenRaft log, votes, applied state and snapshots.
use super::*;
use openraft::{
    Entry, EntryPayload, LogState, RaftLogReader, RaftSnapshotBuilder, RaftStorage, Snapshot,
    SnapshotMeta, StorageError, StorageIOError, Vote,
};
use rusqlite::{Connection, OptionalExtension};
use serde::de::DeserializeOwned;
use std::{
    io::Cursor,
    ops::{Bound, RangeBounds},
    sync::Mutex,
};

type Res<T> = Result<T, StorageError<u64>>;
type Meta = SnapshotMeta<u64, BasicNode>;
#[derive(Clone)]
pub(super) struct Store(Arc<Mutex<Connection>>);
fn error(e: impl std::fmt::Display) -> StorageError<u64> {
    StorageIOError::write(&std::io::Error::other(e.to_string())).into()
}
fn read<T: DeserializeOwned>(db: &Connection, key: &str) -> Result<Option<T>> {
    let data: Option<Vec<u8>> = db
        .query_row("SELECT data FROM meta WHERE name=?", [key], |r| r.get(0))
        .optional()?;
    Ok(data.map(|b| serde_json::from_slice(&b)).transpose()?)
}
fn save(db: &Connection, key: &str, value: &impl Serialize) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO meta VALUES (?,?)",
        rusqlite::params![key, serde_json::to_vec(value)?],
    )?;
    Ok(())
}
fn state(db: &Connection) -> Result<State> {
    Ok(read(db, "state")?.unwrap_or_default())
}
impl Store {
    pub fn open(path: &std::path::Path, identity: &str, create: bool) -> Result<Self> {
        use rusqlite::OpenFlags as F;
        use std::os::unix::fs::OpenOptionsExt;
        if create {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path)?;
        }
        let mut db =
            Connection::open_with_flags(path, F::SQLITE_OPEN_READ_WRITE | F::SQLITE_OPEN_NOFOLLOW)?;
        db.busy_timeout(Duration::ZERO)?;
        db.execute_batch("PRAGMA locking_mode=EXCLUSIVE; PRAGMA synchronous=FULL; PRAGMA fullfsync=ON; BEGIN EXCLUSIVE; COMMIT;")?;
        if create {
            let tx = db.transaction()?;
            tx.execute_batch("CREATE TABLE meta(name TEXT PRIMARY KEY,data BLOB NOT NULL); CREATE TABLE logs(idx INTEGER PRIMARY KEY,data BLOB NOT NULL);")?;
            save(&tx, "identity", &identity)?;
            tx.commit()?;
        }
        ensure!(
            read::<String>(&db, "identity")?.as_deref() == Some(identity),
            "wrong voter identity or roster"
        );
        Ok(Self(Arc::new(Mutex::new(db))))
    }
    async fn db<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let db = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut c = db
                .lock()
                .map_err(|_| anyhow::anyhow!("voter storage lock poisoned"))?;
            f(&mut c)
        })
        .await?
    }
    pub async fn inspect<T: Send + 'static>(
        &self,
        f: impl FnOnce(State) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.db(move |db| f(state(db)?)).await
    }
}
impl RaftLogReader<Kind> for Store {
    async fn try_get_log_entries<R: RangeBounds<u64> + Clone + std::fmt::Debug + Send>(
        &mut self,
        range: R,
    ) -> Res<Vec<Entry<Kind>>> {
        let start = match range.start_bound() {
            Bound::Included(v) => *v,
            Bound::Excluded(v) => v.saturating_add(1),
            Bound::Unbounded => 0,
        };
        let end = match range.end_bound() {
            Bound::Included(v) => v.saturating_add(1),
            Bound::Excluded(v) => *v,
            Bound::Unbounded => u64::MAX,
        };
        self.db(move |db| {
            let mut stmt =
                db.prepare("SELECT data FROM logs WHERE idx>=? AND idx<? ORDER BY idx")?;
            let mut rows =
                stmt.query([start, end].map(|v| i64::try_from(v).unwrap_or(i64::MAX)))?;
            let mut out = vec![];
            while let Some(r) = rows.next()? {
                out.push(serde_json::from_slice(&r.get::<_, Vec<u8>>(0)?)?)
            }
            Ok(out)
        })
        .await
        .map_err(error)
    }
}
fn snapshot(meta: Meta, data: Vec<u8>) -> Snapshot<Kind> {
    Snapshot {
        meta,
        snapshot: Box::new(Cursor::new(data)),
    }
}
impl RaftSnapshotBuilder<Kind> for Store {
    async fn build_snapshot(&mut self) -> Res<Snapshot<Kind>> {
        self.db(|db| {
            let s = state(db)?;
            let meta = Meta {
                last_log_id: s.last,
                last_membership: s.membership.clone(),
                snapshot_id: format!(
                    "{}-{}",
                    s.last.map(|l| l.index).unwrap_or(0),
                    rand::random::<u64>()
                ),
            };
            let data = serde_json::to_vec(&s)?;
            save(db, "snapshot", &(&meta, &s))?;
            Ok(snapshot(meta, data))
        })
        .await
        .map_err(error)
    }
}
impl RaftStorage<Kind> for Store {
    type LogReader = Self;
    type SnapshotBuilder = Self;
    async fn save_vote(&mut self, vote: &Vote<u64>) -> Res<()> {
        let v = *vote;
        self.db(move |db| save(db, "vote", &v)).await.map_err(error)
    }
    async fn read_vote(&mut self) -> Res<Option<Vote<u64>>> {
        self.db(|db| read(db, "vote")).await.map_err(error)
    }
    async fn save_committed(&mut self, v: Option<LogId<u64>>) -> Res<()> {
        self.db(move |db| save(db, "commit", &v))
            .await
            .map_err(error)
    }
    async fn read_committed(&mut self) -> Res<Option<LogId<u64>>> {
        self.db(|db| Ok(read(db, "commit")?.flatten()))
            .await
            .map_err(error)
    }
    async fn get_log_state(&mut self) -> Res<LogState<Kind>> {
        self.db(|db| {
            let last: Option<Vec<u8>> = db
                .query_row("SELECT data FROM logs ORDER BY idx DESC LIMIT 1", [], |r| {
                    r.get(0)
                })
                .optional()?;
            let purged = read(db, "purged")?;
            let log = last
                .map(|b| serde_json::from_slice::<Entry<Kind>>(&b))
                .transpose()?
                .map(|e| e.log_id);
            Ok(LogState {
                last_purged_log_id: purged,
                last_log_id: log.or(purged),
            })
        })
        .await
        .map_err(error)
    }
    async fn get_log_reader(&mut self) -> Self {
        self.clone()
    }
    async fn append_to_log<I: IntoIterator<Item = Entry<Kind>> + Send>(
        &mut self,
        entries: I,
    ) -> Res<()> {
        let logs: Vec<_> = entries.into_iter().collect();
        self.db(move |db| {
            let tx = db.transaction()?;
            for e in logs {
                tx.execute(
                    "INSERT OR REPLACE INTO logs VALUES (?,?)",
                    rusqlite::params![i64::try_from(e.log_id.index)?, serde_json::to_vec(&e)?],
                )?;
            }
            tx.commit()?;
            Ok(())
        })
        .await
        .map_err(error)
    }
    async fn delete_conflict_logs_since(&mut self, id: LogId<u64>) -> Res<()> {
        self.db(move |db| {
            db.execute("DELETE FROM logs WHERE idx>=?", [i64::try_from(id.index)?])?;
            Ok(())
        })
        .await
        .map_err(error)
    }
    async fn purge_logs_upto(&mut self, id: LogId<u64>) -> Res<()> {
        self.db(move |db| {
            let tx = db.transaction()?;
            tx.execute("DELETE FROM logs WHERE idx<=?", [i64::try_from(id.index)?])?;
            save(&tx, "purged", &id)?;
            tx.commit()?;
            Ok(())
        })
        .await
        .map_err(error)
    }
    async fn last_applied_state(
        &mut self,
    ) -> Res<(Option<LogId<u64>>, StoredMembership<u64, BasicNode>)> {
        self.inspect(|s| Ok((s.last, s.membership)))
            .await
            .map_err(error)
    }
    async fn apply_to_state_machine(&mut self, entries: &[Entry<Kind>]) -> Res<Vec<V>> {
        let entries = entries.to_vec();
        self.db(move |db| {
            let tx = db.transaction()?;
            let mut s = state(&tx)?;
            let mut replies = vec![];
            for e in entries {
                ensure!(
                    e.log_id.index == s.last.map_or(0, |id| id.index + 1),
                    "non-contiguous application"
                );
                s.last = Some(e.log_id);
                replies.push(match e.payload {
                    EntryPayload::Blank => V::Null,
                    EntryPayload::Membership(m) => {
                        s.membership = StoredMembership::new(s.last, m);
                        V::Null
                    }
                    EntryPayload::Normal(c) => s
                        .apply(&c, e.log_id.index)
                        .unwrap_or_else(|_| json!({"error":"invalid transaction"})),
                });
            }
            save(&tx, "state", &s)?;
            tx.commit()?;
            Ok(replies)
        })
        .await
        .map_err(error)
    }
    async fn get_snapshot_builder(&mut self) -> Self {
        self.clone()
    }
    async fn begin_receiving_snapshot(&mut self) -> Res<Box<Cursor<Vec<u8>>>> {
        Ok(Box::default())
    }
    async fn install_snapshot(&mut self, meta: &Meta, data: Box<Cursor<Vec<u8>>>) -> Res<()> {
        let meta = meta.clone();
        self.db(move |db| {
            let incoming: State = serde_json::from_slice(&data.into_inner())?;
            ensure!(
                incoming.last == meta.last_log_id
                    && incoming.membership == meta.last_membership
                    && incoming.last >= state(db)?.last,
                "invalid snapshot"
            );
            let tx = db.transaction()?;
            save(&tx, "state", &incoming)?;
            save(&tx, "snapshot", &(meta, incoming))?;
            tx.commit()?;
            Ok(())
        })
        .await
        .map_err(error)
    }
    async fn get_current_snapshot(&mut self) -> Res<Option<Snapshot<Kind>>> {
        self.db(|db| {
            let Some((meta, s)) = read::<(Meta, State)>(db, "snapshot")? else {
                return Ok(None);
            };
            Ok(Some(snapshot(meta, serde_json::to_vec(&s)?)))
        })
        .await
        .map_err(error)
    }
}
