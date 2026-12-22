use serde_json::{json, Value};
use std::io::Write;
use std::process::{Command, Output, Stdio};

fn plan(input: &Value) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_permeant-cli"))
        .arg("seed-plan")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(input).unwrap())
        .unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn planner_respects_policy_and_budget() {
    let mut input: Value = serde_json::from_str(include_str!("seed-plan.example.json")).unwrap();
    let output = plan(&input);
    assert!(output.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap(),
        json!({"path":"delta","predicted_us":2775000})
    );
    input["candidates"][1]["base_verified"] = json!(false);
    let output = plan(&input);
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["path"],
        "seed"
    );
    input["budget"]["require_exact_cache"] = json!(true);
    let output = plan(&input);
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["path"],
        "full"
    );
    input["budget"]["max_working_bytes"] = json!(1);
    let output = plan(&input);
    assert!(!output.status.success() && output.stdout.is_empty());
    input["budget"]["max_working_bytes"] = json!(u64::MAX);
    input["budget"]["max_fetch_bytes"] = json!(u64::MAX);
    input["candidates"][2]["fetch_bytes"] = json!(u64::MAX);
    input["budget"]["bytes_per_second"] = json!(1);
    assert!(!plan(&input).status.success());
}
