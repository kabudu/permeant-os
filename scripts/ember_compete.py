"""Four-host EG10 drill: only the authority holds the database and signing key."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import json
import os
from pathlib import Path
import secrets
import sqlite3
import subprocess
import sys
import time

from ember_host_loss import receive, receive_heartbeat, stage
from ember_report_drill import call, require

PEERS = ("east", "west")
LEASE_SECONDS = 5
WORKER = "/opt/permeant/report_worker"
SSH = ["ssh", "-F", "peers.conf"]
SCRIPT = str(Path(__file__).resolve())


def fence(path):
    with sqlite3.connect(path) as db:
        db.execute("BEGIN IMMEDIATE")
        changed = db.execute("UPDATE authority SET epoch=2, grant_id=? WHERE epoch=1 AND expires>?",
                             (secrets.token_hex(32), time.time()))
        require(changed.rowcount == 1, "stale or repeated fence")
        db.execute("CREATE TABLE winner(singleton INTEGER PRIMARY KEY CHECK(singleton=1), "
                   "peer TEXT NOT NULL, issued REAL NOT NULL, until REAL NOT NULL, generation INTEGER NOT NULL)")
    db.close()


def transaction(path, peer, action, msg):
    # peer is the controller's pinned SSH alias, never a field from the worker.
    with sqlite3.connect(path) as db:
        db.execute("BEGIN IMMEDIATE")
        epoch, token, request, head, expiry = db.execute("SELECT * FROM authority").fetchone()
        now = time.time()
        if (peer not in PEERS or epoch != 2 or now >= expiry or
                (msg["epoch"], msg["request"], msg["head"], msg["total_cents"]) !=
                (epoch, request, head, 2200)):
            return "denied"
        row = db.execute("SELECT peer,issued,until,generation FROM winner").fetchone()
        committed = db.execute("SELECT 1 FROM reports WHERE request=?", (request,)).fetchone()
        if action == "claim" and not committed:
            until = min(expiry, now + LEASE_SECONDS)
            if row is None:
                db.execute("INSERT INTO winner VALUES (1,?,?,?,1)", (peer, now, until))
                return token
            if now >= row[2] and peer != row[0]:
                token = secrets.token_hex(32)
                db.execute("UPDATE authority SET grant_id=?", (token,))
                db.execute("UPDATE winner SET peer=?,issued=?,until=?,generation=generation+1",
                           (peer, now, until))
                return token
        if row is None or row[0] != peer or not row[1] <= now < row[2]:
            return "denied"
        if action == "claim":
            return token
        require(action == "publish", "invalid operation")
        if not secrets.compare_digest(msg["grant"], token):
            return "denied"
        inserted = db.execute("INSERT INTO reports VALUES (?,?) ON CONFLICT(request) DO NOTHING",
                              (request, msg["total_cents"]))
        return "written" if inserted.rowcount else "duplicate"


def rpc(path, peer, action, msg):
    return call([sys.executable, "-B", SCRIPT, action, "--db", str(path), "--peer", peer], msg)


def candidate():
    envelope = json.loads(sys.stdin.readline())
    report = call([WORKER, "resume"], envelope)
    print(json.dumps(report), flush=True)
    # A denied candidate deliberately attempts a write with an invalid grant.
    grant = json.loads(sys.stdin.readline())
    print(json.dumps(dict(report, grant=grant)), flush=True)
    call([WORKER, "resume"], dict(envelope, cents=[1]), reject=True)
    print(json.dumps("tamper-denied"), flush=True)


def attempt(path, peer, envelope):
    command = [*SSH, peer, "python3 -B ember_compete.py candidate"]
    start = time.monotonic()
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0) as child:
        try:
            child.stdin.write(json.dumps(envelope).encode()+b"\n")
            report = receive(child, 15)
            ready = time.monotonic()
            grant = rpc(path, peer, "claim", report)
            child.stdin.write(json.dumps(grant).encode()+b"\n")
            write = receive(child, 10)
            require(write == dict(report, grant=grant), "changed proposal")
            outcome = rpc(path, peer, "publish", write)
            observed = time.time()
            require(receive(child, 10) == "tamper-denied", "tamper check failed")
            require(child.wait(timeout=5) == 0, "candidate failed")
            return dict(peer=peer, granted=grant!="denied", outcome=outcome,
                        proposed_ms=(ready-start)*1000, observed_unix=observed)
        finally:
            if child.poll() is None:
                child.kill()


def compete(path, restart):
    with sqlite3.connect(path) as db:
        envelope, old = map(json.loads, db.execute("SELECT * FROM checkpoint").fetchone())
    db.close()
    require(rpc(path, "source", "publish", old) == "denied", "old source accepted")
    require(rpc(path, "source", "publish", dict(old, epoch=2)) == "denied", "epoch bypass")
    with ThreadPoolExecutor(max_workers=2) as pool:
        futures = [pool.submit(attempt, path, p, envelope) for p in PEERS]
        attempts = [f.result() for f in futures]
    with sqlite3.connect(path) as db:
        [(winner,)] = db.execute("SELECT peer FROM winner").fetchall()
        require(db.execute("SELECT * FROM reports").fetchall() == [(old["request"], 2200)],
                "report mismatch")
        token = db.execute("SELECT grant_id FROM authority").fetchone()[0]
    db.close()
    loser = next(p for p in PEERS if p != winner)
    require(rpc(path, loser, "publish", dict(old, epoch=2, grant=token)) == "denied",
            "peer binding failed")
    require(rpc(path, winner, "publish", dict(old, epoch=2)) == "denied", "old secret accepted")
    for a in attempts:
        won = a["peer"] == winner
        expected = ("duplicate" if restart else "written") if won else "denied"
        require(a["granted"] == won and a["outcome"] == expected, "unexpected election")
    return dict(winner=winner, attempts=attempts, reports=1, total_cents=2200,
                stale_denied=True, peer_bound=True, kv_bytes=0,
                wire_bytes=sum(len(r["wire"]) for r in envelope["pair"]["records"]))


def wait_for_loss(path):
    require(not path.exists(), "use a fresh database")
    command = [*SSH, "source", "python3 -B ember_host_loss.py source"]
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0) as child:
        try:
            db = sqlite3.connect(path)
            stage(db, child, Path("prompts.json"), WORKER)
            db.close()
            require(receive_heartbeat(child), "missing source")
            print(json.dumps(dict(ready_unix=time.time())), flush=True)
            deadline = time.monotonic()+45
            while receive_heartbeat(child):
                require(time.monotonic()<deadline, "no fault")
            detected = time.time()
            require(child.wait(timeout=5)!=0, "unexpected clean exit")
        finally:
            if child.poll() is None:
                child.kill()
    fence(path)
    return detected


def supervise(path):
    detected = wait_for_loss(path)
    fenced = time.time()
    first, retry = [json.loads(subprocess.check_output(
                    [sys.executable, "-B", SCRIPT, role, "--db", str(path)], timeout=35))
                    for role in ("race", "restart")]
    require(first["winner"] == retry["winner"], "changed winner")
    print(json.dumps(dict(detected_unix=detected, fenced_unix=fenced,
                          first=first, restart=retry, tamper_denied_both=True)), flush=True)


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("role", choices=["supervise","claim","publish","candidate","race","restart"])
    parser.add_argument("--db", type=Path, default=Path("authority.sqlite"))
    parser.add_argument("--peer")
    args = parser.parse_args()
    if args.role == "supervise":
        supervise(args.db)
    elif args.role == "candidate":
        candidate()
    elif args.role in ("race", "restart"):
        print(json.dumps(compete(args.db, args.role=="restart")))
    else:
        print(json.dumps(transaction(args.db, args.peer, args.role, json.load(sys.stdin))))
