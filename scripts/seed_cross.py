"""Two-host fixture: one durable authority, two passive T4 engines, no KV channel."""
import hashlib
import ipaddress
import json
import os
from pathlib import Path
import secrets
import signal
import socket
import ssl
import struct
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier

from seed_drill import activate, activate_in_transaction, confirm, owns, transaction
from seed_mlx import CURSOR, OUTPUT, require
from seed_offhost import fence, restore
from seed_vllm import request_standby

PORT = 19443
VAULT = Path("private/vault")
CODEC = "target/release/examples/seed_codec"
NAMES = ("a", "b")


def untouched(path):
    with transaction(path) as db:
        require(db.execute("SELECT epoch,owner FROM authority").fetchall() == [(2, None)]
                and db.execute("SELECT receipt FROM journal").fetchall() == [(None,)]
                and db.execute("SELECT id FROM effects").fetchall() == [("reserve-1",)],
                "unexpected authority change")


def authority(path, b, head, receipt, proofs, leases, *, rollback):
    """Executed in disposable authority processes. Neither failure returns an ACK."""
    untouched(path)
    if rollback:
        with transaction(path) as db:
            require(activate_in_transaction(db, b, head, proofs["a"], leases["a"], receipt),
                    "fault did not reach uncommitted activation")
            os.kill(os.getpid(), signal.SIGKILL)

    gate = Barrier(2, timeout=5)

    def claim(name):
        gate.wait()
        attempt = time.monotonic()
        granted = activate(path, b, head, proofs[name], leases[name], expected_receipt=receipt)
        return name, granted, attempt

    with ThreadPoolExecutor(2) as pool:
        claims = list(pool.map(claim, NAMES))
    winners = [name for name, granted, _ in claims if granted]
    require(len(winners) == 1, "ambiguous ownership")
    winner = winners[0]
    loser = next(n for n in NAMES if n != winner)
    require(confirm(path, leases[loser]) == "fenced", "loser write accepted")
    print(json.dumps(dict(winner=winner, claim_gap_s=abs(claims[0][2]-claims[1][2]))), flush=True)
    require(confirm(path, leases[winner]) == "confirmed", "effect not committed")
    os.kill(os.getpid(), signal.SIGKILL)


def crash(stage, b, head, receipt, proofs, leases):
    payload = json.dumps([b, head, receipt, {k: v.hex() for k, v in proofs.items()},
                          {k: v.hex() for k, v in leases.items()}])
    proc = subprocess.run([sys.executable, "-B", __file__, stage], input=payload, text=True,
                          stdout=subprocess.PIPE, timeout=20)
    require(proc.returncode == -signal.SIGKILL, "authority did not crash as scheduled")
    return proc.stdout


def reconcile(path, b, head, receipt, proofs, leases, winner):
    loser = next(n for n in NAMES if n != winner)
    with transaction(path) as db:
        require(owns(db, 2, leases[winner]) and not owns(db, 2, leases[loser]), "wrong owner")
        effects = db.execute("SELECT id,request,result FROM effects ORDER BY id").fetchall()
        require(effects == [(k, b["request"], receipt) for k in ("confirm-1", "reserve-1")],
                "wrong durable effects after crash")
    require(not activate(path, b, head, proofs[loser], leases[loser], expected_receipt=receipt)
            and confirm(path, leases[loser]) == confirm(path, b"source") == "fenced"
            and confirm(path, leases[winner]) == "duplicate", "unsafe replay")
    with transaction(path) as db:
        require(db.execute("SELECT count(*) FROM effects").fetchone() == (2,), "duplicate effect")


def decode(raw):
    require(hashlib.sha256(raw).hexdigest() == CURSOR, "wrong cursor")
    start = time.monotonic()
    output, m = request_standby(Path("standby.sock"), struct.unpack("<1936I", raw))
    m["first_s"] = m.pop("first_token_monotonic") - start
    m["duration_s"] = time.monotonic() - start
    return dict(output=output.hex(), metrics=m)


def validate(reply, sent, received):
    output = bytes.fromhex(reply["output"])
    m = reply["metrics"]
    require(len(output) == 512 and hashlib.sha256(output).hexdigest() == OUTPUT,
            "continuation mismatch")
    require(m["cached_tokens"] == 0 and m["vault_inaccessible"] is True
            and m["device"] == "Tesla T4" and m["vllm"] == "0.23.0", "wrong worker profile")
    require(0 < m["first_s"] <= m["duration_s"] <= received-sent, "invalid worker timing")
    # Bound first-token time without subtracting clocks on different machines.
    return output, dict(m, request_s=sent, response_s=received, continuation_sha256=OUTPUT,
                        first_lower_s=sent+m["first_s"],
                        first_upper_s=received-m["duration_s"]+m["first_s"])


def send(conn, value):
    data = json.dumps(value).encode()
    conn.sendall(struct.pack("!I", len(data))+data)


def read(conn, size):
    buf = bytearray()
    while len(buf) < size:
        chunk = conn.recv(size-len(buf))
        require(chunk, "disconnected")
        buf.extend(chunk)
    return bytes(buf)


def receive(conn):
    size, = struct.unpack("!I", read(conn, 4))
    require(0 < size <= 4096, "bad message size")
    return json.loads(read(conn, size))


def partition(address):
    # Only the disposable peer's outbound fixture port. Preserve SSH and all other traffic.
    rule = ["OUTPUT", "-p", "tcp", "-d", address, "--dport", str(PORT), "-j", "DROP"]
    def change(action):
        subprocess.run(["sudo", "-n", "iptables", "-w", "3", action, *rule], check=True, timeout=6)

    change("-I")
    try:
        start = time.monotonic()
        try:
            with socket.create_connection((address, PORT), timeout=0.75):
                raise ValueError("partition ineffective")
        except TimeoutError:
            return time.monotonic()-start
    finally:
        change("-D")

def peer(address, secret):
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.load_verify_locations("private/link.crt")

    def connect():
        raw = socket.create_connection((address, PORT), timeout=30)
        conn = ctx.wrap_socket(raw, server_hostname="seed-authority")
        conn.sendall(secret)
        return conn

    lease = secrets.token_bytes(32)
    with connect() as conn:
        reply = decode(read(conn, 7744))
        send(conn, reply)
        require(receive(conn) == "disconnect", "partition not scheduled")
    blocked = partition(address)
    with connect() as conn:
        send(conn, dict(lease=lease.hex(), blocked_s=blocked))
        decision = receive(conn)
        require(decision in ("duplicate", "fenced"), "missing decision")
        send(conn, lease.hex())
        require(receive(conn) == decision, "retry decision changed")
        print(json.dumps(dict(retry=decision, blocked_s=blocked)))


def run(listener, ctx, address, secret):
    def accept():
        raw, src = listener.accept()
        raw.settimeout(40)
        require(src[0] == address, "unexpected peer")
        conn = ctx.wrap_socket(raw, server_side=True)
        require(secrets.compare_digest(read(conn, 32), secret), "wrong peer credential")
        return conn

    path = VAULT / "authority.db"
    leases = {"a": secrets.token_bytes(32)}
    with accept() as conn:
        start = time.monotonic()
        elapsed = lambda: time.monotonic()-start
        fence(path)
        b, pins, ids, sizes, receipt = restore(VAULT, CODEC)
        verified = elapsed()
        raw = struct.pack("<1936I", *ids)
        with ThreadPoolExecutor(1) as pool:
            a_start = elapsed()
            def local_decode():
                return decode(raw), elapsed()
            local = pool.submit(local_decode)
            b_start = elapsed()
            conn.sendall(raw)
            remote = receive(conn)
            b_end = elapsed()
            a_reply, a_end = local.result()
        a, am = validate(a_reply, a_start, a_end)
        peer_output, bm = validate(remote, b_start, b_end)
        require(am["duration_s"] + bm["duration_s"] > max(a_end, b_end)-min(a_start, b_start),
                "no proven overlap")
        proofs = {"a": a, "b": peer_output}
        send(conn, "disconnect")
    cut = elapsed()
    require(confirm(path, leases["a"]) == "fenced", "premature write")
    with accept() as conn:
        claim = receive(conn)
        healed = elapsed()
        require(0.70 <= claim["blocked_s"] <= healed-cut+0.05, "partition not observed")
        untouched(path)
        leases["b"] = bytes.fromhex(claim["lease"])
        require(len(leases["b"]) == 32 and leases["a"] != leases["b"]
                and confirm(path, leases["b"]) == "fenced", "invalid passive lease")
        args = b, pins[-1], receipt, proofs, leases
        require(not crash("rollback", *args), "unexpected grant")
        untouched(path)
        restarted = elapsed()
        decision = json.loads(crash("lost-ack", *args))
        committed = elapsed()
        winner = decision["winner"]
        reconcile(path, *args, winner)
        completed = elapsed()
        send(conn, "duplicate" if winner == "b" else "fenced")
        require(receive(conn) == leases["b"].hex(), "different retry")
        retry = confirm(path, leases["b"])
        require(retry == ("duplicate" if winner == "b" else "fenced"), "remote replay")
        send(conn, retry)
    return dict(**decision, replicas=dict(a=am, b=bm), seed_pins=pins, seed_sizes=sizes,
                kv_bytes=0, cursor_bytes=len(raw), exact_new_tokens=112,
                authorised_writers=1, reservations=1, confirmations=1,
                stale_write_rejected=True, loser_fenced=True, duplicate_rejected=True,
                remote_retry=retry, partition_timeout_s=claim["blocked_s"],
                partition_to_reconnect_s=healed-cut, rollback_verified=True,
                lost_ack_reconciled=True, fence_to_verified_s=verified,
                fence_to_rollback_verified_s=restarted, fence_to_commit_upper_s=committed,
                fence_to_reconciled_s=completed, fence_to_remote_retry_s=elapsed())


if __name__ == "__main__":
    os.umask(0o077)
    mode = sys.argv[1]
    if mode in ("rollback", "lost-ack"):
        b, head, receipt, proofs, leases = json.load(sys.stdin)
        authority(VAULT / "authority.db", b, head, receipt,
                  {k: bytes.fromhex(v) for k, v in proofs.items()},
                  {k: bytes.fromhex(v) for k, v in leases.items()}, rollback=mode == "rollback")
    else:
        address = str(ipaddress.IPv4Address(sys.argv[2]))
        secret = Path("private/link.secret").read_bytes()
        require(len(secret) == 32, "bad link secret")
        if mode == "peer":
            peer(address, secret)
        elif mode == "serve":
            context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
            context.load_cert_chain("private/link.crt", "private/link.key")
            with socket.socket() as server:
                server.bind((str(ipaddress.IPv4Address(sys.argv[3])), PORT))
                server.listen(1)
                server.settimeout(60)
                print("ready", flush=True)
                report = run(server, context, address, secret)
                with Path("result.json").open("x") as out:
                    json.dump(report, out, indent=2)
        else:
            raise ValueError("invalid mode")
