use super::*;
use aes_gcm::{
    aead::{Aead, Payload},
    Aes256Gcm, KeyInit, Nonce,
};
use hmac::{Hmac, Mac};
use rand::{rngs::OsRng, RngCore};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
};

const KEY: &str = "observatory.key";
const DB: &str = "observatory.sqlite3";

fn private(path: &Path, dir: bool) -> Result<fs::Metadata> {
    let m = fs::symlink_metadata(path)?;
    ensure!(
        m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o077 == 0,
        "store must be owner-only"
    );
    ensure!(
        if dir {
            m.is_dir()
        } else {
            m.is_file() && m.nlink() == 1
        },
        "links and special files not allowed"
    );
    Ok(m)
}

fn create(p: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(p)?)
}

struct Vault {
    cipher: Aes256Gcm,
    index: [u8; 32],
}

impl Vault {
    fn tag(&self, domain: u8, id: &str) -> Vec<u8> {
        let mut mac = <Hmac<sha2::Sha256> as Mac>::new_from_slice(&self.index).expect("fixed key");
        mac.update(&[domain]);
        mac.update(id.as_bytes());
        mac.finalize().into_bytes().to_vec()
    }
    fn seal(&self, e: &Entry) -> Result<Vec<u8>> {
        let mut nonce = [0; 12];
        OsRng
            .try_fill_bytes(&mut nonce)
            .context("nonce unavailable")?;
        let data = serde_json::to_vec(e)?;
        let bytes = self
            .cipher
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &data,
                    aad: &e.seq.to_le_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("could not seal observation"))?;
        let mut out = nonce.to_vec();
        out.extend(bytes);
        Ok(out)
    }
    fn read(&self, seq: u32, data: &[u8]) -> Result<Entry> {
        ensure!((28..=8192).contains(&data.len()), "invalid record size");
        let bytes = self
            .cipher
            .decrypt(
                Nonce::from_slice(&data[..12]),
                Payload {
                    msg: &data[12..],
                    aad: &seq.to_le_bytes(),
                },
            )
            .map_err(|_| anyhow::anyhow!("observation authentication failed"))?;
        let entry: Entry = serde_json::from_slice(&bytes)?;
        ensure!(entry.seq == seq, "sequence mismatch");
        Ok(entry)
    }

    fn lookup(&self, db: &Connection, id: &str) -> Result<Option<Entry>> {
        let row: Option<(u32, Vec<u8>)> = db
            .query_row(
                "SELECT seq,data FROM events WHERE tag=?",
                [self.tag(0, id)],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((seq, data)) = row else {
            return Ok(None);
        };
        let e = self.read(seq, &data)?;
        ensure!(e.event.id() == Some(id), "index mismatch");
        Ok(Some(e))
    }
    fn slot(&self, db: &Connection, event: &Event) -> Result<Option<Vec<u8>>> {
        let (parent, choice) = match event {
            Event::Correction { parent, choice, .. } => (parent, Some(*choice)),
            Event::Outcome { parent, .. } => (parent, None),
            _ => return Ok(None),
        };
        let slot = self.tag(if choice.is_some() { 1 } else { 2 }, parent);
        let used: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE slot=?)",
            [&slot],
            |r| r.get(0),
        )?;
        ensure!(!used, "revision already has this update");
        let mut id = parent.clone();
        for depth in 0..64 {
            let e = self.lookup(db, &id)?.context("missing parent")?;
            let (prior, next) = match e.event {
                Event::Decision {
                    scope,
                    choice: prior,
                    ..
                } => {
                    if let Some(c) = choice {
                        ensure!(scope.options.contains(&c), "choice unavailable");
                    }
                    (prior, None)
                }
                Event::Correction { parent, choice, .. } => (choice, Some(parent)),
                _ => bail!("parent must be a decision or correction"),
            };
            ensure!(depth != 0 || choice != Some(prior), "unchanged correction");
            let Some(next) = next else {
                return Ok(Some(slot));
            };
            id = next;
        }
        bail!("revision limit reached")
    }
    fn insert(&self, db: &Connection, seq: u32, event: Event) -> Result<()> {
        let slot = self.slot(db, &event)?;
        let tag = event.id().map(|id| self.tag(0, id));
        let control = tag.is_none();
        let data = self.seal(&Entry {
            seq,
            received: now()?,
            event,
        })?;
        db.execute(
            "INSERT INTO events VALUES(?,?,?,?,?)",
            params![seq, tag, slot, control, data],
        )?;
        Ok(())
    }
}

pub(super) fn execute(dir: &Path, cmd: &str, event: Option<Event>) -> Result<Value> {
    let init = cmd == "init";
    if init {
        fs::DirBuilder::new().mode(0o700).create(dir)?;
    } else if cmd == "status" && !dir.try_exists()? {
        return Ok(json!({"initialized":false,"enabled":false}));
    }
    private(dir, true)?;
    let dir = dir.canonicalize()?;
    let key_path = dir.join(KEY);
    let db_path = dir.join(DB);
    if cmd == "status" && !key_path.try_exists()? && !db_path.try_exists()? {
        return Ok(json!({"initialized":false,"enabled":false}));
    }
    let mut key = [0; 64];
    if init {
        OsRng.try_fill_bytes(&mut key).context("key unavailable")?;
        let mut f = create(&key_path)?;
        f.write_all(&key)?;
        f.sync_all()?;
        create(&db_path)?.sync_all()?;
    }
    private(&key_path, false)?;
    let mut lock = File::open(&key_path)?;
    lock.try_lock()
        .context("store busy; retry with the same event id")?;
    let m = private(&key_path, false)?;
    ensure!(
        m.len() == 64 && m.ino() == lock.metadata()?.ino(),
        "key changed"
    );
    lock.read_exact(&mut key)?;
    let mut vault = Vault {
        cipher: Aes256Gcm::new_from_slice(&key[..32]).expect("fixed key"),
        index: [0; 32],
    };
    vault.index.copy_from_slice(&key[32..]);
    private(&db_path, false)?;
    let mut db = Connection::open_with_flags(
        &db_path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )?;
    db.busy_timeout(std::time::Duration::from_millis(250))?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;")?;
    let tx = db.transaction()?;
    if init {
        tx.execute_batch("PRAGMA user_version=1;
     CREATE TABLE events(seq INTEGER PRIMARY KEY, tag BLOB UNIQUE, slot BLOB UNIQUE, control INTEGER NOT NULL, data BLOB NOT NULL CHECK(length(data)<=8192));
     CREATE INDEX controls ON events(seq) WHERE control=1;")?;
        vault.insert(&tx, 1, Event::Pause)?;
    }
    let version: u32 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    ensure!(version == 1, "unsupported format");
    let (n, c): (u32, Vec<u8>) = tx.query_row(
        "SELECT seq,data FROM events WHERE control=1 ORDER BY seq DESC LIMIT 1",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut enabled = match vault.read(n, &c)?.event {
        Event::Enable => true,
        Event::Pause => false,
        _ => bail!("invalid control"),
    };
    let mut last: u32 = tx.query_row("SELECT max(seq) FROM events", [], |r| r.get(0))?;

    if cmd == "purge" {
        ensure!(!enabled, "pause before purge");
        tx.commit()?;
        drop(db);
        fs::remove_file(key_path)?;
        File::open(&dir)?.sync_all()?;
        fs::remove_file(db_path)?;
        File::open(&dir)?.sync_all()?;
        return Ok(json!({"purged":true}));
    }
    if cmd == "report" {
        let mut query = tx.prepare("SELECT seq,data FROM events ORDER BY seq")?;
        let mut rows = query.query([])?;
        let mut report = report::Report::default();
        while let Some(row) = rows.next()? {
            report.push(vault.read(row.get(0)?, row.get_ref(1)?.as_blob()?)?)?;
        }
        return Ok(report.finish());
    }
    if let Some(e) = event {
        let record = e.id().is_some();
        if let Some(id) = e.id() {
            ensure!(enabled, "capture paused");
            if let Some(old) = vault.lookup(&tx, id)? {
                ensure!(old.event == e, "conflicting event id");
                return Ok(json!({"seq":old.seq,"duplicate":true}));
            }
            ensure!(last < 100_000, "store limit reached; pause and rotate");
        } else if matches!(e, Event::Enable) == enabled {
            return Ok(json!({"enabled":enabled,"seq":last}));
        } else {
            enabled = !enabled
        }
        last += 1;
        vault.insert(&tx, last, e)?;
        if record {
            tx.commit()?;
            return Ok(json!({"seq":last,"duplicate":false}));
        }
    }
    tx.commit()?;
    if init {
        File::open(&dir)?.sync_all()?;
        File::open(dir.parent().context("missing parent")?)?.sync_all()?;
    }
    Ok(json!({"initialized":true,"enabled":enabled,"seq":last}))
}
