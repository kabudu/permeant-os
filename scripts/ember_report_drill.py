"""Cross-process EG10 recovery. Synthetic source, local durable report gateway."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import select
import signal
import sqlite3
import subprocess
import sys
import tempfile
import time

PROMPTS = Path(__file__).resolve().parents[1] / "crates/ember/examples/eg10/prompts.json"


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def source():
    # Publish the interrupted dashboard request, then remain blocked until killed.
    ids = json.loads(PROMPTS.read_text())[0][1]
    print(json.dumps(dict(tokens=ids, cents=[1500, 225, 475], complete=True)), flush=True)
    signal.pause()


def gateway(path, message):
    # The SQLite row IS the report. No external side effect follows the commit.
    with sqlite3.connect(path) as db:
        db.execute("PRAGMA synchronous=FULL")
        db.execute("BEGIN IMMEDIATE")
        epoch, grant, request, head, until = db.execute("SELECT * FROM authority").fetchone()
        if (message["epoch"] != epoch or not secrets.compare_digest(grant, message["grant"])
                or (request, head) != (message["request"], message["head"])
                or time.time() >= until):
            return "denied"
        result = db.execute("INSERT INTO reports VALUES (?,?) ON CONFLICT(request) DO NOTHING",
                            (request, message["total_cents"]))
        return "written" if result.rowcount else "duplicate"


def call(command, data, *, reject=False):
    proc = subprocess.run(command, input=json.dumps(data).encode(), timeout=25,
                          capture_output=True)
    if reject:
        require(proc.returncode == 1 and b"unexpected dashboard boundary" in proc.stderr,
                "expected ledger rejection")
        return None
    require(proc.returncode == 0, f"worker failed: {proc.returncode}")
    return json.loads(proc.stdout)


def run(issuer, target, root):
    script = [sys.executable, "-B", str(Path(__file__).resolve())]
    dbpath = root / "gateway.sqlite"
    publish = lambda msg: call([*script, "gateway", str(dbpath)], msg)
    old = secrets.token_hex(32)
    fresh = secrets.token_hex(32)
    with subprocess.Popen([*script, "source"], stdout=subprocess.PIPE) as child:
        try:
            require(select.select([child.stdout], [], [], 10)[0], "source timed out")
            snapshot = json.loads(child.stdout.readline())
            require(snapshot == dict(tokens=json.loads(PROMPTS.read_text())[0][1],
                                     cents=[1500, 225, 475], complete=True), "untrusted publication")
            envelope = call([issuer, "issue"], dict(snapshot, session=secrets.randbits(60),
                            key=list(secrets.token_bytes(32)), signing=list(secrets.token_bytes(32))))
            head = envelope["pair"]["records"][1]
            request = head["expected"]["request"]
            with sqlite3.connect(dbpath) as db:
                db.execute("CREATE TABLE authority(epoch INTEGER, grant_id TEXT, request TEXT, head TEXT, expires INTEGER)")
                db.execute("CREATE TABLE reports(request TEXT PRIMARY KEY, total_cents INTEGER NOT NULL)")
                db.execute("INSERT INTO authority VALUES (1,?,?,?,?)",
                           (old, request, head["pin"], head["expected"]["expires"]))
            db.close()
            require(child.poll() is None, "source already exited")
            start = time.monotonic()
            child.kill()
            require(child.wait(timeout=5) == -signal.SIGKILL, "source termination unconfirmed")
        finally:
            if child.poll() is None:
                child.kill()
    with sqlite3.connect(dbpath) as db:
        changed = db.execute("UPDATE authority SET epoch=2, grant_id=? WHERE epoch=1", (fresh,))
        require(changed.rowcount == 1, "fence failure")
    db.close()
    fenced = time.monotonic()
    stale = dict(epoch=1, grant=old, request=request, head=head["pin"], total_cents=999)
    require(publish(stale) == "denied", "stale grant accepted")
    require(publish(dict(stale, epoch=2)) == "denied", "epoch substitution accepted")
    first = call(target, envelope)
    restored = time.monotonic()
    require(first == dict(request=request, head=head["pin"], epoch=2, total_cents=2200),
            "unexpected target result")
    require(publish(dict(first, grant=fresh)) == "written", "initial commit failed")
    committed = time.monotonic()
    # Start a new worker and a new gateway process with no in-memory dedup state.
    retry = call(target, envelope)
    require(retry == first and publish(dict(retry, grant=fresh)) == "duplicate",
            "replay produced another effect")
    require(publish(stale) == "denied", "lost fence after restart")
    call(target, dict(envelope, cents=[1, 2, 3]), reject=True)
    with sqlite3.connect(dbpath) as db:
        require(db.execute("SELECT * FROM reports").fetchall() == [(request, 2200)],
                "durable result mismatch")
    db.close()
    return dict(source_killed=True, stale_denied=True, duplicate_denied=True,
                changed_ledger_denied=True, total_cents=2200, reports=1, kv_bytes=0,
                seed_wire_bytes=sum(len(r["wire"]) for r in envelope["pair"]["records"]),
                envelope_bytes=len(json.dumps(envelope).encode()),
                fence_ms=(fenced-start)*1000, report_received_ms=(restored-start)*1000,
                committed_ms=(committed-start)*1000)


def main():
    if sys.argv[1:2] == ["source"]:
        return source()
    if sys.argv[1:2] == ["gateway"]:
        print(json.dumps(gateway(sys.argv[2], json.load(sys.stdin))))
        return
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("issuer", type=Path)
    parser.add_argument("linux_worker", type=Path)
    parser.add_argument("--ssh-host", help="trusted SSH config alias with pinned host key")
    parser.add_argument("--ssh-config", type=Path, help="private per-drill SSH configuration")
    args = parser.parse_args()
    worker = args.linux_worker.resolve()
    digest = hashlib.sha256(worker.read_bytes()).hexdigest()
    if args.ssh_host:
        require(args.ssh_host.isascii() and args.ssh_host.replace("-", "").isalnum()
                and not args.ssh_host.startswith("-"), "invalid alias")
        config = ["-F", str(args.ssh_config.resolve())] if args.ssh_config else []
        ssh = ["ssh", *config, "-oBatchMode=yes", "-oStrictHostKeyChecking=yes", args.ssh_host]
        pin = subprocess.check_output([*ssh, "sha256sum /opt/permeant/report_worker"],
                                      timeout=15, text=True).split()[0]
        require(pin == digest, "target binary mismatch")
        target = [*ssh, "/opt/permeant/report_worker resume"]
    else:
        target = ["docker", "run", "--rm", "-i", "--pull", "never", "--read-only",
                  "--network", "none", "--cap-drop", "ALL", "--security-opt", "no-new-privileges",
                  "-v", f"{worker}:/worker:ro", "debian:trixie-slim", "/worker", "resume"]
    with tempfile.TemporaryDirectory(prefix="report-drill-") as root:
        result = run(args.issuer.resolve(), target, Path(root))
    print(json.dumps(dict(result, target="ssh" if args.ssh_host else "docker-vm", worker_sha256=digest)))


if __name__ == "__main__":
    main()
