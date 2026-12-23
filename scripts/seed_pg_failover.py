"""One-shot partition drill for a disposable, synchronous PostgreSQL chain.

Run one process beside each of the original primary and designated candidate.
The ephemeral seed-db.service must not have any other restart mechanism.
The trusted voter cluster and the local service manager are the fence authority.
"""
import json
import ipaddress
from pathlib import Path
import runpy
import socket
import subprocess
import sys
import time

ledger_path = Path(__file__).with_name("recovery_ledger.py")
if not ledger_path.exists():
    ledger_path = Path(__file__).resolve().parents[1]/"crates/cli/src/recovery_ledger.py"
bridge = runpy.run_path(str(ledger_path))
Ledger, compare, encode, put, packed = (bridge[k] for k in
                                       ("Ledger", "compare", "encode", "put", "packed"))


def event(name):
    print(json.dumps(dict(event=name, unix_ms=time.time_ns()//1000000)), flush=True)


def command(*args):
    return subprocess.check_output(args, text=True, timeout=12).strip()


def sql(query):
    return command("sudo", "-n", "-u", "postgres", "psql", "-XAt", "-v",
                   "ON_ERROR_STOP=1", "-c", query)


def reachable(ip):
    try:
        with socket.create_connection((ip, 5432), timeout=.25):
            return True
    except OSError:
        return False


def stop_primary(ip):
    if sql("select pg_is_in_recovery()") != "f":
        raise RuntimeError("not original primary")
    command("sudo", "-n", "systemctl", "stop", "seed-db.service")
    state = command("systemctl", "show", "--value", "-p", "ActiveState", "seed-db.service")
    if state != "inactive" or reachable(ip):
        raise RuntimeError("primary stop not confirmed")
    event("primary_stopped")


def isolate_writer(ip):
    """Drill only: one mTLS writer, no other allowed PostgreSQL clients."""
    host = str(ipaddress.IPv4Address(ip))
    if not ipaddress.ip_address(host).is_private or ipaddress.ip_address(host).is_loopback:
        raise RuntimeError("expected private database address")
    command("sudo", "-n", "ip", "route", "add", "prohibit", host+"/32")
    route = command("ip", "route", "show", "exact", host+"/32").split()
    if route[:2] != ["prohibit", host] or reachable(host):
        raise RuntimeError("no confirmed writer fence")
    # A cached session is not fenced just because new connects fail.
    if command("ss", "-Htn", "state", "established", "dst", host+":5432").strip():
        raise RuntimeError("old database connection still open")
    event("writer_isolated")


def candidate_ready():
    return sql("""SELECT pg_is_in_recovery() AND NOT pg_is_wal_replay_paused()
        AND pg_last_wal_replay_lsn() >= pg_last_wal_receive_lsn()
        AND current_setting('synchronous_standby_names') = 'reserve'
        AND EXISTS (SELECT FROM pg_stat_replication WHERE application_name='reserve'
                    AND state='streaming')""") == "t"


def run(db, cfg):
    primary = cfg["primary"]
    phase_key = encode("/permeant/pg-drill/"+cfg["run"])
    def value(phase):
        return dict(primary=primary, candidate=cfg["candidate"], phase=phase,
                    fence=cfg.get("fence", "local"))

    def transition(revision, phase):
        reply = db.txn([compare(phase_key, revision)], [put(phase_key, value(phase))])
        if not reply.get("succeeded"):
            raise RuntimeError("authority changed")
        event(phase)

    def wait_for(phase):
        while True:
            rows = db.post("kv/range", {"key":phase_key}).get("kvs", [])
            if len(rows) == 1 and rows[0]["value"] == packed(value(phase)):
                return rows[0]["mod_revision"]
            time.sleep(.1)

    if cfg["role"] == "writer" and cfg.get("fence") == "writer":
        if not reachable(primary):
            raise RuntimeError("cannot arm without live primary")
        transition(None, "armed")
        rev = wait_for("stop_requested")
        isolate_writer(primary)
        transition(rev, "fenced")
        return

    if cfg["role"] == "primary" and cfg.get("fence", "local") == "local":
        if sql("""SELECT NOT pg_is_in_recovery() AND
                current_setting('synchronous_standby_names')='seedcopy' AND
                EXISTS (SELECT FROM pg_stat_replication WHERE application_name='seedcopy'
                        AND state='streaming' AND sync_state='sync')""") != "t":
            raise RuntimeError("no synchronous candidate")
        transition(None, "armed")
        rev = wait_for("stop_requested")
        stop_primary(primary)
        transition(rev, "fenced")
        return

    if cfg["role"] != "candidate" or not reachable(primary) or not candidate_ready():
        raise RuntimeError("invalid or unready candidate")
    rev = wait_for("armed")
    event("watching")
    misses = 0
    while misses < 4:
        time.sleep(.12)
        misses = 0 if reachable(primary) else misses+1
    transition(rev, "stop_requested")
    rev = wait_for("fenced")
    while not candidate_ready():
        time.sleep(.1)
    transition(rev, "promoting")
    if sql("select pg_promote(true, 8)") != "t":
        raise RuntimeError("promotion unconfirmed")
    event("promoted")
    while sql("""SELECT EXISTS (SELECT FROM pg_stat_replication
            WHERE application_name='reserve' AND state='streaming' AND sync_state='sync'
            AND replay_lsn >= pg_current_wal_flush_lsn())""") != "t":
        time.sleep(.2)
    transition(wait_for("promoting"), "redundant")


if __name__ == "__main__":
    settings = json.loads(Path(sys.argv[1]).read_text())
    run(Ledger(settings), settings)
