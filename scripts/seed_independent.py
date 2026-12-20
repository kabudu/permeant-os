"""Supervisor-loss fixture: independent T4 replay and majority-gated effect commit."""
import base64
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import struct
import sys
import time

from seed_cross import CODEC, VAULT, decode, receive, send, validate
from seed_drill import activate, confirm, owns, transaction
from seed_ha import tls, voters
from seed_mlx import require
from seed_offhost import fence, publish, restore
from seed_quorum import elect, evaluate, staging

SHARE = Path("private/recovery-share")
HANDOFF = 19444
RACE = 19443


def sha(data):
    return hashlib.sha256(data).hexdigest()


def xor(left, right):
    require(0 < len(left) == len(right) <= 1400, "bad share size")
    return bytes(a ^ b for a, b in zip(left, right))


def split(anchor, image, revision):
    # One fresh uniform mask per publication. Neither share contains the anchor.
    mask = secrets.token_bytes(len(anchor))
    return [dict(role=role, part=part.hex(), anchor_sha256=sha(anchor),
                 image_sha256=sha(image), revision=revision)
            for role, part in zip("ab", (mask, xor(mask, anchor)))]


def combine(local, other):
    require({local["role"], other["role"]} == {"a", "b"}, "duplicate share")
    for field in ("revision", "anchor_sha256", "image_sha256"):
        require(local[field] == other[field], "mixed publication")
    anchor = xor(bytes.fromhex(local["part"]), bytes.fromhex(other["part"]))
    require(sha(anchor) == local["anchor_sha256"], "corrupt share")
    return anchor


@contextmanager
def channel(address, peer, port, listen, *, identity="peer"):
    if listen:
        with socket.socket() as listener:
            listener.bind((address, port))
            listener.listen(1)
            listener.settimeout(90)
            print("ready", flush=True)
            raw, src = listener.accept()
            require(src[0] == peer, "unexpected peer address")
    else:
        raw = socket.create_connection((peer, port), timeout=60)
    with raw:
        raw.settimeout(60)
        raw.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        with tls(identity, server=listen).wrap_socket(
                raw, server_side=listen, server_hostname=None if listen else peer) as conn:
            require(("IP Address", peer) in conn.getpeercert()["subjectAltName"], "peer mismatch")
            yield conn


def distribute(addresses):
    nodes = voters(addresses)
    require(elect(nodes) == nodes[2], "supervisor not leader")
    pins = publish(VAULT, CODEC, sys.stdin.buffer)
    image = (VAULT/"authority.db").read_bytes()
    require(nodes[2].commit(0, image), "already published")
    rev, observed = nodes[2].read()
    require(observed == image and all(v.read() == (rev, image) for v in nodes[:2]),
            "publication mismatch")
    pieces = split((VAULT/"anchor").read_bytes(), image, rev)
    for peer, piece in zip(addresses[:2], pieces):
        with channel(addresses[2], peer, HANDOFF, False) as conn:
            send(conn, piece)
            require(receive(conn) == sha(bytes.fromhex(piece["part"])), "missing share receipt")
    require(elect(nodes) == nodes[2], "supervisor lost leadership")
    print(json.dumps(pins))


def store_piece(role, addresses):
    index = "ab".index(role)
    with channel(addresses[index], addresses[2], HANDOFF, True) as conn:
        piece = receive(conn)
        require(piece["role"] == role, "misrouted share")
        rev, image = voters(addresses[:2])[index].read()
        require(rev == piece["revision"] and sha(image) == piece["image_sha256"], "stale share")
        with SHARE.open("x") as f:
            json.dump(piece, f)
            f.flush()
            os.fsync(f.fileno())
        fd = os.open(SHARE.parent, os.O_RDONLY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
        send(conn, sha(bytes.fromhex(piece["part"])))


def exchange(conn, message):
    send(conn, message)
    return receive(conn)


def resume_publication(local, piece, current_rev, current):
    require(current_rev == piece["revision"]+1, "not an interrupted initial fence")
    row, = local.post("kv/range", {"key": local.key,
                                   "revision": str(piece["revision"])})["kvs"]
    require(row["key"] == local.key and int(row["mod_revision"]) == piece["revision"],
            "unexpected historical revision")
    image = base64.b64decode(row["value"], validate=True)
    require(sha(image) == piece["image_sha256"], "publication changed")
    _, staged = evaluate(image, b"", fence)
    require(staged == current, "wrong interrupted fence")
    return piece["revision"], image


def recover(role, addresses, conn, *, release=None, resume=False):
    require(not VAULT.exists(), "unexpected supervisor vault")
    piece = json.loads(SHARE.read_bytes())
    require(piece["role"] == role, "wrong share")
    nodes = voters(addresses)
    local = nodes["ab".index(role)]
    if role == "a":
        start = time.monotonic()
        require(exchange(conn, "start") == "started", "missing start acknowledgement")
        skew_bound = time.monotonic()-start
    else:
        require(receive(conn) == "start", "missing start")
        start = time.monotonic()
        send(conn, "started")
        skew_bound = 0

    def elapsed():
        return time.monotonic()-start

    leader = elect(nodes)
    revision, image = local.read()
    if resume:
        require(release is not None, "resume requires threshold release")
        revision, image = resume_publication(local, piece, revision, image)
    require(revision == piece["revision"] and sha(image) == piece["image_sha256"],
            "publication changed")
    _, staged = evaluate(image, b"", fence)
    require(exchange(conn, sha(staged)) == sha(staged), "inconsistent proposed fence")
    fenced_by_me = None
    if not resume:
        fenced_by_me = local.commit(revision, staged)
        other_fenced = exchange(conn, fenced_by_me)
        require(other_fenced is (not fenced_by_me), "ambiguous fence")
    rev, fenced = local.read()
    require(rev == revision+1 and fenced == staged, "missing durable fence")
    evidence = {}
    if release is None:
        anchor = combine(piece, exchange(conn, piece))
    else:
        anchor, evidence = release(conn, piece, rev, fenced, image)
        require(local.read() == (rev, fenced), "fence changed during release")
        evidence["release_s"] = elapsed()
    with staging(fenced, b"") as (root, _):
        b, pins, ids, sizes, receipt = restore(root, CODEC, anchor_bytes=anchor)
    del anchor, piece
    verified = elapsed()
    reply = decode(struct.pack("<1936I", *ids))
    output, metrics = validate(reply, verified, elapsed())
    lease = secrets.token_bytes(32)
    ok, proposal = evaluate(fenced, b"", lambda path: activate(
        path, b, pins[-1], output, lease, expected_receipt=receipt))
    require(ok, "invalid candidate")
    proof = [rev, pins[-1], sha(output)]
    require(exchange(conn, proof) == proof, "different replay")
    attempt = elapsed()
    granted = local.commit(rev, proposal)
    require(exchange(conn, granted) is (not granted), "ambiguous winner")
    owner_rev, owned = local.read()
    require((proposal == owned) == granted and owner_rev > rev, "unexpected owner")
    with staging(owned, b"") as (_, path):
        require(confirm(path, b"source") == "fenced", "source write")
        result = confirm(path, lease)
        require(result == ("confirmed" if granted else "fenced"), "incorrect grant")
        updated = path.read_bytes()
    require(exchange(conn, result) == ("fenced" if granted else "confirmed"), "bad peer effect")
    completed = None
    if granted:
        require(local.commit(owner_rev, updated), "confirmation lost")
        completed = elapsed()
    require(exchange(conn, "checked") == "checked", "lost confirmation barrier")
    require(not local.commit(rev, proposal), "stale activation retry")
    final_rev, final = local.read()
    require(final_rev > owner_rev and (not granted or final == updated), "effect mismatch")
    with staging(final, b"") as (_, path):
        retry = confirm(path, lease)
        require(retry == ("duplicate" if granted else "fenced"), "retry escaped")
        with transaction(path) as db:
            require(owns(db, 2, lease) == granted, "wrong durable owner")
            require(db.execute("SELECT id,request,result FROM effects ORDER BY id").fetchall()
                    == [(k, b["request"], receipt) for k in ("confirm-1", "reserve-1")],
                    "wrong effects")
    require(exchange(conn, sha(final)) == sha(final), "different final ledgers")
    return dict(role=role, pins=pins, sizes=sizes, ledger_sha256=sha(final),
                leader="ab"[nodes.index(leader)], fence_won=fenced_by_me, granted=granted,
                retry=retry, effect=result, reservations=1, confirmations=1,
                kv_bytes=0, exact_new_tokens=112, preexisting_vault=False,
                start_bound_s=skew_bound, verified_s=verified, attempt_s=attempt,
                completed_s=completed, checked_s=elapsed(), metrics=metrics,
                resumed_fence=resume, **evidence)


if __name__ == "__main__":
    os.umask(0o077)
    action, role, *addresses = sys.argv[1:]
    if action == "distribute":
        distribute(addresses)
    elif action == "store":
        store_piece(role, addresses)
    elif action == "recover":
        i = "ab".index(role)
        require(len(addresses) == 2, "recovery requires only surviving peers")
        with channel(addresses[i], addresses[1-i], RACE, i == 0) as conn:
            report = recover(role, addresses, conn)
        print(json.dumps(report))
    else:
        raise ValueError("unexpected action")
