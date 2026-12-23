use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Output, Stdio};
use usxf_core::{
    agent_seed::{AgentSeedV1, Boundary, MAX_REPLAY_REQUEST_BYTES},
    compute_sha256, SigningKey,
};

fn fixture(change: impl FnOnce(&mut AgentSeedV1)) -> Value {
    let signing = SigningKey::from_bytes(&[19; 32]);
    let key = [27; 32];
    let record = |seed: &AgentSeedV1| {
        let wire = seed.seal(&key, &signing).unwrap();
        let ids: Vec<_> = seed.tokens.iter().flat_map(|id| id.to_le_bytes()).collect();
        json!({"wire": wire, "pin": compute_sha256(&wire), "expected": seed.boundary,
               "tokens_sha256": compute_sha256(&ids)})
    };
    let mut seed = AgentSeedV1 {
        boundary: Boundary {
            agent: "private-agent".into(),
            session: "private-session".into(),
            generation: 1,
            predecessor: None,
            epoch: 7,
            issued: 10,
            expires: u64::MAX,
            profile: compute_sha256(b"profile"),
            policy: compute_sha256(b"policy"),
            memory: compute_sha256(b"memory"),
            witness: compute_sha256(b"first"),
            objective: "confirm".into(),
            cursor: 1,
            operation: "reserve".into(),
            request: compute_sha256(b"request"),
            input_count: 2,
            evaluated_count: 2,
        },
        tokens: vec![100001, 4],
    };
    let base = record(&seed);
    seed.boundary.generation = 2;
    seed.boundary.predecessor = Some(base["pin"].as_str().unwrap().into());
    seed.boundary.witness = compute_sha256(b"second");
    seed.tokens.push(65539);
    change(&mut seed);
    json!({"key": key, "signer": signing.verifying_key().to_bytes(),
           "fenced_epoch": 8, "records": [base, record(&seed)]})
}

fn run(bytes: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_permeant-cli"))
        .arg("seed-verify")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(bytes).unwrap();
    child.wait_with_output().unwrap()
}

fn refused(request: Value) {
    let output = run(&serde_json::to_vec(&request).unwrap());
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert_eq!(
        String::from_utf8(output.stderr).unwrap().trim(),
        "Error: seed replay refused"
    );
}

#[test]
fn emits_only_public_counts_and_no_authority() {
    let pair = fixture(|_| {});
    let output = run(&serde_json::to_vec(&pair).unwrap());
    assert!(output.status.success() && output.stderr.is_empty());
    let sizes = [0, 1].map(|i| pair["records"][i]["wire"].as_array().unwrap().len());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        json!({
            "profile":"PAS1-greedy-pair", "generation":2, "token_count":3,
            "evaluated_count":2, "envelope_bytes":sizes, "write_authorised":false
        })
    );
}

#[test]
fn even_individually_signed_and_pinned_records_must_form_one_history() {
    refused(fixture(|s| s.tokens[0] += 1));
    refused(fixture(|s| s.tokens.truncate(2)));
    refused(fixture(|s| {
        s.boundary.predecessor = Some(compute_sha256(b"fork"))
    }));
    refused(fixture(|s| s.boundary.issued = 9));
    refused(fixture(|s| s.boundary.session.push('x')));
    refused(fixture(|s| s.boundary.policy = compute_sha256(b"other")));
    refused(fixture(|s| s.boundary.request = compute_sha256(b"other")));
    refused(fixture(|s| s.boundary.expires = 11));
}

#[test]
fn independent_inputs_cannot_be_ignored() {
    for field in [
        "/records/0/pin",
        "/records/1/pin",
        "/records/0/tokens_sha256",
        "/records/1/tokens_sha256",
        "/records/1/expected/memory",
    ] {
        let mut pair = fixture(|_| {});
        *pair.pointer_mut(field).unwrap() = json!(compute_sha256(b"other"));
        refused(pair);
    }
    let mut pair = fixture(|_| {});
    pair["fenced_epoch"] = json!(7);
    refused(pair);
}

#[test]
fn parse_errors_are_bounded_and_redacted() {
    for bytes in [
        br#"{"private-agent":"secret"}"#.to_vec(),
        vec![b' '; MAX_REPLAY_REQUEST_BYTES + 1],
    ] {
        let output = run(&bytes);
        assert!(!output.status.success() && output.stdout.is_empty());
        assert!(!String::from_utf8(output.stderr)
            .unwrap()
            .contains("private-agent"));
    }
}
