#![cfg(all(unix, feature = "ember"))]
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
};

fn setup(script: &str) -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().canonicalize().unwrap();
    let repo = d.join("source");
    fs::create_dir(&repo).unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["commit", "--allow-empty", "-qm", "test"],
        vec!["clone", "-q", ".", "../standby"],
    ] {
        assert!(Command::new("git")
            .current_dir(&repo)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null"
            ])
            .args(args)
            .status()
            .unwrap()
            .success());
    }
    for (name, body) in [
        ("primary", script),
        ("secondary", "test -f draft && echo resumed > completed"),
    ] {
        let file = d.join(name);
        fs::write(&file, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(file, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let job = json!({"source":"codex","replacement":"neon","repo":"source","standby":"standby",
        "codex":d.join("primary"),"neon":d.join("secondary"),"state":"state","key":"key",
        "output":".","files":["draft","completed"],"task":"continue"});
    fs::write(d.join("job"), job.to_string()).unwrap();
    fs::set_permissions(d.join("job"), fs::Permissions::from_mode(0o600)).unwrap();
    assert!(Command::new(env!("CARGO_BIN_EXE_permeant-cli"))
        .current_dir(&d)
        .args(["workspace", "keygen", "key"])
        .status()
        .unwrap()
        .success());
    t
}

fn service(dir: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_permeant-cli"));
    c.current_dir(dir)
        .args(["seed-recover", "--config", "job", "--workspace", "--watch"]);
    c
}

#[test]
fn normal_exit_and_failure_without_progress_do_not_promote() {
    for (script, success) in [("exit 0", true), ("exit 1", false)] {
        let t = setup(script);
        let result = service(t.path()).output().unwrap();
        assert_eq!(
            result.status.success(),
            success,
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(!String::from_utf8_lossy(&result.stdout).contains("restored"));
        assert!(!service(t.path()).output().unwrap().status.success());
    }
}

#[test]
fn recover_once_and_refuse_changed_checkpoint_or_cancellation() {
    for action in ["resume", "tamper", "stop"] {
        let t = setup("echo unfinished > draft\nexec sleep 10");
        let d = t.path();
        let mut proc = service(d)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(proc.stdout.take().unwrap()).lines();
        let mut read = || serde_json::from_str::<Value>(&lines.next().unwrap().unwrap()).unwrap();
        let start = read();
        assert_eq!(start["event"], "started");
        assert_eq!(read()["event"], "checkpoint");
        if action == "tamper" {
            fs::copy(d.join("state/previous"), d.join("state/latest")).unwrap();
        }
        let pid = if action == "stop" {
            proc.id()
        } else {
            start["pid"].as_u64().unwrap().try_into().unwrap()
        };
        assert!(Command::new("kill")
            .args(["-TERM", &pid.to_string()])
            .status()
            .unwrap()
            .success());
        let status = proc.wait().unwrap();
        assert_eq!(status.success(), action != "tamper");
        let events: Vec<Value> = lines
            .map(|l| serde_json::from_str(&l.unwrap()).unwrap())
            .collect();
        if action == "resume" {
            assert_eq!(events[0]["event"], "source_lost");
            assert_eq!(events[1]["event"], "restored");
            assert_eq!(events[2]["agent"], "neon");
            assert_eq!(events[3]["event"], "replacement_finished");
            let root = Path::new(events[1]["checkout"].as_str().unwrap());
            assert_eq!(fs::read(root.join("completed")).unwrap(), b"resumed\n");
            assert!(!d.join("source/completed").exists());
        } else {
            assert!(!events.iter().any(|e| e["event"] == "restored"));
        }
    }
}
