"""Opt-in local CLI exercise with real EG10 worker and simulated SSH disconnects."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess

import pytest


@pytest.mark.skipif("EMBER_TEST_BIN_DIR" not in os.environ, reason="requires CLI and report_worker builds")
def test_failover_cli(tmp_path):
    root = Path(__file__).resolve().parents[1]
    binaries = Path(os.environ["EMBER_TEST_BIN_DIR"]).resolve()
    worker = binaries / "examples/report_worker"
    pin = "sha256:" + hashlib.sha256(worker.read_bytes()).hexdigest()
    tmp_path.chmod(0o700)
    for name in ["failover", "compete", "host_loss", "report_drill"]:
        shutil.copy(root / f"scripts/ember_{name}.py", tmp_path)
    shutil.copy(root / "crates/ember/examples/eg10/prompts.json", tmp_path)
    (tmp_path / "peers.conf").touch()
    # Disconnect source after its first heartbeat and each claimant after grant echo.
    ssh = tmp_path / "ssh"
    ssh.write_text("""#!/usr/bin/env python3
import json, os, sys
from pathlib import Path
sys.path.insert(0, os.getcwd())
import ember_host_loss, ember_failover
if sys.argv[3] == "source":
    ember_host_loss.time.sleep = lambda _: os._exit(1)
    ember_host_loss.source(Path("prompts.json"))
assert sys.argv[3] in ("east", "west")
ember_failover.WORKER = str(Path.cwd() / "report_worker")
send = print
def echo(line, **kwargs):
    send(line, **kwargs)
    if json.loads(line).get("grant", "denied") != "denied":
        os._exit(1)
ember_failover.print = echo
ember_failover.candidate()
""")
    ssh.chmod(0o700)

    def run(digest=pin):
        return subprocess.run([binaries / "permeant-cli", "ember-failover-drill",
                               "--work-dir", tmp_path, "--worker", worker, "--worker-sha256", digest],
                              env=dict(os.environ, PATH=f"{tmp_path}:{os.environ['PATH']}"),
                              capture_output=True, text=True, timeout=30)

    assert "pin mismatch" in run("bad").stderr
    script = tmp_path / "ember_compete.py"
    script.write_text("raise RuntimeError()")
    assert "pin mismatch" in run().stderr
    shutil.copy(root / "scripts/ember_compete.py", tmp_path)
    proc = run()
    assert proc.returncode == 0, proc.stderr
    ready, armed, result = map(json.loads, proc.stdout.splitlines())
    assert ready["ready_unix"] <= result["source_loss_observed"]
    assert armed["armed"] != result["replacement"]
    assert 5 <= result["recovery_seconds"] < 10
    assert result["replacement_granted"] >= armed["until"]
    assert result["source_denied"] and result["stale_token_denied"] and result["duplicate_denied"]
    assert result["reports_during_outage"] == 0 and result["outage_attempts_blocked"] == 3
    assert "reserve failover-run" in run().stderr
    db = sqlite3.connect(tmp_path / "failover-run/report.sqlite")
    assert db.execute("SELECT total_cents FROM reports").fetchall() == [(2200,)]
    db.close()


@pytest.mark.skipif("EMBER_TEST_BIN_DIR" not in os.environ, reason="requires CLI and report_worker builds")
def test_quorum_cli_fails_closed_before_connecting(tmp_path):
    root = Path(__file__).resolve().parents[1]
    binaries = Path(os.environ["EMBER_TEST_BIN_DIR"]).resolve()
    worker = binaries / "examples/report_worker"
    pin = "sha256:" + hashlib.sha256(worker.read_bytes()).hexdigest()
    tmp_path.chmod(0o700)
    voters = ["10.0.0.1", "10.0.0.2", "10.0.0.3"]

    def run(nodes, role="standby"):
        return subprocess.run([binaries / "permeant-cli", "ember-quorum-drill",
                               "--work-dir", tmp_path, "--worker", worker, "--worker-sha256", pin,
                               "--role", role, "--window", "inflight", "--voters", *nodes],
                              capture_output=True, text=True, timeout=10)

    assert "distinct private voters" in run([voters[0]] * 3).stderr
    assert "distinct private voters" in run([*voters[:2], "192.0.2.1"]).stderr
    assert "missing private/client.ca" in run(voters, "primary").stderr
    private = tmp_path / "private"
    private.mkdir()
    for ext in ("ca", "crt", "key"):
        (private / f"client.{ext}").touch()
    (tmp_path / "peers.conf").touch()
    for name in ("ember_failover", "ember_compete", "ember_host_loss", "ember_report_drill",
                 "ember_quorum", "ember_windows", "seed_ha", "seed_cross", "seed_drill",
                 "seed_mlx", "seed_offhost", "seed_quorum", "seed_vllm"):
        shutil.copy(root / f"scripts/{name}.py", tmp_path)
    shutil.copy(root / "crates/ember/examples/eg10/prompts.json", tmp_path)
    (tmp_path / "ember_windows.py").write_text("raise RuntimeError()")
    assert "pin mismatch" in run(voters).stderr
    shutil.copy(root / "scripts/ember_windows.py", tmp_path)
    proc = run(voters)
    assert proc.returncode != 0 and "ssl.SSLError" in proc.stderr, proc.stderr
    assert not proc.stdout and not (tmp_path / "failover-run/report.sqlite").exists()
