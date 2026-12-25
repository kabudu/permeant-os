#![cfg(all(unix, feature = "ember"))]
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::{symlink, PermissionsExt},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

fn cli(dir: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_permeant-cli"));
    c.current_dir(dir).arg("workspace").args(args);
    c
}

fn ok(mut c: Command) -> String {
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

fn git(dir: &Path, args: &[&str]) {
    let mut cmd = Command::new("git");
    cmd.current_dir(dir)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args);
    ok(cmd);
}

fn fixture() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    let repo = dir.join("source");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    for f in ["code", "obsolete", "unrelated"] {
        fs::write(repo.join(f), "initial").unwrap();
    }
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "fixture"]);
    git(dir, &["clone", "-q", "--no-hardlinks", "source", "standby"]);
    ok(cli(dir, &["keygen", "key"]));
    t
}

fn watch(dir: &Path) -> Command {
    cli(
        dir,
        &[
            "watch",
            "--repo",
            "source",
            "--state",
            "state",
            "--key",
            "key",
            "--task",
            "finish feature",
            "--interval-ms",
            "50",
            "code",
            "obsolete",
            "new/data",
        ],
    )
}

fn restore(dir: &Path) -> Command {
    cli(
        dir,
        &[
            "restore", "--repo", "standby", "--state", "state", "--key", "key", "--into", ".",
        ],
    )
}

fn checkout(cmd: Command) -> PathBuf {
    let v: Value = serde_json::from_str(&ok(cmd)).unwrap();
    assert_eq!(v["task"], "finish feature");
    PathBuf::from(v["checkout"].as_str().unwrap())
}

#[test]
fn continuous_capture_recovers_arbitrary_edits_without_source() {
    let t = fixture();
    let d = t.path();
    let mut process = watch(d).spawn().unwrap();
    let wait = |prior: &[u8]| {
        let start = Instant::now();
        while fs::read(d.join("state/latest")).unwrap_or_default() == prior {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "waiting for publication"
            );
            thread::sleep(Duration::from_millis(10));
        }
    };
    wait(&[]);
    let first = fs::read(d.join("state/latest")).unwrap();
    assert!(!watch(d).arg("--once").output().unwrap().status.success());
    fs::create_dir(d.join("source/new")).unwrap();
    fs::write(d.join("source/new/data"), [0, 255, 42]).unwrap();
    fs::set_permissions(d.join("source/new/data"), fs::Permissions::from_mode(0o755)).unwrap();
    fs::remove_file(d.join("source/obsolete")).unwrap();
    fs::write(d.join("source/unrelated"), "private").unwrap();
    fs::write(d.join("source/code"), "fn unfinished(").unwrap();
    wait(&first);
    process.kill().unwrap();
    process.wait().unwrap();
    fs::rename(d.join("source"), d.join("offline")).unwrap();
    let new = checkout(restore(d));
    assert_eq!(fs::read(new.join("code")).unwrap(), b"fn unfinished(");
    assert_eq!(fs::read(new.join("new/data")).unwrap(), [0, 255, 42]);
    assert_ne!(
        fs::metadata(new.join("new/data"))
            .unwrap()
            .permissions()
            .mode()
            & 0o111,
        0
    );
    assert!(!new.join("obsolete").exists());
    assert_eq!(fs::read(new.join("unrelated")).unwrap(), b"initial");
    assert_eq!(fs::read(d.join("offline/unrelated")).unwrap(), b"private");
    let mut previous = restore(d);
    previous.arg("--previous");
    let old = checkout(previous);
    assert_eq!(fs::read(old.join("code")).unwrap(), b"initial");
    assert!(old.join("obsolete").exists());
    assert!(!old.join("new/data").exists());
}

#[test]
fn absent_base_fails_without_leaving_partial_checkout() {
    let t = fixture();
    let d = t.path();
    let mut c = watch(d);
    c.arg("--once");
    ok(c);
    fs::rename(d.join("standby"), d.join("detached")).unwrap();
    git(d, &["init", "-q", "standby"]);
    assert!(!restore(d).output().unwrap().status.success());
    assert!(!fs::read_dir(d).unwrap().any(|entry| entry
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with("recovered-")));
}

#[test]
fn rejects_unsafe_inputs_and_corrupt_state() {
    let t = fixture();
    let d = t.path();
    let fails = |c: &mut Command| assert!(!c.output().unwrap().status.success());
    fails(&mut cli(d, &["keygen", "key"]));
    symlink(d, d.join("source/escape")).unwrap();
    for path in ["../key", "/etc/passwd", ".git/config", "escape/key", "code"] {
        fails(watch(d).args(["--once", path]));
    }
    ok({
        let mut c = watch(d);
        c.arg("--once");
        c
    });
    ok(cli(d, &["keygen", "other"]));
    fs::rename(d.join("key"), d.join("saved")).unwrap();
    fs::rename(d.join("other"), d.join("key")).unwrap();
    fails(&mut restore(d));
    fs::rename(d.join("saved"), d.join("key")).unwrap();
    let mut packet = fs::read(d.join("state/latest")).unwrap();
    packet[15] ^= 1;
    fs::write(d.join("state/latest"), packet).unwrap();
    fails(&mut restore(d));
    fails(watch(d).arg("--once"));
}
