use permeant_orchestrator::seed::{attest, history_digest, Observation, SeedSupervisor};
use std::{fs, path::PathBuf, process::Command};
use usxf_core::{agent_seed::Boundary, compute_sha256, SigningKey};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("seed-test-{:032x}", rand::random::<u128>()));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn autonomous_recovery_excludes_the_fault_and_persists_one_completion() {
    for at in [2, 9, 17] {
        let scratch = Scratch::new();
        let dir = scratch.0.join("state");
        let output = Command::new(env!("CARGO_BIN_EXE_permeant-cli"))
            .args([
                "seed-integrity-drill",
                "--fault-at",
                &at.to_string(),
                "--state-dir",
            ])
            .arg(&dir)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(report["restored_generation"], at - 1);
        assert_eq!(report["exact_ids"], at + 1);
        assert_eq!(report["source_write_rejected"], true);
        assert_eq!(report["duplicate_rejected"], true);
        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("gateway.json")).unwrap()).unwrap();
        assert_eq!(state["epoch"], 2);
        assert_eq!(state["active"], true);
        let effects = state["completed"].as_array().unwrap();
        assert_eq!(effects.len(), 2);
        assert!(effects.contains(&1.into()) && effects.contains(&2.into()));
        let seeds = dir.join("seeds");
        assert_eq!(fs::read_dir(&seeds).unwrap().count(), at as usize);
        for i in 1..at {
            let wire = fs::read(seeds.join(format!("{i}.pas1"))).unwrap();
            assert!(wire.starts_with(b"PAS1"));
            if i == at - 1 {
                assert_eq!(
                    fs::read_to_string(seeds.join("head")).unwrap(),
                    compute_sha256(&wire)
                );
            }
        }
        assert!(!seeds.join(format!("{at}.pas1")).exists());
    }
}

fn first() -> Boundary {
    Boundary {
        agent: "agent".into(),
        session: "test".into(),
        generation: 1,
        predecessor: None,
        epoch: 7,
        issued: 10,
        expires: u64::MAX,
        profile: compute_sha256(b"profile"),
        policy: compute_sha256(b"policy"),
        memory: compute_sha256(b"memory"),
        witness: history_digest(&[1, 2]).unwrap(),
        objective: "finish".into(),
        cursor: 1,
        operation: "op".into(),
        request: compute_sha256(b"request"),
        input_count: 2,
        evaluated_count: 2,
    }
}

#[test]
fn refusal_stops_future_publication_and_never_skips_the_fence() {
    for fault in [
        "first",
        "expired",
        "signature",
        "fork",
        "stale",
        "prefix",
        "head",
        "object",
        "fence-error",
        "wrong-epoch",
        "partial",
        "session",
    ] {
        let scratch = Scratch::new();
        let dir = scratch.0.join("store");
        let witness = SigningKey::from_bytes(&[1; 32]);
        let mut supervisor = SeedSupervisor::create(
            &dir,
            "test".into(),
            7,
            [2; 32],
            SigningKey::from_bytes(&[3; 32]),
            witness.verifying_key(),
        )
        .unwrap();
        let mut b = first();
        if fault != "first" {
            let sig = attest(&b, &witness).unwrap();
            let result = supervisor
                .observe(b.clone(), &sig, &[1, 2], |_| panic!("healthy cut fenced"))
                .unwrap();
            let Observation::Published { pin, .. } = result else {
                panic!("early recovery")
            };
            b.generation = 2;
            b.predecessor = Some(pin);
            b.witness = history_digest(&[1, 2, 3]).unwrap();
            b.evaluated_count = 3;
        }
        let mut ids = vec![1, 2, 4];
        match fault {
            "expired" => b.expires = 11,
            "fork" => b.predecessor = Some(compute_sha256(b"fork")),
            "stale" => b = first(),
            "prefix" => {
                ids[0] = 5;
                b.witness = history_digest(&ids).unwrap();
            }
            "head" => fs::write(dir.join("head"), b"wrong").unwrap(),
            "object" => fs::write(dir.join("1.pas1"), b"bad").unwrap(),
            "partial" => {
                fs::write(dir.join("head.next"), b"incomplete").unwrap();
                ids[2] = 3;
            }
            "session" => b.session = "other".into(),
            _ => {}
        }
        let sig = attest(&b, &witness).unwrap();
        if fault == "signature" {
            b.issued += 1;
        }
        let mut fenced = false;
        let result = supervisor.observe(b.clone(), &sig, &ids, |epoch| {
            assert_eq!(epoch, 7);
            fenced = true;
            if fault == "fence-error" {
                anyhow::bail!("offline");
            }
            Ok(if fault == "wrong-epoch" { 7 } else { 8 })
        });
        assert!(fenced && result.is_err(), "{fault}");
        assert!(supervisor
            .observe(b, &sig, &ids, |_| panic!("second fence"))
            .is_err());
        if fault == "partial" {
            assert_eq!(
                fs::read_to_string(dir.join("head")).unwrap(),
                compute_sha256(&fs::read(dir.join("1.pas1")).unwrap())
            );
        }
    }
}
