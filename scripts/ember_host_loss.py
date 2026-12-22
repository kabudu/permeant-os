"""Two-host EG10 drill. Run on the survivor with a pinned source command."""
import argparse
import json
import os
from pathlib import Path
import secrets
import select
import sqlite3
import subprocess
import sys
import time

from ember_report_drill import call, require


def source(prompts):
    ids = json.loads(prompts.read_text())[0][1]
    print(json.dumps(dict(tokens=ids, cents=[1500, 225, 475], complete=True)), flush=True)
    # A real old-epoch request, held back by the test until after the fence.
    grant = json.loads(sys.stdin.readline())
    print(json.dumps(dict(grant, total_cents=2200)), flush=True)
    while True:
        print("alive", flush=True)
        time.sleep(0.25)


def receive(child, timeout):
    require(select.select([child.stdout], [], [], timeout)[0], "source timeout")
    return json.loads(child.stdout.readline())


def stage(db, child, prompts, worker):
    snapshot = receive(child, 10)
    require(snapshot == dict(tokens=json.loads(prompts.read_text())[0][1],
                             cents=[1500, 225, 475], complete=True), "unexpected publication")
    envelope = call([worker, "issue"], dict(snapshot, session=secrets.randbits(60),
                    key=list(secrets.token_bytes(32)), signing=list(secrets.token_bytes(32))))
    head = envelope["pair"]["records"][1]
    grant = dict(epoch=1, grant=secrets.token_hex(32), request=head["expected"]["request"],
                 head=head["pin"])
    child.stdin.write(json.dumps(grant).encode()+b"\n")
    child.stdin.flush()
    old = receive(child, 5)
    require(old == dict(grant, total_cents=2200), "source did not acknowledge grant")
    with db:
        db.execute("CREATE TABLE authority(epoch INTEGER, grant_id TEXT, request TEXT, head TEXT, expires INTEGER)")
        db.execute("CREATE TABLE reports(request TEXT PRIMARY KEY, total_cents INTEGER NOT NULL)")
        db.execute("CREATE TABLE checkpoint(envelope TEXT, delayed TEXT)")
        db.execute("INSERT INTO authority VALUES (1,?,?,?,?)",
                   (grant["grant"], grant["request"], grant["head"], head["expected"]["expires"]))
        db.execute("INSERT INTO checkpoint VALUES (?,?)", (json.dumps(envelope), json.dumps(old)))


def recover(path, worker):
    start = time.monotonic()
    with sqlite3.connect(path) as db:
        db.execute("BEGIN IMMEDIATE")
        envelope, old = map(json.loads, db.execute("SELECT * FROM checkpoint").fetchone())
        epoch, token, request, head, expiry = db.execute("SELECT * FROM authority").fetchone()
        require(time.time() < expiry and epoch in (1, 2), "invalid authority")
        if epoch == 1:
            token = secrets.token_hex(32)
            db.execute("UPDATE authority SET epoch=2, grant_id=?", (token,))
    db.close()
    fenced = time.monotonic()
    gateway = [sys.executable, "-B", str(Path(__file__).with_name("ember_report_drill.py")),
               "gateway", str(path)]
    require(call(gateway, old) == "denied", "stale request accepted")
    require(call(gateway, dict(old, epoch=2)) == "denied", "stale credential accepted")
    report = call([worker, "resume"], envelope)
    require(report == dict(epoch=2, request=request, head=head, total_cents=2200),
            "incorrect recovery")
    outcome = call(gateway, dict(report, grant=token))
    committed = time.monotonic()
    observed_unix = time.time()
    call([worker, "resume"], dict(envelope, cents=[1]), reject=True)
    with sqlite3.connect(path) as db:
        require(db.execute("SELECT * FROM reports").fetchall() == [(request, 2200)],
                "incorrect durable effect")
    db.close()
    return dict(outcome=outcome, observed_unix=observed_unix, stale_denied=True, tamper_denied=True,
                total_cents=2200, reports=1, kv_bytes=0,
                wire_bytes=sum(len(r["wire"]) for r in envelope["pair"]["records"]),
                envelope_bytes=len(json.dumps(envelope).encode()),
                fence_ms=(fenced-start)*1000, commit_ms=(committed-start)*1000)


def supervise(path, prompts, worker, command, delay):
    require(not path.exists(), "use a new private database")
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          bufsize=0) as child:
        try:
            db = sqlite3.connect(path)
            stage(db, child, prompts, worker)
            db.close()
            require(receive_heartbeat(child), "no heartbeat")
            print(json.dumps(dict(ready_unix=time.time())), flush=True)
            deadline = time.monotonic()+40
            while receive_heartbeat(child):
                require(time.monotonic() < deadline, "fault not injected")
            detected = time.time()
            require(child.wait(timeout=6) != 0, "unexpected source completion")
        finally:
            if child.poll() is None:
                child.kill()
    # Experiment-only separation between SSH loss and EC2 state convergence.
    # This delay is NOT evidence of revocation; the transactional fence is.
    time.sleep(delay)
    started = time.time()
    command = [sys.executable, "-B", str(Path(__file__).resolve()), "recover",
               "--db", str(path), "--worker", str(worker)]
    first = call(command, {})
    retry = call(command, {})
    require(first["outcome"] == "written" and retry["outcome"] == "duplicate",
            "recovery was not idempotent")
    print(json.dumps(dict(detected_unix=detected, recovery_unix=started,
                          holdoff_s=delay, first=first, restart=retry)), flush=True)


def receive_heartbeat(child):
    require(select.select([child.stdout], [], [], 10)[0], "heartbeat timeout")
    line = child.stdout.readline()
    require(line in (b"alive\n", b""), "invalid heartbeat")
    return bool(line)


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("role", choices=["source", "supervise", "recover"])
    parser.add_argument("--worker", type=Path, default=Path("/opt/permeant/report_worker"))
    parser.add_argument("--db", type=Path, default=Path("report.sqlite"))
    parser.add_argument("--prompts", type=Path, default=Path("prompts.json"))
    parser.add_argument("--delay", type=int, default=65, choices=range(0, 76))
    args = parser.parse_args()
    if args.role == "source":
        source(args.prompts)
    elif args.role == "recover":
        print(json.dumps(recover(args.db, args.worker)))
    else:
        supervise(args.db, args.prompts, args.worker,
                  ["ssh", "-F", "source.conf", "source", "python3 -B ember_host_loss.py source"],
                  args.delay)
