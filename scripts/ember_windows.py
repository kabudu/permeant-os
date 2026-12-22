"""Fresh isolated etcd cluster per EG10 crash window. No external effects."""
from contextlib import closing
import http.client
import json
import os
from pathlib import Path
import signal
import sqlite3
import sys
import time

from ember_compete import LEASE_SECONDS, transaction, wait_for_loss
from ember_failover import snapshot
from ember_quorum import proposal, transfer
from ember_report_drill import require
from seed_ha import voters
from seed_quorum import Unavailable, elect, staging


def emit(**record):
    print(json.dumps(record), flush=True)


def submit_without_reply(node, revision, image, mode):
    # Use Voter.commit's actual CAS body, but never consume an HTTP response.
    def post(method, body, timeout):
        conn = http.client.HTTPSConnection(node.host, node.port, context=node.context,
                                          timeout=timeout)
        conn.request("POST", "/v3/" + method, json.dumps(body),
                     {"Content-Type": "application/json"})
        emit(armed=mode, submitted=time.time(), base_revision=revision)
        os.kill(os.getpid(), signal.SIGSTOP)
        raise RuntimeError("primary resumed unexpectedly")

    node.post = post
    node.commit(revision, image, timeout=15)


def primary(nodes, mode):
    leader = nodes[2]
    require(elect(nodes) == leader, "not leader")
    path = Path("primary.sqlite")
    detected = wait_for_loss(path)
    with closing(sqlite3.connect(path)) as db, db:
        db.execute("CREATE TABLE fault(detected REAL)")
        db.execute("INSERT INTO fault VALUES (?)", (detected,))
    checkpoint = path.read_bytes()
    require(leader.commit(0, checkpoint), "existing session")
    revision, durable = leader.read()
    require(durable == checkpoint, "missing checkpoint")
    msg, _ = proposal(path)
    grant = transaction(path, "east", "claim", msg)
    require(grant != "denied", "no claim")
    require(elect(nodes) == leader, "leader changed")
    if mode == "pregrant":
        require(all(n.read() == (revision, checkpoint) for n in nodes), "unexpected grant")
        emit(armed=mode, staged=time.time(), base_revision=revision)
        os.kill(os.getpid(), signal.SIGSTOP)
        raise RuntimeError("primary resumed unexpectedly")
    require(leader.commit(revision, path.read_bytes()), "lost claim")
    revision, granted = leader.read()
    require(granted == path.read_bytes(), "grant mismatch")
    require(transaction(path, "east", "publish", dict(msg, grant=grant)) == "written",
            "cannot stage report")
    if mode == "inflight":
        emit(pause_followers=True)
        deadline = time.monotonic() + 4
        while not Path("paused").exists():
            require(time.monotonic() < deadline, "followers not paused")
            time.sleep(.01)
    submit_without_reply(leader, revision, path.read_bytes(), mode)


def recover(node, mode, revision, image, not_before):
    with staging(image, b"") as (_, path):
        msg, old = proposal(path)
        row, reports = snapshot(path)
        with closing(sqlite3.connect(path)) as db:
            token, = db.execute("SELECT grant_id FROM authority").fetchone()
        delayed = dict(msg, grant=token)
        require(transaction(path, "source", "publish", old) == "denied", "source write")
        if mode == "lostack" or (mode == "inflight" and reports):
            require(row and row[0] == "east" and row[2] == 1 and
                    reports == [(old["request"], 2200)], "missing acknowledged effect")
            require(transaction(path, "west", "claim", msg) == "denied", "reassignment")
            require(transaction(path, "east", "publish", delayed) in ("duplicate", "denied"),
                    "replay accepted")
            require(not node.commit(revision-1, image), "stale report CAS")
            require(node.read() == (revision, image), "recovery rewrote report")
            return "confirmed"
        require(not reports, "unexpected effect")
        if mode == "pregrant":
            require(row is None, "grant replicated")
            grant = transaction(path, "west", "claim", msg)
            require(grant != "denied", "missing fresh grant")
            require(node.commit(revision, path.read_bytes()), "claim CAS")
            rev, current = node.read()
            require(current == path.read_bytes(), "lost grant")
            require(transaction(path, "east", "publish", delayed) == "denied", "stale owner")
            require(not node.commit(revision, image), "late primary CAS")
            write = dict(msg, grant=grant)
            require(transaction(path, "west", "publish", write) == "written", "write failed")
            require(node.commit(rev, path.read_bytes()), "commit CAS")
            require(not node.commit(rev, path.read_bytes()), "replayed CAS")
            require(transaction(path, "west", "publish", write) == "duplicate", "duplicate")
            return "first-grant"
        require(mode == "inflight" and row and row[0] == "east" and row[2] == 1, "wrong grant")
        time.sleep(max(0, not_before-time.monotonic(), row[1]-time.time())+.02)
        transfer(node, revision, image, msg, delayed, old)
        return "rotated"


def standby(nodes, mode):
    deadline = time.monotonic()+85
    while time.monotonic() < deadline:
        try:
            if nodes[0].post("kv/range", {"key": nodes[0].key}).get("kvs"):
                if mode == "inflight":
                    seen, grant_image = nodes[0].read()
                    with staging(grant_image, b"") as (_, path):
                        if not snapshot(path)[0]:
                            time.sleep(.02)
                            continue
                    not_before = time.monotonic()+LEASE_SECONDS
                    emit(grant_observed=seen)
                break
        except Unavailable:
            pass
        time.sleep(.05)
    else:
        raise TimeoutError("no checkpoint")
    leader = elect(nodes[:2], timeout=35)
    elected = time.time()
    revision, image = leader.read()
    with staging(image, b"") as (_, path):
        with closing(sqlite3.connect(path)) as db:
            detected, = db.execute("SELECT detected FROM fault").fetchone()
            request, = db.execute("SELECT request FROM authority").fetchone()
    if mode == "inflight" and (revision, image) != (seen, grant_image):
        # A queued proposal can still be committed by the new majority.
        with staging(image, b"") as (_, path):
            require(revision == seen+1 and snapshot(path)[1], "unexpected intervening revision")
    outcome = recover(leader, mode, revision, image, not_before if mode == "inflight" else None)
    final, durable = leader.read()
    require(all(n.read() == (final, durable) for n in nodes[:2]), "survivor mismatch")
    with staging(durable, b"") as (_, path):
        row, reports = snapshot(path)
        require(reports == [(request, 2200)], "incorrect effect")
    verified = time.time()
    emit(mode=mode, detected=detected, elected=elected, verified=verified,
         recovery_seconds=verified-detected, before=revision, after=final, outcome=outcome,
         winner=row[0], generation=row[2], reports=len(reports), total_cents=2200,
         source_denied=True, replay_blocked=True, kv_bytes=0)


if __name__ == "__main__":
    os.umask(0o077)
    role, mode, a, b, c = sys.argv[1:]
    require(mode in ("pregrant", "inflight", "lostack") and len({a, b, c}) == 3, "invalid setup")
    {"primary": primary, "standby": standby}[role](voters([a, b, c]), mode)
