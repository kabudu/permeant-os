//! Private pipe bridge for the local drill. Never pass key material in argv.
use anyhow::{ensure, Result};
use serde::Deserialize;
use std::io::{self, Read};
use usxf_core::{
    agent_seed::{AgentSeedV1, TrustedHead, MAX_SEED_BYTES},
    compute_sha256, SigningKey, VerifyingKey,
};

#[derive(Deserialize)]
#[serde(tag = "action", deny_unknown_fields)]
enum Request {
    Seal {
        seed: Box<AgentSeedV1>,
        key: [u8; 32],
        signing: [u8; 32],
    },
    Open {
        wire: Vec<u8>,
        key: [u8; 32],
        signer: [u8; 32],
        digest: String,
        session: String,
        generation: u64,
        fenced_epoch: u64,
        now: u64,
    },
}

fn main() -> Result<()> {
    let mut buf = Vec::new();
    let limit = MAX_SEED_BYTES * 5;
    io::stdin().take((limit + 1) as u64).read_to_end(&mut buf)?;
    ensure!(buf.len() <= limit, "oversized bridge request");
    match serde_json::from_slice(&buf)? {
        Request::Seal { seed, key, signing } => {
            let signer = SigningKey::from_bytes(&signing);
            let wire = seed.seal(&key, &signer)?;
            serde_json::to_writer(
                io::stdout(),
                &serde_json::json!({
                    "digest": compute_sha256(&wire), "wire":wire, "signer":signer.verifying_key().to_bytes()
                }),
            )?;
        }
        Request::Open {
            wire,
            key,
            signer,
            digest,
            session,
            generation,
            fenced_epoch,
            now,
        } => {
            let signer = VerifyingKey::from_bytes(&signer)?;
            let seed = AgentSeedV1::open(
                &wire,
                &key,
                TrustedHead {
                    signer: &signer,
                    digest: &digest,
                    session: &session,
                    generation,
                    fenced_epoch,
                    now,
                },
            )?;
            serde_json::to_writer(io::stdout(), &seed)?;
        }
    }
    Ok(())
}
