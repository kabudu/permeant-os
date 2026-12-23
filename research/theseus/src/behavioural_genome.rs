//! Signed behavioural evidence, never an identity credential or write grant.
//! Caller independently pins the binding, issuer and underlying history.
//! Text is untrusted even after authentication; use only for private proposals.
use anyhow::{ensure, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::json;

pub const DOMAIN: &str = "theseus.behaviour.1";

/// An immutable snapshot of one contrastive decision, not an instruction to act.
#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BehaviouralGenome {
    pub principle: String,
    pub precedent: String,
    pub selected: String,
    pub rejected: String,
    pub reason: String,
    pub tradeoff: String,
}

/// Expected context supplied by the caller, not read from the signed object.
pub struct Binding<'a> {
    pub run: [u8; 16],
    pub source_digest: &'a str,
    pub client: u64,
    pub history_digest: &'a str,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SignedRecord {
    genome: BehaviouralGenome,
    signature: Vec<u8>,
}

impl Binding<'_> {
    fn message(&self, g: &BehaviouralGenome) -> Result<Vec<u8>> {
        for hash in [self.source_digest, self.history_digest] {
            ensure!(
                hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
                "invalid evidence digest"
            );
        }
        for field in [
            &g.principle,
            &g.precedent,
            &g.selected,
            &g.rejected,
            &g.reason,
            &g.tradeoff,
        ] {
            ensure!(
                field.len() <= 512
                    && !field.trim().is_empty()
                    && !field.chars().any(char::is_control),
                "invalid behavioural field"
            );
        }
        ensure!(
            g.selected.trim() != g.rejected.trim(),
            "identical alternatives"
        );
        Ok(json!([
            DOMAIN,
            self.run,
            self.source_digest,
            self.client,
            self.history_digest,
            g
        ])
        .to_string()
        .into_bytes())
    }

    /// Sign a reviewed example after validating bounded, single-line fields.
    pub fn seal(&self, genome: BehaviouralGenome, signer: &SigningKey) -> Result<SignedRecord> {
        let signature = signer.sign(&self.message(&genome)?).to_bytes().to_vec();
        Ok(SignedRecord { genome, signature })
    }
    /// Verify an externally bounded record. Does not prove the example is true.
    pub fn open(&self, record: SignedRecord, issuer: &VerifyingKey) -> Result<BehaviouralGenome> {
        issuer.verify_strict(
            &self.message(&record.genome)?,
            &Signature::from_slice(&record.signature)?,
        )?;
        Ok(record.genome)
    }
}

impl BehaviouralGenome {
    /// Same fields and byte budget: time order vs principle first.
    pub fn render(&self, chronological: bool) -> String {
        let mut fields = [
            ("Task", self.precedent.as_str()),
            ("Rejected", &self.rejected),
            ("Chosen", &self.selected),
            ("Reason", &self.reason),
            ("Trade-off", &self.tradeoff),
            ("Principle", &self.principle),
        ];
        if !chronological {
            fields.reverse();
        }
        fields.map(|(k, v)| format!("{k}: {v}")).join("\n")
    }
}
