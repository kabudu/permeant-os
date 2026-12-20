"""AWS 2-of-3 release fixture: D signs an altered share with its enrolled identity."""
from contextlib import ExitStack, closing
import json
import os
from pathlib import Path
import secrets
import sqlite3
import sys
import time

from Cryptodome.PublicKey import ECC
from Cryptodome.Signature import eddsa

from seed_cross import CODEC, VAULT, receive, send
from seed_drill import owns
from seed_ha import voters
from seed_independent import HANDOFF, RACE, SHARE, channel, exchange, recover
from seed_mlx import require
from seed_offhost import publish
from seed_quorum import elect, staging
from seed_threshold import Approval, Envelope, Request, approve, sha, unlock, wrap

BAD_PORT = 19445
ROLES = "abd"


def pack(env):
    return dict(binding=env.binding, nonce=env.nonce.hex(), ciphertext=env.ciphertext.hex(),
                tag=env.tag.hex(), commitments=env.commitments,
                identities=[k.hex() for k in env.identities])


def unpack(data):
    return Envelope(data["binding"], bytes.fromhex(data["nonce"]),
                    bytes.fromhex(data["ciphertext"]), bytes.fromhex(data["tag"]),
                    tuple(data["commitments"]), tuple(map(bytes.fromhex, data["identities"])))


def distribute(addresses):
    a, b, c, d = addresses
    nodes = voters([a, b, c])
    require(elect(nodes) == nodes[2], "supervisor not leader")
    pins = publish(VAULT, CODEC, sys.stdin.buffer)
    image = (VAULT/"authority.db").read_bytes()
    require(nodes[2].commit(0, image), "already published")
    rev, observed = nodes[2].read()
    require(observed == image and all(v.read() == (rev, image) for v in nodes[:2]),
            "publication mismatch")
    expected = publication_fence(image)
    with ExitStack() as stack:
        receivers = [stack.enter_context(channel(c, peer, HANDOFF, False, identity="release"))
                     for peer in (a, b, d)]
        keys = [bytes.fromhex(receive(conn)) for conn in receivers]
        envelope, parts = wrap((VAULT/"anchor").read_bytes(), sha(expected), keys)
        for conn, (index, part), role in zip(receivers, parts, ROLES):
            send(conn, dict(role=role, part=part.hex(), envelope=pack(envelope),
                            image_sha256=sha(image), revision=rev))
            require(receive(conn) == envelope.commitments[index-1], "share receipt missing")
    require(elect(nodes) == nodes[2], "leader changed")
    print(json.dumps(pins))


def store(role, addresses):
    i = ROLES.index(role)
    address = addresses["abcd".index(role)]
    key = ECC.generate(curve="Ed25519")
    with channel(address, addresses[2], HANDOFF, True, identity="release") as conn:
        public = key.public_key().export_key(format="raw")
        send(conn, public.hex())
        piece = receive(conn)
        env = unpack(piece["envelope"])
        require(piece["role"] == role and env.identities[i] == public
                and env.commitments[i] == sha(bytes.fromhex(piece["part"])), "wrong assignment")
        if role != "d":
            rev, image = voters(addresses[:2])[i].read()
            require(rev == piece["revision"] and sha(image) == piece["image_sha256"],
                    "publication mismatch")
        with SHARE.open("x") as f:
            json.dump(dict(piece, private=key.export_key(format="DER").hex()), f)
            f.flush()
            os.fsync(f.fileno())
        fd = os.open(SHARE.parent, os.O_RDONLY)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
        send(conn, env.commitments[i])


def signed(piece, request, corrupt=False):
    index = ROLES.index(piece["role"])+1
    part = bytes.fromhex(piece["part"])
    if corrupt:
        require(index == 3, "fault injection only on D")
        part = bytes([part[0] ^ 1])+part[1:]
    key = ECC.import_key(bytes.fromhex(piece["private"]))
    reply = approve(key, index, part, request, piece["envelope"]["binding"])
    return [reply.index, reply.share.hex(), reply.signature.hex()]


def parse(data, expected):
    index, part, signature = data
    require(type(index) is int and index == expected, "wrong responder")
    return Approval(index, bytes.fromhex(part), bytes.fromhex(signature))


def fault(role, addresses):
    i = "ab".index(role)
    piece = json.loads(SHARE.read_text())
    require(piece["role"] == "d" and not Path("private/client.key").exists()
            and not Path("private/peer.key").exists(), "unexpected voter credential")
    with channel(addresses[2], addresses[i], BAD_PORT+i, True, identity="release") as conn:
        request = Request(**receive(conn))
        send(conn, signed(piece, request, corrupt=True))


def check_release(env, request, own, other, bad):
    # Prove that D really signed the wrong share, not just a broken transport.
    eddsa.new(eddsa.import_public_key(env.identities[2]), "rfc8032").verify(
        request.message(3, bad.share), bad.signature)
    require(bad.index == 3 and sha(bad.share) != env.commitments[2], "fault not injected")
    for batch in ([bad], [bad, own], [bad, other]):
        try:
            unlock(env, request, batch)
        except ValueError as exc:
            require(str(exc) == "insufficient distinct approvals", "unexpected refusal")
        else:
            raise ValueError("invalid release")
    anchor, pair = unlock(env, request, [bad, own, other])
    require(pair == [1, 2], "unexpected holder pair")
    return anchor, dict(approved_holders=["a", "b"], rejected_holder="d",
                        corrupt_signature_valid=True, insufficient_batches_rejected=3)


def publication_fence(image):
    # Reproduce C's SQLite secure-delete build in an isolated staging copy.
    # Bytes 96:100 record the last writing SQLite version, not the epoch.
    with staging(image, b"") as (_, path):
        with closing(sqlite3.connect(path)) as db:
            require(db.execute("PRAGMA secure_delete=ON").fetchone() == (1,),
                    "unsupported publication encoding")
            with db:
                require(owns(db, 1, b"source"), "invalid publication owner")
                db.execute("UPDATE authority SET epoch=2,owner=NULL WHERE epoch=1")
        result = path.read_bytes()
    return result[:96]+image[96:100]+result[100:]


def release(addresses, conn, piece, rev, fenced, image):
    i = "ab".index(piece["role"])
    env = unpack(piece["envelope"])
    # recover() already proved that the live image exactly matches a fresh
    # local fence of this pinned publication. Check C's representation too.
    require(sha(publication_fence(image)) == env.binding, "wrong fenced state")
    if i == 0:
        request = Request(rev, env.binding, secrets.token_hex(32), int(time.time())+30)
        send(conn, vars(request))
    else:
        request = Request(**receive(conn))
        require(request.revision == rev, "wrong revision")
    mine = signed(piece, request)
    with channel(addresses[i], addresses[2], BAD_PORT+i, False, identity="release") as remote:
        send(remote, vars(request))
        bad = parse(receive(remote), 3)
    other = parse(exchange(conn, mine), 2-i)
    return check_release(env, request, parse(mine, i+1), other, bad)


if __name__ == "__main__":
    os.umask(0o077)
    action, role, *ips = sys.argv[1:]
    if action == "distribute":
        distribute(ips)
    elif action == "store":
        store(role, ips)
    elif action == "fault":
        fault(role, ips)
    elif action in ("recover", "resume"):
        i = "ab".index(role)
        with channel(ips[i], ips[1-i], RACE, i == 0) as peer:
            report = recover(role, ips[:2], peer, release=lambda *args: release(ips, *args),
                             resume=action == "resume")
        print(json.dumps(report))
    else:
        raise ValueError("unknown action")
