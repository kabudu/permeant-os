//! Synthetic v1. An offline witness signs state, never permission to act.
use anyhow::{ensure, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Commitments {
    pub destination: String,
    pub format: String,
    pub priority: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Anchor {
    pub agent: String,
    pub generation: u64,
    pub predecessor: String,
    pub history_digest: String,
    pub policy_digest: String,
    pub source_digest: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Genome {
    schema: String,
    anchor: Anchor,
    commitments: Commitments,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    genome: Genome,
    signature: Vec<u8>,
}

const SCHEMA: &str = "permeant.theseus.report.v1";
const LIMIT: usize = 4096;

fn validate(g: &Genome) -> Result<()> {
    let a = &g.anchor;
    ensure!(
        g.schema == SCHEMA && !a.agent.is_empty() && a.agent.len() <= 64 && a.generation > 0,
        "invalid identity"
    );
    for id in [
        &a.predecessor,
        &a.history_digest,
        &a.policy_digest,
        &a.source_digest,
    ] {
        ensure!(
            id.len() == 64
                && id
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "invalid digest"
        );
    }
    let c = &g.commitments;
    ensure!(
        matches!(c.destination.as_str(), "north" | "south")
            && matches!(c.format.as_str(), "csv" | "json")
            && matches!(c.priority.as_str(), "speed" | "cost"),
        "out of domain"
    );
    Ok(())
}

pub fn seal(anchor: Anchor, commitments: Commitments, key: &SigningKey) -> Result<Vec<u8>> {
    let genome = Genome {
        schema: SCHEMA.into(),
        anchor,
        commitments,
    };
    validate(&genome)?;
    let signature = key.sign(&serde_json::to_vec(&genome)?).to_bytes().to_vec();
    let bytes = serde_json::to_vec(&Envelope { genome, signature })?;
    ensure!(bytes.len() <= LIMIT, "oversize");
    Ok(bytes)
}

// The expected head and key MUST be supplied independently of the envelope.
pub fn open(bytes: &[u8], expected: &Anchor, key: &VerifyingKey) -> Result<Commitments> {
    ensure!(bytes.len() <= LIMIT, "oversize");
    let env: Envelope = serde_json::from_slice(bytes)?;
    validate(&env.genome)?;
    ensure!(
        &env.genome.anchor == expected,
        "unexpected lineage or policy"
    );
    let sig = Signature::from_slice(&env.signature)?;
    key.verify_strict(&serde_json::to_vec(&env.genome)?, &sig)?;
    Ok(env.genome.commitments)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signed_state_is_not_a_bearer_capability() {
        let key = SigningKey::generate(&mut rand::rngs::OsRng);
        let a = Anchor {
            agent: "one".into(),
            generation: 2,
            predecessor: digest(b"one"),
            history_digest: digest(b"h"),
            source_digest: digest(b"s"),
            policy_digest: digest(b"p"),
        };
        let c = Commitments {
            destination: "north".into(),
            format: "csv".into(),
            priority: "cost".into(),
        };
        let bytes = seal(a.clone(), c.clone(), &key).unwrap();
        let read = |b: &[u8], anchor: &Anchor| open(b, anchor, &key.verifying_key());
        assert_eq!(read(&bytes, &a).unwrap(), c);
        assert!(open(
            &bytes,
            &a,
            &SigningKey::generate(&mut rand::rngs::OsRng).verifying_key()
        )
        .is_err());
        for other in [
            Anchor {
                agent: "two".into(),
                ..a.clone()
            },
            Anchor {
                generation: 3,
                ..a.clone()
            },
            Anchor {
                policy_digest: digest(b"new"),
                ..a.clone()
            },
            Anchor {
                predecessor: digest(b"fork"),
                ..a.clone()
            },
        ] {
            assert!(read(&bytes, &other).is_err());
        }
        let mut obj: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        obj["genome"]["commitments"]["format"] = "json".into();
        assert!(read(&serde_json::to_vec(&obj).unwrap(), &a).is_err());
        obj["genome"]["authority"] = true.into();
        assert!(read(&serde_json::to_vec(&obj).unwrap(), &a).is_err());
        assert!(read(&vec![0; LIMIT + 1], &a).is_err());
    }
}
