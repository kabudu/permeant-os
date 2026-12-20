"""Off-origin supervisor for the fixed, two-generation Qwen reservation experiment."""
import hashlib
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier
import json
import os
from pathlib import Path
import secrets
import socket
import struct
import sys
import time

from seed_drill import (activate, canonical, certify, check_observation, confirm, digest,
                        invoke, owns, prepare, transaction)
from seed_mlx import CURSOR, FILES, OUTPUT, PROFILE, REVISION, require

PREFILL = "08a4ae6f2b985432a320783bc880f1e045ea4fbe0339f35fad88cb53959d59c7"
TARGET = dict(source=PROFILE, engine="vllm", version="0.23.0", dtype="float16",
              gpu="Tesla T4", prefix_cache=False, max_length=2048)
POLICY = digest(canonical(["continuation", OUTPUT, "one-writer"]))
MEMORY = canonical({"item": "A", "quantity": 1, "next": "confirm-reservation"})


def bridge(codec, **fields):
    return json.loads(invoke([codec], canonical(fields)))


def boundary(session, generation, parent, issued):
    request = digest(canonical([session, "reserve-1", digest(MEMORY)]))
    cursor = PREFILL if generation == 1 else CURSOR
    return dict(agent="reservation", session=session, generation=generation, predecessor=parent,
                epoch=1, issued=issued, expires=issued+1800, profile=digest(canonical(TARGET)),
                policy=POLICY, memory=digest(MEMORY),
                witness=digest(canonical([session, cursor, request, "pending"])),
                objective="confirm-reservation", cursor=1, operation="reserve-1", request=request,
                input_count=1920, evaluated_count=1920 if generation == 1 else 1935)


def publish(root, codec, stream):
    root.mkdir(mode=0o700)
    path = root / "authority.db"
    session = secrets.token_hex(16)
    key = list(secrets.token_bytes(32))
    signing = list(secrets.token_bytes(32))
    request = prepare(path, session, MEMORY)
    with transaction(path) as db:
        result = db.execute("SELECT result FROM effects WHERE id='reserve-1' AND request=?",
                            (request,)).fetchone()[0]
        receipt_pin = digest(canonical([session, request, result]))
        db.execute("CREATE TABLE history(generation INTEGER PRIMARY KEY, pin TEXT UNIQUE, issued INTEGER)")
    parent = None
    history = b""
    pins = []
    for gen, count, reference in [(1, 1920, PREFILL), (2, 16, CURSOR)]:
        history += stream.read(count*4)
        require(hashlib.sha256(history).hexdigest() == reference, "unwitnessed cursor")
        if gen == 2:
            require(not stream.read(1), "trailing history")
        b = boundary(session, gen, parent, int(time.time()))
        ids = list(struct.unpack(f"<{len(history)//4}I", history))
        sealed = bridge(codec, action="Seal", signing=signing, key=key,
                        seed=dict(boundary=b, tokens=ids))
        wire = bytes(sealed["wire"])
        pin = digest(wire)
        require(pin == sealed["digest"], "publication mismatch")
        with transaction(path) as db:
            check_observation(db, request, None)
            db.execute("INSERT INTO objects VALUES(?,?)", (pin, wire))
            db.execute("INSERT INTO history VALUES(?,?,?)", (gen, pin, b["issued"]))
            changed = db.execute("UPDATE authority SET head=?,witness=? WHERE epoch=1 AND head IS ?",
                                 (pin, b["witness"], parent)).rowcount
            require(changed == 1, "stale publication")
        pins.append(pin)
        parent = pin
    with transaction(path) as db:
        try:
            check_observation(db, request, "forged")
        except ValueError:
            pass
        else:
            raise ValueError("forged receipt accepted")
    # Separate from the object database. Never export signing or decryption keys.
    anchor = canonical(dict(signer=sealed["signer"], key=key, session=session, pins=pins,
                            receipt_pin=receipt_pin))
    with (root / "anchor").open("xb") as file:
        file.write(anchor)
        file.flush()
        os.fsync(file.fileno())
    fd = os.open(root, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)
    return pins


def fence(path):
    with transaction(path) as db:
        require(owns(db, 1, b"source"), "source already fenced")
        db.execute("UPDATE authority SET epoch=2,owner=NULL WHERE epoch=1")
    require(confirm(path, b"source") == "fenced", "stale lease survived")


def restore(root, codec, *, anchor_bytes=None):
    anchor = json.loads((root / "anchor").read_bytes() if anchor_bytes is None else anchor_bytes)
    pins = anchor["pins"]
    require(len(pins) == 2, "incomplete trusted chain")
    session = anchor["session"]
    parent = None
    sizes = []
    records = []
    with transaction(root / "authority.db") as db:
        rows = db.execute("SELECT generation,pin,issued FROM history ORDER BY generation").fetchall()
        require([row[:2] for row in rows] == list(enumerate(pins, 1)), "history mismatch")
        require(rows[0][2] <= rows[1][2], "generation time regressed")
        for gen, pin, issued in rows:
            b = boundary(session, gen, parent, issued)
            row = db.execute("SELECT contents FROM objects WHERE hash=? AND length(contents)<=32768",
                             (pin,)).fetchone()
            require(row is not None, "missing generation")
            sizes.append(len(row[0]))
            expected = PREFILL if gen == 1 else CURSOR
            records.append(dict(wire=list(row[0]), pin=pin, expected=b,
                                tokens_sha256="sha256:" + expected))
            parent = pin
        receipt = certify(db, b, pin, int(time.time()))
        require(digest(canonical([session, b["request"], receipt])) == anchor["receipt_pin"],
                "unwitnessed reservation result")
        pair = dict(records=records, key=anchor["key"], signer=anchor["signer"],
                    fenced_epoch=b["epoch"] + 1)
        ids = bridge(codec, action="Replay", pair=pair)
        require(digest(struct.pack(f"<{len(ids)}I", *ids)) == "sha256:" + CURSOR,
                "unexpected replay output")
        require(certify(db, b, pin, int(time.time())) == receipt, "receipt changed during replay")
    return b, pins, ids, sizes, receipt


def compete(path, boundary, head, ids, receipt, started):
    """Run two inference requests and race their claims through separate transactions."""
    from seed_vllm import request_standby
    names = ("a", "b")
    leases = {name: secrets.token_bytes(32) for name in names}

    def decode(name):
        sent = time.monotonic()
        output, metrics = request_standby(Path(f"standby-{name}.sock"), ids)
        finished = time.monotonic()
        first = metrics.pop("first_token_monotonic")
        require(sent <= first <= finished, "first token outside request")
        require(hashlib.sha256(output).hexdigest() == OUTPUT, "replica continuation mismatch")
        require(metrics["cached_tokens"] == 0 and metrics["vault_inaccessible"] is True,
                "replica isolation mismatch")
        return output, dict(metrics, fence_to_first_token_s=first-started,
                            request_s=sent-started, response_s=finished-started,
                            continuation_sha256=OUTPUT, exact_new_tokens=112)

    gate = Barrier(2, timeout=10)

    def claim(name):
        gate.wait()
        attempt = time.monotonic()
        granted = activate(path, boundary, head, decoded[name][0], leases[name],
                           expected_receipt=receipt)
        return dict(granted=granted, attempt_s=attempt-started,
                    decision_s=time.monotonic()-started)

    def write(name):
        status = confirm(path, leases[name])
        return status, time.monotonic()-started

    with ThreadPoolExecutor(max_workers=2) as pool:
        # The drill requires both proofs. Never activate a partial or divergent pair.
        decoded = dict(zip(names, pool.map(decode, names)))
        reports = {name: decoded[name][1] for name in names}
        peers = {m["peer_pid"] for m in reports.values()}
        require(len(peers) == 2 and all(peers), "expected distinct engine processes")
        require(max(m["request_s"] for m in reports.values()) <
                min(m["response_s"] for m in reports.values()), "requests did not overlap")
        require(all(confirm(path, token) == "fenced" for token in leases.values()),
                "premature activation")
        claims = dict(zip(names, pool.map(claim, names)))
        winners = [name for name in names if claims[name]["granted"]]
        require(len(winners) == 1, "expected exactly one authorisation")
        winner = winners[0]
        loser = next(name for name in names if name != winner)
        with transaction(path) as db:
            require(owns(db, 2, leases[winner]) and not owns(db, 2, leases[loser]),
                    "durable owner mismatch")
        writes = dict(zip(names, pool.map(write, names)))
    require(writes[winner][0] == "confirmed" and writes[loser][0] == "fenced",
            "loser escaped fence or winner failed")
    require(not activate(path, boundary, head, decoded[loser][0], leases[loser],
                         expected_receipt=receipt), "loser reclaimed authority")
    for name in names:
        reports[name].update(claims[name], write=writes[name][0])
    return leases[winner], writes[winner][1], dict(
        winner=winner, replicas=reports, authorised_writers=len(winners),
        cached_tokens=0, loser_retry_rejected=True,
        fence_to_first_token_s=reports[winner]["fence_to_first_token_s"])


def recover(root, codec, snapshot, *, standby=None, race=False):
    require({name for _, name in socket.if_nameindex()} == {"lo"}, "network not isolated")
    path = root / "authority.db"
    passive = secrets.token_bytes(32)
    require(confirm(path, passive) == "fenced", "standby wrote before fencing")
    started = time.monotonic()
    fence(path)
    require(confirm(path, passive) == "fenced", "standby wrote before activation")
    b, pins, ids, sizes, receipt = restore(root, codec)
    verified = time.monotonic()
    print(json.dumps(dict(stage="verified", pins=pins, sizes=sizes, epoch=2,
                          network="loopback-only", elapsed_s=verified-started)), flush=True)
    if race:
        lease, elapsed, metrics = compete(path, b, pins[-1], ids, receipt, started)
    else:
        from seed_vllm import regenerate, request_standby
        requested = time.monotonic()
        if standby is None:
            output, metrics = regenerate(snapshot, ids)
        else:
            output, metrics = request_standby(standby, ids)
        first = metrics.pop("first_token_monotonic")
        require(requested <= first <= time.monotonic(), "first token outside recovery request")
        metrics["fence_to_first_token_s"] = first - started
        lease = secrets.token_bytes(32)
        require(activate(path, b, pins[-1], output, lease, expected_receipt=receipt), "activation refused")
        require(confirm(path, lease) == "confirmed", "confirmation failed")
        elapsed = time.monotonic() - started
    require(confirm(path, lease) == "duplicate" and confirm(path, b"source") == "fenced"
            and confirm(path, passive) == "fenced",
            "replay or stale write")
    with transaction(path) as db:
        require(db.execute("SELECT count(*) FROM effects").fetchone() == (2,), "effect count")
        require(db.execute("SELECT result FROM effects WHERE id='confirm-1'").fetchone() == (receipt,),
                "confirmation mismatch")
    return dict(profile=b["profile"], seed_pins=pins, seed_sizes=sizes, memory_bytes=len(MEMORY),
                prewarmed=race or standby is not None, passive_write_rejected=True,
                kv_bytes=0, verified_generation=2, exact_new_tokens=112, continuation_sha256=OUTPUT,
                stale_write_rejected=True, duplicate_rejected=True, reservations=1, confirmations=1,
                network="loopback-only", fence_to_verified_s=verified-started,
                fence_to_confirmation_s=elapsed, **metrics)


if __name__ == "__main__":
    os.umask(0o077)
    action, directory, executable, *args = sys.argv[1:]
    if action in ("adaptive-publish", "adaptive"):
        TARGET.update(prefix_cache=True, block_size=16, qatq="0.9.1")
    if action == "adaptive":
        from seed_adaptive import benchmark
        report = benchmark(Path(directory), executable, Path(args[0]), fence, restore)
        with Path(args[1]).open("x") as file:
            json.dump(report, file, indent=2)
        sys.exit(0)
    if action == "preflight":
        require({name for _, name in socket.if_nameindex()} == {"lo"}, "network not isolated")
        from seed_vllm import regenerate
        regenerate(Path(args[0]))
    elif action in ("publish", "adaptive-publish"):
        print(json.dumps(publish(Path(directory), executable, sys.stdin.buffer)))
    elif action in ("recover", "warm", "race"):
        report = recover(Path(directory), executable, Path(args[0]),
                         race=action == "race",
                         standby=Path("standby.sock") if action == "warm" else None)
        with Path(args[1]).open("x") as file:
            json.dump(report, file, indent=2)
    else:
        raise SystemExit("expected publish or recover")
