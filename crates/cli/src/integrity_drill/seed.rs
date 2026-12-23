//! Local deterministic workload, using the existing durable integrity gateway.
use super::{lock_gateway, Gateway, RecoveryEpoch, WriteLease};
use anyhow::{ensure, Context, Result};
use permeant_orchestrator::seed::{attest, history_digest, Observation, SeedSupervisor};
use std::fs::{self, File};
use std::path::Path;
use usxf_core::{agent_seed::Boundary, compute_sha256, SigningKey};

fn advance(ids: &mut Vec<u32>) -> Result<()> {
    let last = ids.last().context("empty replay")?;
    ids.push(last + 7);
    Ok(())
}

pub(crate) fn run(dir: &Path, fault_at: u32) -> Result<()> {
    fs::create_dir(dir)?;
    File::create_new(dir.join("gateway.lock"))?;
    let witness = SigningKey::from_bytes(&rand::random());
    let session = format!("{:032x}", rand::random::<u128>());
    let mut supervisor = SeedSupervisor::create(
        &dir.join("seeds"),
        session.clone(),
        1,
        rand::random(),
        SigningKey::from_bytes(&rand::random()),
        witness.verifying_key(),
    )?;
    let (mut gateway, _) = Gateway::new();
    gateway.epoch = 1;
    let source = WriteLease(gateway.epoch);
    ensure!(gateway.write(source, 1), "initial effect refused");
    gateway.persist(dir)?;
    drop(gateway);

    let mut runtime = vec![3, 10];
    let mut parent = None;
    for step in 1..=fault_at {
        let reference: Vec<_> = (0..=step).map(|i| 3 + i * 7).collect();
        let issued = u64::try_from(chrono::Utc::now().timestamp())?;
        let cut = Boundary {
            agent: "sequence".into(),
            session: session.clone(),
            generation: step.into(),
            predecessor: parent.take(),
            epoch: source.0,
            issued,
            expires: issued + 300,
            profile: compute_sha256(b"plus-seven-u32-v1"),
            policy: compute_sha256(b"exact"),
            memory: compute_sha256(b"completed-1"),
            witness: history_digest(&reference)?,
            objective: "continue".into(),
            cursor: 1,
            operation: "2".into(),
            request: compute_sha256(b"complete-sequence"),
            input_count: 2,
            evaluated_count: step + 1,
        };
        let signature = attest(&cut, &witness)?;
        if step == fault_at {
            runtime[0] ^= 1;
        }
        let observation = supervisor.observe(cut, &signature, &runtime, |epoch| {
            let _lock = lock_gateway(dir)?;
            let mut gateway = Gateway::reopen(dir)?;
            ensure!(gateway.active && gateway.epoch == epoch, "stale fence");
            let fence = gateway.fence()?;
            gateway.persist(dir)?;
            let mut fenced = Gateway::reopen(dir)?;
            ensure!(
                !fenced.active && fenced.epoch == fence.0 && !fenced.write(source, 2),
                "source still active"
            );
            Ok(fence.0)
        })?;
        match observation {
            Observation::Published { pin, .. } => {
                parent = Some(pin);
                advance(&mut runtime)?;
            }
            Observation::Recovered(seed) => {
                drop(runtime);
                ensure!(
                    seed.boundary.generation + 1 == u64::from(step),
                    "unexpected rollback"
                );
                let mut ids = seed.tokens;
                advance(&mut ids)?;
                ensure!(ids == reference, "continuation mismatch");
                let bytes: Vec<_> = ids.iter().flat_map(|id| id.to_le_bytes()).collect();
                let _lock = lock_gateway(dir)?;
                let mut gateway = Gateway::reopen(dir)?;
                ensure!(
                    gateway.completed.contains(&1) && gateway.unresolved.is_empty(),
                    "unreconciled gateway"
                );
                let target = gateway.activate_target(
                    RecoveryEpoch(source.0 + 1),
                    &bytes,
                    &history_digest(&reference)?,
                )?;
                ensure!(
                    !gateway.write(source, 2)
                        && !gateway.write(target, 1)
                        && gateway.write(target, 2),
                    "incorrect write authority"
                );
                gateway.persist(dir)?;
                let mut persisted = Gateway::reopen(dir)?;
                ensure!(
                    !persisted.write(target, 2) && !persisted.write(source, 3),
                    "duplicate or stale write"
                );
                println!(
                    "{}",
                    serde_json::json!({
                        "fault_generation": step, "restored_generation": seed.boundary.generation,
                        "fenced_epoch": target.0, "source_write_rejected": true,
                        "exact_ids": ids.len(), "completed_operations": persisted.completed.len(),
                        "duplicate_rejected": true, "kv_bytes": 0,
                    })
                );
                return Ok(());
            }
        }
    }
    anyhow::bail!("corruption undetected")
}
