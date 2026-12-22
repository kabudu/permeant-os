"""Three witnessed MLX cuts, native PAS1 recovery and one prewarmed vLLM engine."""
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import signal
import socket
import struct
import subprocess
import sys
import time

from seed_drill import activate, canonical, certify, confirm, prepare, transaction
from seed_mlx import CURSOR, OUTPUT, require
from seed_offhost import boundary, fence, MEMORY, PREFILL
from seed_vllm import request_standby

# Recorded independently from the pinned 128-ID MLX reference, not the sender.
NEXT = "eae015acfe78f9864ad4536b144f86ea0ad6870d9750a1e99dfb67c14b5cc199"


def capture(snapshot, command):
    argv = [sys.executable, "-B", Path(__file__).with_name("seed_mlx.py"), "live", snapshot]
    with subprocess.Popen(command, stdin=-1, stdout=-1) as remote:
        try:
            with subprocess.Popen(argv, stdin=-1, stdout=-1) as source:
                try:
                    pins = []
                    for size in (7680, 64):
                        raw = source.stdout.read(size)
                        require(len(raw) == size, "missing MLX cut")
                        remote.stdin.write(raw)
                        remote.stdin.flush()
                        pin = remote.stdout.readline(73).decode().strip()
                        require(re.fullmatch(r"sha256:[0-9a-f]{64}", pin), "no publication ACK")
                        pins.append(pin)
                    last = source.stdout.read(4)
                    require(len(last) == 4 and source.poll() is None, "source exited early")
                finally:
                    source.kill()
                    source.wait(timeout=10)
            require(source.returncode == -9, "source termination failed")
            reply, _ = remote.communicate(last, timeout=110)
            require(remote.returncode == 0 and reply.strip() == b"confirmed", "recovery failed")
        finally:
            if remote.poll() is None:
                remote.kill()
    print(json.dumps(dict(pins=pins, source_terminated=True, history_bytes=7748)))


def replay(root, executable, stream, ack):
    root.mkdir(mode=0o700)
    dbfile = root / "authority.db"
    session = secrets.token_hex(16)
    request = prepare(dbfile, session, MEMORY)
    with transaction(dbfile) as db:
        receipt, = db.execute("SELECT result FROM effects WHERE request=?", (request,)).fetchone()
    pins, sizes = [], []
    with subprocess.Popen([executable, root / "seeds"], stdin=-1, stdout=-1) as native:
        try:
            for gen, (size, expected) in enumerate(((7680, PREFILL), (64, CURSOR), (4, NEXT)), 1):
                raw = stream.read(size)
                require(len(raw) == size, "truncated MLX cut")
                started = time.monotonic()
                parent = pins[-1] if pins else None
                b = boundary(session, gen, parent, int(time.time()))
                b.update(witness="sha256:" + expected, evaluated_count=(1920, 1935, 1936)[gen-1])
                native.stdin.write(canonical(b) + b"\n" + raw)
                native.stdin.flush()
                event = native.stdout.readline(73).decode().strip()
                if event == "fence":
                    alert = time.monotonic()
                    fence(dbfile)
                    fenced = time.monotonic()
                    require(gen == 3 and len(pins) == 2, "unexpected divergence")
                    require(not stream.read(1), "trailing source data")
                    with transaction(dbfile) as db:
                        require(certify(db, accepted, pins[-1], int(time.time())) == receipt,
                                "receipt changed before replay")
                    native.stdin.write(b"2\n")
                    native.stdin.flush()
                    restored = native.stdout.read(7745)
                    require(native.wait(timeout=10) == 0 and len(restored) == 7744
                            and hashlib.sha256(restored).hexdigest() == CURSOR, "invalid replay")
                    return (dbfile, accepted, pins, sizes, receipt, list(struct.unpack("<1936I", restored)),
                            started, alert, fenced)
                require(gen < 3 and re.fullmatch(r"sha256:[0-9a-f]{64}", event), "fault missed")
                path = root / "seeds" / f"{gen}.pas1"
                require(path.stat().st_size <= 32768 and
                        "sha256:" + hashlib.sha256(path.read_bytes()).hexdigest() == event,
                        "uncommitted generation")
                with transaction(dbfile) as db:
                    changed = db.execute("UPDATE authority SET head=?,witness=? WHERE epoch=1 AND head IS ?",
                                         (event, b["witness"], parent)).rowcount
                    require(changed == 1, "stale head")
                accepted = b
                pins.append(event)
                sizes.append(path.stat().st_size)
                ack(event)
        finally:
            if native.poll() is None:
                native.kill()
    raise ValueError("no fault")


def recover(root, executable, stream, ack):
    path, b, pins, sizes, receipt, ids, started, alert, fenced = replay(root, executable, stream, ack)
    passive = secrets.token_bytes(32)
    require(confirm(path, passive) == "fenced", "passive write")
    requested = time.monotonic()
    output, metrics = request_standby(Path("standby.sock"), ids)
    first = metrics.pop("first_token_monotonic")
    require(requested <= first <= time.monotonic(), "invalid token time")
    require(hashlib.sha256(output).hexdigest() == OUTPUT, "wrong continuation")
    validated = time.monotonic()
    lease = secrets.token_bytes(32)
    require(activate(path, b, pins[-1], output, lease, expected_receipt=receipt), "activation denied")
    require(confirm(path, lease) == "confirmed", "task failed")
    completed = time.monotonic()
    require(confirm(path, lease) == "duplicate" and confirm(path, b"source") == "fenced"
            and confirm(path, passive) == "fenced", "stale or duplicate write")
    with transaction(path) as db:
        require(dict(db.execute("SELECT id,result FROM effects")) ==
                {"reserve-1": receipt, "confirm-1": receipt}, "wrong effects")
    return dict(profile=b["profile"], seed_pins=pins, seed_sizes=sizes, kv_bytes=0,
                source_id_bytes=7748, fault_generation=3, verified_generation=2,
                exact_new_tokens=112, exact_total_tokens=128, continuation_sha256=OUTPUT,
                stale_write_rejected=True, duplicate_rejected=True, passive_write_rejected=True,
                reservations=1, confirmations=1, detection_s=alert-started,
                alert_to_fence_s=fenced-alert, alert_to_request_s=requested-alert,
                alert_to_first_token_s=first-alert, alert_to_validated_output_s=validated-alert,
                alert_to_confirmation_s=completed-alert, **metrics)


if __name__ == "__main__":
    os.umask(0o077)
    signal.alarm(200)
    if sys.argv[1] == "source":
        capture(sys.argv[2], sys.argv[3:])
    else:
        require(sys.argv[1] == "target" and {n for _, n in socket.if_nameindex()} == {"lo"},
                "not isolated")
        report = recover(Path("private/vault"), "target/release/examples/seed_live",
                         sys.stdin.buffer, lambda pin: print(pin, flush=True))
        with Path("result.json").open("x") as out:
            json.dump(report, out, indent=2)
        print("confirmed", flush=True)
