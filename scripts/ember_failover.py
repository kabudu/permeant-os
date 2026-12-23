"""Fault injection for the four-host report authority. Synthetic inputs only."""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
from contextlib import ExitStack, contextmanager
import json
import os
from pathlib import Path
import signal
import sqlite3
import subprocess
import sys
import time

from ember_compete import LEASE_SECONDS, PEERS, SSH, WORKER, transaction, wait_for_loss
from ember_host_loss import receive
from ember_report_drill import call, require


def send(pipe, value):
    pipe.write(json.dumps(value).encode()+b"\n")
    pipe.flush()


def candidate():
    report = call([WORKER, "resume"], json.loads(sys.stdin.readline()))
    print(json.dumps(report), flush=True)
    for line in sys.stdin:
        print(json.dumps(dict(report, grant=json.loads(line))), flush=True)


def serve(path):
    for line in sys.stdin:
        peer, action, msg = json.loads(line)
        print(json.dumps(transaction(path, peer, action, msg)), flush=True)


@contextmanager
def process(command):
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0) as proc:
        try:
            yield proc
        finally:
            if proc.poll() is None:
                proc.kill()


def request(authority, peer, action, message):
    # No local fallback. A transport error must never be interpreted as a grant.
    send(authority.stdin, [peer, action, message])
    return receive(authority, 5)


def unavailable(authority, peer, action, message):
    try:
        request(authority, peer, action, message)
    except (BrokenPipeError, EOFError, json.JSONDecodeError):
        return
    raise RuntimeError("offline authority answered")


def snapshot(path):
    with sqlite3.connect(path) as db:
        row = db.execute("SELECT peer,until,generation FROM winner").fetchone()
        reports = db.execute("SELECT request,total_cents FROM reports").fetchall()
    db.close()
    return row, reports


def drill(path, channels, start_service, timeout=40):
    with sqlite3.connect(path) as db:
        envelope, old = map(json.loads, db.execute("SELECT * FROM checkpoint").fetchone())
    db.close()
    service = start_service()
    for channel in channels.values():
        send(channel.stdin, envelope)
    with ThreadPoolExecutor(max_workers=2) as pool:
        responses = {p: pool.submit(receive, channels[p], 15) for p in PEERS}
        grants = {}
        for future in as_completed(responses.values()):
            peer = next(p for p in PEERS if responses[p] is future)
            grants[peer] = request(service, peer, "claim", future.result())
    require(list(grants.values()).count("denied") == 1, "nonexclusive election")
    winner = next(p for p in PEERS if grants[p] != "denied")
    standby = next(p for p in PEERS if p != winner)
    send(channels[winner].stdin, grants[winner])
    delayed = receive(channels[winner], 5)
    require(delayed["grant"] == grants[winner], "winner did not acknowledge")
    # Hold the acknowledged request before it reaches the commit endpoint.
    initial, reports = snapshot(path)
    require(initial[0] == winner and initial[2] == 1 and not reports, "invalid first grant")
    proposal = responses[standby].result()
    require(request(service, standby, "claim", proposal) == "denied", "premature takeover")
    require(time.time() < initial[1], "first lease expired before fault injection")
    print(json.dumps(dict(armed=winner, until=initial[1], reports=0)), flush=True)
    require(channels[winner].wait(timeout=timeout) != 0, "winner exited cleanly")
    lost = time.time()
    service.kill()
    require(service.wait(timeout=5) == -signal.SIGKILL, "authority not stopped")
    down = time.time()
    unavailable(service, standby, "claim", proposal)
    unavailable(service, winner, "publish", delayed)
    send(channels[standby].stdin, "denied")
    unavailable(service, standby, "publish", receive(channels[standby], 5))
    time.sleep(1)
    require(snapshot(path) == (initial, []), "effect during outage")
    service = start_service()
    restored = time.time()
    # Verify lease persistence before expiry if the injected host loss was fast.
    early = restored < initial[1] - 0.2
    if early:
        require(request(service, standby, "claim", proposal) == "denied", "early grant")
    time.sleep(max(0, initial[1]-time.time()+0.02))
    require(request(service, winner, "publish", delayed) == "denied", "expired grant")
    token = request(service, standby, "claim", proposal)
    require(token not in ("denied", grants[winner]), "missing rotation")
    rotated = time.time()
    require(request(service, standby, "publish", delayed) == "denied", "old token reused")
    require(request(service, winner, "publish", delayed) == "denied", "old winner accepted")
    require(request(service, "source", "publish", old) == "denied", "source accepted")
    send(channels[standby].stdin, token)
    write = receive(channels[standby], 5)
    require(request(service, standby, "publish", write) == "written", "commit failed")
    committed = time.time()
    service.kill()
    service.wait(timeout=5)
    service = start_service()
    require(request(service, standby, "publish", write) == "duplicate", "duplicate effect")
    require(request(service, winner, "claim", delayed) == "denied", "re-election after commit")
    row, reports = snapshot(path)
    require(row[0] == standby and row[2] == 2 and reports == [(old["request"], 2200)],
            "incorrect durable report")
    return dict(original=winner, replacement=standby, winner_loss_observed=lost,
                original_expiry=initial[1], authority_down=down, authority_restart=restored,
                lease_seconds=LEASE_SECONDS, early_reassignment_tested=True,
                restart_before_expiry_tested=early, replacement_granted=rotated,
                committed=committed, outage_attempts_blocked=3, reports_during_outage=0,
                expired_write_denied=True, stale_token_denied=True, source_denied=True,
                duplicate_denied=True, reports=1, total_cents=2200, kv_bytes=0)


def supervise(path):
    detected = wait_for_loss(path)
    with ExitStack() as stack:
        def start():
            return stack.enter_context(process([sys.executable, "-B", str(Path(__file__).resolve()),
                                                "serve", "--db", str(path)]))
        channels = {p: stack.enter_context(process([*SSH, p, "python3 -B ember_failover.py candidate"]))
                    for p in PEERS}
        result = drill(path, channels, start)
        elapsed = result["committed"] - detected
        print(json.dumps(dict(result, source_loss_observed=detected, recovery_seconds=elapsed)), flush=True)
        require(0 < elapsed < 10, "recovery outside ten-second budget")


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("role", choices=["candidate", "serve", "supervise"])
    parser.add_argument("--db", type=Path, default=Path("failover.sqlite"))
    args = parser.parse_args()
    if args.role == "candidate":
        candidate()
    elif args.role == "serve":
        serve(args.db)
    else:
        supervise(args.db)
