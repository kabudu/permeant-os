//! Event-driven PAS1 publication for one independently witnessed greedy task.
//! Run on a trusted blocking worker, outside the source's write domain.
use anyhow::{ensure, Context, Result};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use usxf_core::{
    agent_seed::{AgentSeedV1, Boundary, TrustedHead, MAX_SEED_BYTES},
    compute_sha256, Signature, Signer, SigningKey, VerifyingKey,
};

const DOMAIN: &[u8] = b"PermeantOS/witnessed-greedy-cut/v1\0";

/// Digest of the exact token history, including the pending token if present.
pub fn history_digest(ids: &[u32]) -> Result<String> {
    ensure!(ids.len() <= MAX_SEED_BYTES / 4, "oversized token history");
    Ok(compute_sha256(
        &ids.iter()
            .flat_map(|id| id.to_le_bytes())
            .collect::<Vec<_>>(),
    ))
}

fn message(boundary: &Boundary) -> Result<Vec<u8>> {
    boundary.validate_metadata()?;
    let mut bytes = DOMAIN.to_vec();
    serde_json::to_writer(&mut bytes, boundary)?;
    Ok(bytes)
}

/// The independent witness signs its own expected boundary, never the source's
/// observation. The witness field is the little-endian history digest here.
pub fn attest(boundary: &Boundary, witness: &SigningKey) -> Result<Signature> {
    Ok(witness.sign(&message(boundary)?))
}

pub enum Observation {
    Published {
        generation: u64,
        pin: String,
    },
    /// Private replay only. Activation still requires gateway certification.
    Recovered(Box<AgentSeedV1>),
}

struct Head {
    boundary: Boundary,
    pin: String,
    count: usize,
}

/// One writer per new private directory. Only the live supervisor holds
/// authority; the disk head alone is never sufficient for recovery.
pub struct SeedSupervisor {
    dir: PathBuf,
    key: [u8; 32],
    publisher: SigningKey,
    witness: VerifyingKey,
    session: String,
    epoch: u64,
    head: Option<Head>,
    stopped: bool,
}

impl SeedSupervisor {
    /// Use a fresh session and dedicated witness key. Never share the directory
    /// or signing keys with the source. The parent directory must be trusted.
    pub fn create(
        dir: &Path,
        session: String,
        epoch: u64,
        key: [u8; 32],
        publisher: SigningKey,
        witness: VerifyingKey,
    ) -> Result<Self> {
        ensure!(
            publisher.verifying_key() != witness,
            "distinct witness required"
        );
        ensure!(
            epoch > 0 && epoch < u64::MAX && (1..=128).contains(&session.len()),
            "invalid session"
        );
        fs::create_dir(dir)?;
        Ok(Self {
            dir: dir.into(),
            key,
            publisher,
            witness,
            session,
            epoch,
            head: None,
            stopped: false,
        })
    }

    /// Call for every runtime cut, not only on alerts. The trusted gateway
    /// callback must durably fence the supplied source epoch, returning its
    /// successor. Any failure stops publication. Only a witnessed divergence
    /// permits automatic recovery; authority or storage errors fail closed.
    pub fn observe(
        &mut self,
        expected: Boundary,
        signature: &Signature,
        actual: &[u32],
        fence: impl FnOnce(u64) -> Result<u64>,
    ) -> Result<Observation> {
        ensure!(!self.stopped, "seed stream stopped");
        self.stopped = true;
        let result = self.publish(expected, signature, actual);
        if let Ok(Some(published)) = result {
            self.stopped = false;
            return Ok(published);
        }
        let epoch = fence(self.epoch)?;
        ensure!(epoch == self.epoch + 1, "incorrect fence epoch");
        result?;
        self.restore(epoch)
    }

    fn publish(
        &mut self,
        b: Boundary,
        signature: &Signature,
        ids: &[u32],
    ) -> Result<Option<Observation>> {
        self.witness
            .verify_strict(&message(&b)?, signature)
            .context("untrusted cut")?;
        let now = u64::try_from(chrono::Utc::now().timestamp())?;
        ensure!(
            b.session == self.session
                && b.epoch == self.epoch
                && (b.issued..b.expires).contains(&now),
            "wrong or expired cut"
        );
        let previous = self.head.as_ref();
        let count = previous.map_or(0, |h| h.count);
        if let Some(h) = previous {
            let a = &h.boundary;
            ensure!(
                b.generation == a.generation + 1
                    && b.predecessor.as_ref() == Some(&h.pin)
                    && b.issued >= a.issued
                    && b.input_count == a.input_count
                    && b.agent == a.agent
                    && b.objective == a.objective
                    && b.policy == a.policy
                    && b.profile == a.profile
                    && b.memory == a.memory
                    && b.operation == a.operation
                    && b.request == a.request
                    && b.cursor == a.cursor,
                "discontinuous cut"
            );
        } else {
            ensure!(
                b.generation == 1 && b.predecessor.is_none(),
                "missing initial cut"
            );
        }
        if ids.len() > MAX_SEED_BYTES / 4 || history_digest(ids)? != b.witness {
            return Ok(None);
        }
        ensure!(ids.len() > count, "no history progress");
        if let Some(h) = previous {
            ensure!(
                history_digest(&ids[..count])? == h.boundary.witness,
                "rewritten prefix"
            );
        } else {
            ensure!(ids.len() == b.input_count as usize, "expected prefill");
        }
        let generation = b.generation;
        let seed = AgentSeedV1 {
            boundary: b,
            tokens: ids.to_vec(),
        };
        let wire = seed.seal(&self.key, &self.publisher)?;
        let pin = compute_sha256(&wire);
        self.commit(generation, &wire, &pin)?;
        self.head = Some(Head {
            boundary: seed.boundary,
            pin: pin.clone(),
            count: ids.len(),
        });
        Ok(Some(Observation::Published { generation, pin }))
    }

    fn check_head(&self) -> Result<()> {
        let path = self.dir.join("head");
        if let Some(h) = &self.head {
            ensure!(read(&path, 71)? == h.pin.as_bytes(), "seed head changed");
        } else {
            ensure!(!path.try_exists()?, "unexpected seed head");
        }
        Ok(())
    }

    fn commit(&self, generation: u64, wire: &[u8], pin: &str) -> Result<()> {
        let mut object = File::create_new(self.dir.join(format!("{generation}.pas1")))?;
        object.write_all(wire)?;
        object.sync_all()?;
        self.sync_dir()?;
        let next = self.dir.join("head.next");
        let mut staged = File::create_new(&next)?;
        staged.write_all(pin.as_bytes())?;
        staged.sync_all()?;
        self.check_head()?;
        fs::rename(next, self.dir.join("head"))?;
        self.sync_dir()
    }

    fn sync_dir(&self) -> Result<()> {
        #[cfg(unix)]
        File::open(&self.dir)?.sync_all()?;
        Ok(())
    }

    fn restore(&self, fenced_epoch: u64) -> Result<Observation> {
        let h = self.head.as_ref().context("no clean seed")?;
        self.check_head()?;
        let generation = h.boundary.generation;
        let wire = read(&self.dir.join(format!("{generation}.pas1")), MAX_SEED_BYTES)?;
        let seed = AgentSeedV1::open(
            &wire,
            &self.key,
            TrustedHead {
                signer: &self.publisher.verifying_key(),
                digest: &h.pin,
                session: &self.session,
                generation,
                fenced_epoch,
                now: chrono::Utc::now().timestamp().try_into()?,
            },
        )?;
        ensure!(
            seed.boundary == h.boundary && history_digest(&seed.tokens)? == h.boundary.witness,
            "replay certification failed"
        );
        Ok(Observation::Recovered(Box::new(seed)))
    }
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    ensure!(fs::symlink_metadata(path)?.is_file(), "invalid seed object");
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "oversized seed object");
    Ok(bytes)
}
