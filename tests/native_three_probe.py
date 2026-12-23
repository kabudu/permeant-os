"""Observer for a disposable three-voter drill. Run only on the test controller.

The publisher, standbys, voters and both competing effect workers use the
packaged executable. The observer supplies the previously pinned source IDs,
kills publication and measures confirmed effects with one monotonic clock.

Run from the disposable controller with recovery_ledger.py and fixture.json:
  python3 -B native_three_probe.py leader x
  python3 -B native_three_probe.py delay JOB:LEADER_INDEX
  python3 -B native_three_probe.py audit JOB
JOB starts at 1. Use the zero-based index from leader. On the killed event,
have an independent driver stop only that voter's process with SIGSTOP,
confirm stopped state, then send "paused" on stdin. On "resume" send SIGCONT
to that process and reply "resumed". Always resume on driver failure. For a
peer partition instead, isolate only the Raft port and send "isolated".
Heal before auditing. Delay trials use a preconnected driver, not human timing.
"""
import base64
import hashlib
import http.client
import json
from pathlib import Path
import select
import sqlite3
import subprocess
import sys
import time

from recovery_ledger import Ledger, compare, encode, put


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def request(n):
    return "sha256:" + hashlib.sha256(f"native-three-{n}".encode()).hexdigest()


def row(db, key):
    rows = db.post("kv/range", {"key": encode(key)}).get("kvs", [])
    if not rows:
        return None
    check(len(rows) == 1 and rows[0]["key"] == encode(key), "wrong key")
    return rows[0]


def value(entry):
    return json.loads(base64.b64decode(entry["value"], validate=True))


def verify(db, n, fixture):
    prefix = "/permeant/v1/desk:" + request(n)[7:] + "/"
    result = row(db, prefix + "results/" + request(n))
    check(result is not None, "missing receipt")
    receipt = value(result)
    source = row(db, prefix + "source")
    fence = row(db, prefix + "fences/" + source["mod_revision"])
    ack = row(db, "/permeant/effects/desk/" + request(n))
    check(result["version"] == fence["version"] == ack["version"] == "1", "multiple commits")
    check(int(source["mod_revision"]) < int(fence["mod_revision"]) <
          int(result["mod_revision"]) < int(ack["mod_revision"]), "invalid commit order")
    check(receipt["fence_revision"] == fence["mod_revision"] and
          receipt["policy"] == value(source) and receipt["policy"]["published_tokens"] == 8
          and receipt["epoch"] == fixture["job"]["epoch"] + 1, "invalid authority")
    check(receipt["tokens"] == fixture["reference"] and
          receipt["cursor"] == len(fixture["job"]["prompt"]) + 40, "fidelity mismatch")
    check(value(ack)["revision"] == result["mod_revision"], "wrong effect")
    check(row(db, prefix+"owner") is None, "owner remains")
    check(row(db, prefix+"stale-probe") is None, "delayed mutation committed")
    with sqlite3.connect("file:reports.sqlite?mode=ro", uri=True) as sql:
        report, = sql.execute("SELECT payload FROM reports WHERE service=? AND request=?",
                              ("desk", request(n))).fetchone()
        payload = json.loads(report)
        check(payload["receipt"] == receipt and payload["state"]["completed"] == n,
              "wrong durable payload")
    return dict(source=source["mod_revision"], fence=fence["mod_revision"],
                result=result["mod_revision"], ack=ack["mod_revision"])


def audit(db, total, fixture):
    revisions = [verify(db, n, fixture) for n in range(1, total + 1)]
    with sqlite3.connect("file:reports.sqlite?mode=ro", uri=True) as sql:
        check(sql.execute("SELECT count(*) FROM reports").fetchone() == (total,) and
              sql.execute("SELECT jobs FROM totals WHERE service='desk'").fetchone() == (total,),
              "duplicate or missing effect")
    check(value(row(db, "/permeant/protection/desk")) == dict(phase="armed", request=request(total))
          and row(db, "/permeant/outbox/desk") is None, "not rearmed")
    return revisions


def start_write(db, prefix, rev):
    """Send all but one byte to the current leader. No retry on this socket."""
    host, port = db.peers[0]
    conn = http.client.HTTPSConnection(host, port, context=db.ctx, timeout=8)
    body = dict(compare=[compare(encode(prefix+"source"), rev),
                         compare(encode(prefix+"fences/"+rev))],
                success=[put(encode(prefix+"stale-probe"), True)])
    data = json.dumps(body).encode()
    conn.request("POST", "/permeant/v1/kv/txn", data[:-1],
                 {"x-permeant-cluster": db.cluster, "Content-Type": "application/json",
                  "Content-Length": str(len(data))})
    return conn, data[-1:], body


def finish_write(db, pending, start):
    conn, tail, body = pending
    try:
        fault = sys.stdin.readline().strip()
        check(fault in ("isolated", "paused"), "missing fault signal")
        conn.send(tail)
        sent = time.monotonic()-start
        # Query only the other two voters. A linearizable response establishes
        # majority service; a TCP timeout on the old leader is not a rejection.
        db.peers = db.peers[1:]
        while time.monotonic()-start < 6:
            try:
                db.post("cluster/member/list", {})
                break
            except RuntimeError as exc:
                if str(exc) != "quorum unavailable":
                    raise
                time.sleep(.02)
        else:
            raise RuntimeError("no replacement leader")
        elected = time.monotonic()-start
        # A paused voter cannot have consumed the final byte. With a network
        # partition, conservatively reject any socket already reporting data.
        outstanding = fault == "paused" or (
            not select.select([conn.sock], [], [], 0)[0] and not conn.sock.pending())
        if fault == "paused":
            print("resume", flush=True)
            check(sys.stdin.readline().strip() == "resumed", "resume failed")
        response = conn.getresponse()
        response.read()
        check(response.status == 503, "expected old leader unavailable")
        return body, dict(fault=fault, sent_s=sent, majority_s=elected, outstanding=outstanding,
                          old_status=response.status, old_reply_s=time.monotonic()-start)
    finally:
        conn.close()


def trial(db, n, fixture, delay=False):
    job = dict(fixture["job"], request=request(n), workflow=dict(
        tool="archive_tokens", previous=request(n-1) if n > 1 else None, updates={"step": str(n)}))
    prefix = "/permeant/v1/desk:" + request(n)[7:] + "/"
    args = ["./bin/permeant-cli", "seed-publish", "--config", "recovery.json",
            "--job", "-", "--state-dir", f"cuts-{n}"]
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, bufsize=0, env={"PATH": "/missing"}) as pub:
        try:
            pub.stdin.write((json.dumps(job)+"\n"+"".join(
                f"{token}\n" for token in fixture["reference"][:8])).encode())
            for index in range(1, 9):
                check(select.select([pub.stderr], [], [], 30)[0], "publication timed out")
                line = pub.stderr.readline()
                event = json.loads(line)
                check(event["event"] == "published" and event["tokens"] == index, "wrong cut")
            rev = event["revision"]
            check(row(db, prefix+"source")["mod_revision"] == rev, "unconfirmed source")
            if delay:
                pending = start_write(db, prefix, rev)
            start = time.monotonic()
        finally:
            pub.kill()
    print(json.dumps(dict(killed=n, revision=rev)), flush=True)
    detail = {}
    if delay:
        body, detail = finish_write(db, pending, start)
        print(json.dumps(detail), flush=True)
    # During election a failed read is not evidence of absence.
    fence = prefix+"fences/"+rev
    result = prefix+"results/"+request(n)
    observed = None
    while time.monotonic()-start < 35:
        try:
            if row(db, fence):
                observed = time.monotonic()-start
                break
        except RuntimeError as exc:
            if str(exc) != "quorum unavailable":
                raise
        time.sleep(.03)
    check(observed is not None, "missing fence")
    # Prove the fence alone blocks a conditional mutation; the probe uses a
    # separate disposable key so it cannot itself damage a production record.
    if delay:
        stale = db.post("kv/txn", body)
    else:
        stale = db.txn([compare(encode(prefix+"source"), rev), compare(encode(fence))],
                       [put(encode(prefix+"stale-probe"), True)])
    check(not stale["succeeded"] and row(db, prefix+"stale-probe") is None, "stale source")
    receipt = None
    unavailable = 0
    while time.monotonic()-start < 35:
        try:
            if receipt is None and row(db, result):
                receipt = time.monotonic()-start
            # A commit can land between the two reads.
            if receipt is not None and row(db, "/permeant/effects/desk/"+request(n)):
                break
        except RuntimeError as exc:
            if str(exc) != "quorum unavailable":
                raise
            unavailable += 1
        time.sleep(.025)
    elapsed = time.monotonic()-start
    check(receipt is not None and elapsed < 35, "effect timeout")
    detail["unavailable_after_fence"] = unavailable
    revisions = audit(db, n, fixture)
    print(json.dumps(dict(job=n, fence_s=observed, receipt_s=receipt, confirmed_s=elapsed,
                          matched=40, stale_denied=True, jobs=n, **detail, **revisions[-1])), flush=True)
    if delay:
        check(detail["outstanding"], "write did not span election")


def main():
    cfg = json.loads(Path("recovery.json").read_text())
    peers = [(ip, int(port)) for ip, port in (a.split(":") for a in cfg["endpoints"])]
    cmd, arg = sys.argv[1:]
    if cmd in ("leader", "minority"):
        replies = []
        for i, peer in enumerate(peers):
            db = Ledger(dict(cfg, peers=[peer]))
            try:
                if cmd == "leader":
                    db.post("cluster/member/list", {})
                elif str(i) in arg:
                    key = encode("/permeant/probe/"+str(time.time_ns()))
                    db.txn([compare(key)], [put(key, "unconfirmed")])
                else:
                    continue
                replies.append(i)
            except RuntimeError as exc:
                if str(exc) != "quorum unavailable":
                    raise
        print(json.dumps(replies))
        return
    if cmd == "delay":
        arg, leader = arg.split(":")
        peers.insert(0, peers.pop(int(leader)))
        Ledger(dict(cfg, peers=peers[:1])).post("cluster/member/list", {})
    db = Ledger(dict(cfg, peers=peers))
    fixture = json.loads(Path("fixture.json").read_text())
    if cmd == "audit":
        print(json.dumps(audit(db, int(arg), fixture)))
    elif cmd in ("trial", "delay"):
        trial(db, int(arg), fixture, cmd == "delay")


if __name__ == "__main__":
    main()
