#![cfg(feature = "ember")]
use serde_json::json;
use std::{
    io::Write,
    process::{Command, Output, Stdio},
};
use usxf_core::{
    agent_seed::{AgentSeedV1, Boundary},
    compute_sha256, SigningKey,
};

#[test]
fn mirror_requires_independent_pin_and_excludes_local_artifacts() {
    for extra in [
        vec!["--snapshot", ".", "--weights-first"],
        vec!["--snapshot", ".", "--progressive"],
        vec![
            "--artifact-origin",
            "https://mirror",
            "--runtime-sha256",
            "pin",
            "--compact",
        ],
        vec![
            "--artifact-origin",
            "https://mirror",
            "--runtime-sha256",
            "pin",
            "--progressive",
            "--weights-first",
        ],
        vec!["--artifact-origin", "https://mirror"],
        vec![
            "--artifact-origin",
            "https://mirror",
            "--runtime-sha256",
            "pin",
            "--snapshot",
            ".",
        ],
        vec![
            "--artifact-origin",
            "https://mirror",
            "--runtime-sha256",
            "pin",
            "--runtime-bundle",
            "bundle",
        ],
        vec!["--snapshot", ".", "--runtime-sha256", "pin"],
        vec!["--snapshot", ".", "--artifact-ca", "ca.pem"],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_permeant-cli"))
            .args([
                "ember-handoff-drill",
                "--mlx-python",
                "unused",
                "--mlx-script",
                "unused",
            ])
            .args(extra)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(result.stdout.is_empty());
    }
}

fn resume(profile: String, weights: &str, now: u64, int8: bool) -> Output {
    fixture(
        profile,
        weights,
        now,
        int8.then_some("--int8"),
        &[3889, 2660, 517],
        [11, 264, 2813],
    )
}

fn fixture(
    profile: String,
    weights: &str,
    now: u64,
    flag: Option<&str>,
    ids: &[u32],
    expected: [u32; 3],
) -> Output {
    let (&pending, prefix) = ids.split_last().unwrap();
    let checked = flag.is_some() || profile == permeant_ember::Precision::Mixed.profile();
    let signing = SigningKey::from_bytes(&[18; 32]);
    let key = [7; 32];
    let mut seed = AgentSeedV1 {
        tokens: prefix.to_vec(),
        boundary: Boundary {
            agent: "test".into(),
            session: "fixture".into(),
            generation: 1,
            epoch: 3,
            issued: now,
            expires: now + 600,
            predecessor: None,
            profile,
            policy: compute_sha256(b"policy"),
            memory: compute_sha256(b"memory"),
            witness: compute_sha256(b"fixture"),
            objective: "test".into(),
            cursor: 1,
            operation: "private-operation".into(),
            request: compute_sha256(b"request"),
            input_count: prefix.len() as u32,
            evaluated_count: prefix.len() as u32,
        },
    };
    let record = |s: &AgentSeedV1| {
        let wire = s.seal(&key, &signing).unwrap();
        let raw: Vec<_> = s.tokens.iter().flat_map(|id| id.to_le_bytes()).collect();
        json!({"pin":compute_sha256(&wire),"wire":wire,"expected":s.boundary,
               "tokens_sha256":compute_sha256(&raw)})
    };
    let first = record(&seed);
    seed.boundary.generation = 2;
    seed.boundary.predecessor = Some(first["pin"].as_str().unwrap().into());
    seed.tokens.push(pending);
    let input = json!({"records":[first,record(&seed)],"key":key,"signer":signing.verifying_key().to_bytes(),"fenced_epoch":4});
    let expected = expected.map(u32::to_le_bytes).concat();
    let input = if checked {
        json!({"pair":input,"expected_sha256":compute_sha256(&expected)})
    } else {
        input
    };
    let mut child = Command::new(env!("CARGO_BIN_EXE_permeant-cli"))
        .args(["ember-resume", "--weights", weights, "--tokens", "3"])
        .args(flag)
        .env_clear()
        .env("PATH", "/nonexistent")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(&input).unwrap())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn conflicting_precision_is_refused_before_loading() {
    for flags in [
        ["--mixed", "--f32"],
        ["--int8", "--mixed"],
        ["--int8", "--f32"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_permeant-cli"))
            .args(["ember-drill", "--weights", "not-used"])
            .args(flags)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn refuses_wrong_profile_expired_seed_and_bad_weights() {
    let now = chrono::Utc::now().timestamp() as u64;
    for (p, t) in [
        (compute_sha256(b"other"), now),
        (permeant_ember::profile(), 1),
        (permeant_ember::profile(), now),
    ] {
        let out = resume(p, "Cargo.toml", t, false);
        assert!(!out.status.success() && out.stdout.is_empty());
        assert_eq!(
            String::from_utf8(out.stderr).unwrap().trim(),
            "Error: Ember replay refused"
        );
    }
}

#[test]
#[ignore = "requires pinned local Qwen2.5 weights"]
fn offline_resume() {
    let weights = std::env::var("EMBER_WEIGHTS").unwrap();
    let out = resume(
        permeant_ember::profile(),
        &weights,
        chrono::Utc::now().timestamp() as u64,
        false,
    );
    assert!(out.status.success() && out.stderr.is_empty());
    // Greedy MLX continuation for the same snapshot and input IDs.
    assert_eq!(
        out.stdout,
        [11u32, 264, 2813].map(u32::to_le_bytes).concat()
    );
}
#[test]
#[ignore = "requires packed EQ8 weights"]
fn offline_int8_resume() {
    let weights = std::env::var("EMBER_EQ8").unwrap();
    let now = chrono::Utc::now().timestamp() as u64;
    let refused = resume(permeant_ember::profile(), &weights, now, true);
    assert!(!refused.status.success() && refused.stdout.is_empty());
    let out = resume(
        permeant_ember::Precision::Int8.profile(),
        &weights,
        now,
        true,
    );
    let approved = fixture(
        permeant_ember::Precision::Int8.profile(),
        &weights,
        now,
        Some("--int8"),
        &[785, 6722, 315, 9625, 374],
        [12095, 13, 1084],
    );
    assert!(approved.status.success());
    assert_eq!(
        approved.stdout,
        [12095u32, 13, 1084].map(u32::to_le_bytes).concat()
    );
    // This near-tie actually diverges under EQ8. Do not emit the
    // continuation when the controller expects the MLX/F32 result.
    assert!(!out.status.success() && out.stdout.is_empty());
    assert_eq!(
        String::from_utf8(out.stderr).unwrap().trim(),
        "Error: Ember replay refused"
    );
}

#[test]
#[ignore = "requires pinned local Qwen2.5 weights"]
fn offline_mixed_replay_checks_profile_and_output() {
    use permeant_ember::Precision;
    let weights = std::env::var("EMBER_WEIGHTS").unwrap();
    let now = chrono::Utc::now().timestamp() as u64;
    let run = |mode: Precision, ids| {
        fixture(
            mode.profile(),
            &weights,
            now,
            Some("--mixed"),
            &[3889, 2660, 517],
            ids,
        )
    };
    let expected = [11, 264, 2813];
    if Precision::preferred_recovery() == Precision::Mixed {
        let automatic = resume(Precision::Mixed.profile(), &weights, now, false);
        assert!(automatic.status.success());
        assert_eq!(automatic.stdout, expected.map(u32::to_le_bytes).concat());
    }
    let ok = run(Precision::Mixed, expected);
    assert!(ok.status.success());
    assert_eq!(ok.stdout, expected.map(u32::to_le_bytes).concat());
    for bad in [
        run(Precision::F32, expected),
        run(Precision::Int8, expected),
        run(Precision::Mixed, [11, 264, 2814]),
    ] {
        assert!(!bad.status.success() && bad.stdout.is_empty());
    }
}
