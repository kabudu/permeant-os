"""Disposable EG10: lose the first worker and its Raft leader together."""
from contextlib import closing
import json
import os
from pathlib import Path
import sqlite3
import sys
import time

from ember_compete import LEASE_SECONDS, WORKER, transaction, wait_for_loss
from ember_failover import snapshot
from ember_report_drill import call, require
from seed_ha import bootstrap, voters
from seed_quorum import Unavailable, elect, evaluate, staging


def proposal(path):
    with closing(sqlite3.connect(path)) as db:
        envelope, old = db.execute("SELECT * FROM checkpoint").fetchone()
    return call([WORKER, "resume"], json.loads(envelope)), json.loads(old)


def primary(nodes):
    require(elect(nodes) == nodes[2], "primary must be the Raft leader")
    path = Path("primary.sqlite")
    detected = wait_for_loss(path)
    msg, _ = proposal(path)
    token = transaction(path, "east", "claim", msg)
    require(token != "denied", "initial claim failed")
    with closing(sqlite3.connect(path)) as db, db:
        db.execute("CREATE TABLE fault(detected REAL)")
        db.execute("INSERT INTO fault VALUES (?)", (detected,))
    image = path.read_bytes()
    require(nodes[2].commit(0, image), "existing session")
    require(all(n.read()[1] == image for n in nodes), "replication mismatch")
    require(elect(nodes) == nodes[2], "leader moved before injection")
    print(json.dumps(dict(armed="east", detected=detected, published=time.time())), flush=True)
    # Hold the first proposal before submission. No graceful exit is a pass.
    time.sleep(60)
    raise TimeoutError("primary not terminated")


def transfer(node, revision, image, msg, delayed, old):
    def rotate(path):
        require(transaction(path, "east", "publish", delayed) == "denied", "unexpired lease")
        token = transaction(path, "west", "claim", msg)
        require(token not in ("denied", delayed["grant"]), "rotation failed")
        return token

    token, replacement = evaluate(image, b"", rotate)
    require(node.commit(revision, replacement), "lost rotation CAS")
    rotated = time.time()
    new_rev, current = node.read()
    require(current == replacement and new_rev > revision, "rotation not durable")
    require(not node.commit(revision, image), "stale revision accepted")

    write = dict(msg, grant=token)

    def publish(path):
        for peer, attempt in [("source", old), ("east", delayed), ("west", delayed)]:
            require(transaction(path, peer, "publish", attempt) == "denied", "stale grant accepted")
        require(transaction(path, "west", "publish", write) == "written", "report refused")

    _, updated = evaluate(current, b"", publish)
    require(node.commit(new_rev, updated), "lost report CAS")
    committed = time.time()
    require(not node.commit(new_rev, updated), "repeated CAS accepted")
    _, durable = node.read()
    require(durable == updated, "unexpected final revision")
    with staging(durable, b"") as (_, path):
        require(transaction(path, "west", "publish", write) == "duplicate", "replay accepted")
        row, reports = snapshot(path)
        require(row[0] == "west" and row[2] == 2 and reports == [(old["request"], 2200)],
                "wrong durable effect")
    return rotated, committed


def standby(nodes):
    deadline = time.monotonic() + 70
    while time.monotonic() < deadline:
        try:
            if nodes[0].post("kv/range", {"key": nodes[0].key}).get("kvs"):
                revision, image = nodes[0].read()
                break
        except Unavailable:
            pass
        time.sleep(.05)
    else:
        raise TimeoutError("no grant")
    observed = time.time()
    # Wait a full lease locally as well, independent of cross-host clock skew.
    not_before = time.monotonic() + LEASE_SECONDS
    with staging(image, b"") as (_, path):
        msg, old = proposal(path)
        with closing(sqlite3.connect(path)) as db:
            detected, = db.execute("SELECT detected FROM fault").fetchone()
            grant, = db.execute("SELECT grant_id FROM authority").fetchone()
        initial, reports = snapshot(path)
        require(initial[0] == "east" and initial[2] == 1 and not reports, "unexpected grant")
        require(transaction(path, "west", "claim", msg) == "denied", "early takeover")
        delayed = dict(msg, grant=grant)

    leader = elect(nodes[:2], timeout=30)
    elected = time.time()
    require(leader.read() == (revision, image), "lost checkpoint")
    time.sleep(max(0, not_before - time.monotonic(), initial[1] - time.time()) + .02)
    rotated, committed = transfer(leader, revision, image, msg, delayed, old)
    require(nodes[0].read() == nodes[1].read(), "survivors disagree")
    print(json.dumps(dict(detected=detected, observed=observed, original_expiry=initial[1],
                          elected=elected, leader_index=nodes.index(leader), rotated=rotated,
                          committed=committed, recovery_seconds=committed-detected,
                          original="east", replacement="west", reports=1, total_cents=2200,
                          kv_bytes=0, stale_revision_denied=True, replay_denied=True,
                          early_claim_denied=True, stale_writes_denied=True)))


if __name__ == "__main__":
    os.umask(0o077)
    role, a, b, c = sys.argv[1:]
    require(len({a, b, c}) == 3, "three distinct hosts required")
    {"setup": bootstrap, "primary": primary, "standby": standby}[role](voters([a, b, c]))
