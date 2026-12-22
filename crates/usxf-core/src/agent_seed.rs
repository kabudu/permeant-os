//! Experimental greedy continuation profile. Opening a seed never grants a lease.
use crate::{
    compute_sha256, open_packet, seal_packet, EncryptedEnvelope, SigningKey, VerifyingKey,
};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};

pub const MAX_SEED_BYTES: usize = 32 * 1024;
/// Two JSON byte arrays (up to four characters per byte) plus trust metadata.
pub const MAX_REPLAY_REQUEST_BYTES: usize = 9 * MAX_SEED_BYTES;
const MAGIC: &[u8; 4] = b"PAS1";
const DOMAIN: &[u8] = b"PermeantOS/AgentSeedV1/greedy-causal/v1\0";
const OVERHEAD: usize = 4 + 12 + 64 + 16;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Boundary {
    pub agent: String,
    pub session: String,
    pub generation: u64,
    pub predecessor: Option<String>,
    pub epoch: u64,
    pub issued: u64,
    pub expires: u64,
    /// Content digest of the complete model/config/tokenizer/runtime inventory.
    pub profile: String,
    pub policy: String,
    pub memory: String,
    pub witness: String,
    pub objective: String,
    pub cursor: u32,
    /// One unresolved, externally journaled operation for this profile.
    pub operation: String,
    pub request: String,
    pub input_count: u32,
    pub evaluated_count: u32,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentSeedV1 {
    pub boundary: Boundary,
    pub tokens: Vec<u32>,
}

/// Supplied by the independent supervisor, never extracted from the packet.
pub struct TrustedHead<'a> {
    pub signer: &'a VerifyingKey,
    pub digest: &'a str,
    pub session: &'a str,
    pub generation: u64,
    pub fenced_epoch: u64,
    pub now: u64,
}

fn digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|s| {
        s.len() == 64
            && s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    })
}

/// Only the wire bytes may come from untrusted storage. Supply the expected
/// boundary and both digests from independent policy and witness records.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayRecord {
    pub wire: Vec<u8>,
    pub pin: String,
    pub expected: Boundary,
    pub tokens_sha256: String,
}

/// Private input from the authority, never a self-authenticating package.
/// This profile covers prefill followed by one greedy continuation.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayPair {
    pub key: [u8; 32],
    pub signer: [u8; 32],
    pub fenced_epoch: u64,
    pub records: [ReplayRecord; 2],
}

impl ReplayPair {
    /// Verify both generations at the same trusted Unix second. This checks
    /// replay input only, not actual lease revocation or external effects.
    pub fn verify(&self, now: u64) -> Result<AgentSeedV1> {
        let signer = VerifyingKey::from_bytes(&self.signer)?;
        let [base, head] = &self.records;
        let open = |record: &ReplayRecord, generation| -> Result<AgentSeedV1> {
            let seed = AgentSeedV1::open(
                &record.wire,
                &self.key,
                TrustedHead {
                    signer: &signer,
                    digest: &record.pin,
                    session: &base.expected.session,
                    generation,
                    fenced_epoch: self.fenced_epoch,
                    now,
                },
            )?;
            ensure!(seed.boundary == record.expected, "unexpected seed boundary");
            let bytes: Vec<_> = seed.tokens.iter().flat_map(|id| id.to_le_bytes()).collect();
            ensure!(
                compute_sha256(&bytes) == record.tokens_sha256,
                "unwitnessed seed history"
            );
            Ok(seed)
        };
        let first = open(base, 1)?;
        let last = open(head, 2)?;
        let a = &first.boundary;
        let b = &last.boundary;
        ensure!(
            b.predecessor.as_ref() == Some(&base.pin)
                && a.issued <= b.issued
                && a.agent == b.agent
                && a.profile == b.profile
                && a.policy == b.policy
                && a.memory == b.memory
                && a.objective == b.objective
                && a.cursor == b.cursor
                && a.operation == b.operation
                && a.request == b.request,
            "discontinuous seed chain"
        );
        ensure!(
            a.input_count == b.input_count
                && first.tokens.len() == a.input_count as usize
                && last.tokens.len() > first.tokens.len()
                && last.tokens.starts_with(&first.tokens),
            "invalid greedy extension"
        );
        Ok(last)
    }
}

impl Boundary {
    /// Check bounded PAS1 metadata before serializing or verifying a witness.
    /// Token count, dependencies and authority still need separate checks.
    pub fn validate_metadata(&self) -> Result<()> {
        let b = self;
        for id in [&b.agent, &b.session, &b.operation, &b.objective] {
            ensure!(
                (1..=128).contains(&id.len())
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || b"-._:".contains(&c)),
                "invalid seed identifier"
            );
        }
        for hash in [&b.profile, &b.policy, &b.memory, &b.witness, &b.request] {
            ensure!(digest(hash), "invalid seed dependency");
        }
        ensure!(
            b.generation != 0 && b.epoch != 0 && b.issued < b.expires,
            "invalid authority boundary"
        );
        ensure!(
            match &b.predecessor {
                None => b.generation == 1,
                Some(hash) => b.generation > 1 && digest(hash),
            },
            "invalid generation chain"
        );
        ensure!(
            b.input_count > 0
                && b.input_count <= b.evaluated_count
                && b.evaluated_count as usize <= MAX_SEED_BYTES / 4,
            "invalid causal cursor"
        );
        Ok(())
    }
}

impl AgentSeedV1 {
    fn encode(&self) -> Result<Vec<u8>> {
        let b = &self.boundary;
        b.validate_metadata()?;
        let count = u32::try_from(self.tokens.len())?;
        ensure!(
            b.evaluated_count <= count
                && count - b.evaluated_count <= 1
                && self.tokens.len() <= MAX_SEED_BYTES / 4,
            "invalid causal cursor"
        );
        let metadata = serde_json::to_vec(b)?;
        let mut out = DOMAIN.to_vec();
        out.extend(u16::try_from(metadata.len())?.to_le_bytes());
        out.extend(metadata);
        for id in &self.tokens {
            out.extend(id.to_le_bytes());
        }
        ensure!(
            out.len() + OVERHEAD <= MAX_SEED_BYTES,
            "seed exceeds profile budget"
        );
        Ok(out)
    }

    /// Call only after independently checking the boundary and its dependencies.
    pub fn seal(&self, key: &[u8; 32], signer: &SigningKey) -> Result<Vec<u8>> {
        let envelope = seal_packet(&self.encode()?, key, signer)?;
        let mut wire = MAGIC.to_vec();
        wire.extend(envelope.nonce);
        wire.extend(envelope.signature);
        wire.extend(envelope.ciphertext);
        Ok(wire)
    }

    /// Check the current independently accepted object and post-fence epoch.
    /// Dependency resolution and certification must still precede activation.
    pub fn open(wire: &[u8], key: &[u8; 32], head: TrustedHead<'_>) -> Result<Self> {
        ensure!(
            (OVERHEAD..=MAX_SEED_BYTES).contains(&wire.len()) && wire.starts_with(MAGIC),
            "invalid seed frame"
        );
        ensure!(
            compute_sha256(wire) == head.digest,
            "unrecognised seed generation"
        );
        let envelope = EncryptedEnvelope {
            nonce: wire[4..16].to_vec(),
            signature: wire[16..80].to_vec(),
            ciphertext: wire[80..].to_vec(),
            public_key: head.signer.to_bytes().to_vec(),
        };
        let plain = open_packet(&envelope, key)?;
        ensure!(
            plain.starts_with(DOMAIN) && plain.len() >= DOMAIN.len() + 2,
            "wrong seed profile"
        );
        let body = &plain[DOMAIN.len()..];
        let end = 2 + usize::from(u16::from_le_bytes([body[0], body[1]]));
        ensure!(end <= body.len(), "truncated seed metadata");
        let boundary: Boundary = serde_json::from_slice(&body[2..end])?;
        ensure!(
            boundary.session == head.session
                && boundary.generation == head.generation
                && boundary.epoch.checked_add(1) == Some(head.fenced_epoch)
                && (boundary.issued..boundary.expires).contains(&head.now),
            "untrusted seed boundary"
        );
        let (words, tail) = body[end..].as_chunks::<4>();
        ensure!(tail.is_empty(), "truncated token");
        let tokens = words.iter().copied().map(u32::from_le_bytes).collect();
        let seed = Self { boundary, tokens };
        ensure!(seed.encode()? == plain, "noncanonical seed");
        Ok(seed)
    }
}
