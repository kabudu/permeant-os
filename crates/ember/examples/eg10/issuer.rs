use anyhow::Result;
use permeant_ember::{
    eg10::{self, Ledger, Metric},
    Precision,
};
use std::time::{SystemTime, UNIX_EPOCH};
use usxf_core::{
    agent_seed::{AgentSeedV1, Boundary, ReplayPair, ReplayRecord},
    compute_sha256, SigningKey,
};
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

pub fn issue(
    id: usize,
    key: [u8; 32],
    signing: [u8; 32],
    ids: &[u32],
    metric: Metric,
    ledger: &Ledger<'_>,
) -> Result<ReplayPair> {
    let signer = SigningKey::from_bytes(&signing);
    let issued = now();
    let record = |generation, predecessor, tokens: Vec<u32>| -> Result<ReplayRecord> {
        let digest = compute_sha256(
            &tokens
                .iter()
                .flat_map(|x| x.to_le_bytes())
                .collect::<Vec<_>>(),
        );
        let seed = AgentSeedV1 {
            boundary: Boundary {
                agent: "dashboard".into(),
                session: format!("eg10-{id}"),
                generation,
                predecessor,
                issued,
                expires: issued + 120,
                epoch: 1,
                profile: Precision::Mixed.profile(),
                policy: eg10::policy(),
                memory: ledger.digest()?,
                witness: digest.clone(),
                objective: metric.objective().into(),
                cursor: 1,
                operation: "report".into(),
                request: compute_sha256(format!("settled-{id}").as_bytes()),
                input_count: ids.len().try_into()?,
                evaluated_count: ids.len().try_into()?,
            },
            tokens,
        };
        let wire = seed.seal(&key, &signer)?;
        Ok(ReplayRecord {
            pin: compute_sha256(&wire),
            wire,
            expected: seed.boundary,
            tokens_sha256: digest,
        })
    };
    let first = record(1, None, ids.to_vec())?;
    let mut prefix = ids.to_vec();
    prefix.push(20485);
    let last = record(2, Some(first.pin.clone()), prefix)?;
    Ok(ReplayPair {
        key,
        signer: signer.verifying_key().to_bytes(),
        fenced_epoch: 2,
        records: [first, last],
    })
}
