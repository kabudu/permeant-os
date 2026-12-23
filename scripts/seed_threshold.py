"""Local 2-of-3 release fixture. Only the trusted gateway talks to the ledger."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
from dataclasses import dataclass
import hashlib
from io import BytesIO
import json
import os
from pathlib import Path
import secrets
import ssl
import struct
import subprocess
import sys
import tempfile
from threading import Barrier
import time

from Cryptodome.Cipher import AES
from Cryptodome.Protocol.SecretSharing import Shamir
from Cryptodome.PublicKey import ECC
from Cryptodome.Signature import eddsa

from seed_drill import activate, canonical, confirm, owns, runtime, transaction
from seed_ha_controller import certificates
from seed_mlx import OUTPUT, require
from seed_offhost import fence, publish, restore
from seed_quorum import Voter, elect, evaluate, port, staging

SLOTS = (1, 2, 3)


def sha(data):
    return hashlib.sha256(data).hexdigest()


@dataclass(frozen=True)
class Envelope:
    binding: str
    nonce: bytes
    ciphertext: bytes
    tag: bytes
    commitments: tuple
    identities: tuple


@dataclass(frozen=True)
class Request:
    revision: int
    binding: str
    challenge: str
    expires: int

    def message(self, index, share):
        return canonical(["permeant/threshold/v1", self.binding, self.revision,
                          self.challenge, self.expires, index, sha(share)])


@dataclass(frozen=True)
class Approval:
    index: int
    share: bytes
    signature: bytes


def wrap(anchor, binding, identities):
    require(len(identities) == len(set(identities)) == 3, "three distinct holders required")
    key = secrets.token_bytes(16)
    cipher = AES.new(key, AES.MODE_GCM, nonce=secrets.token_bytes(12))
    cipher.update(binding.encode())
    ciphertext, tag = cipher.encrypt_and_digest(anchor)
    shares = Shamir.split(2, 3, key)
    return Envelope(binding, cipher.nonce, ciphertext, tag,
                    tuple(sha(part) for _, part in shares), tuple(identities)), shares


def approve(private, index, share, request, expected):
    require(request.binding == expected and request.revision > 0 and
            time.time() < request.expires <= time.time()+60, "release outside policy")
    signature = eddsa.new(private, "rfc8032").sign(request.message(index, share))
    return Approval(index, share, signature)


def unlock(envelope, request, responses):
    require(request.binding == envelope.binding and time.time() < request.expires,
            "expired or wrong release")
    verified = {}
    for approval in responses:
        i = approval.index
        if (type(i) is not int or i not in SLOTS or i in verified
                or len(approval.share) != 16 or len(approval.signature) != 64
                or sha(approval.share) != envelope.commitments[i-1]):
            continue
        key = eddsa.import_public_key(envelope.identities[i-1])
        try:
            eddsa.new(key, "rfc8032").verify(request.message(i, approval.share), approval.signature)
        except ValueError:
            continue
        verified[i] = approval.share
    require(len(verified) >= 2, "insufficient distinct approvals")
    pair = sorted(verified.items())[:2]
    cipher = AES.new(Shamir.combine(pair), AES.MODE_GCM, nonce=envelope.nonce)
    cipher.update(request.binding.encode())
    return cipher.decrypt_and_verify(envelope.ciphertext, envelope.tag), [i for i, _ in pair]


def holder():
    """One-shot child: a private identity and one share; no voter handle or anchor."""
    private = ECC.generate(curve="Ed25519")
    print(private.public_key().export_key(format="raw").hex(), flush=True)
    index, part, expected = json.loads(input())
    share = bytes.fromhex(part)
    print("stored", flush=True)
    request = Request(**json.loads(input()))
    approval = approve(private, index, share, request, expected)
    print(approval.signature.hex(), approval.share.hex())


def write_line(child, value):
    child.stdin.write(json.dumps(value)+"\n")
    child.stdin.flush()


def provision(stack, anchor, binding):
    children = []
    identities = []
    for _ in SLOTS:
        child = stack.enter_context(subprocess.Popen(
            [sys.executable, "-B", __file__, "holder"], stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, text=True))
        children.append(child)
        identities.append(bytes.fromhex(child.stdout.readline().strip()))
    envelope, parts = wrap(anchor, binding, identities)
    for child, (index, share) in zip(children, parts):
        write_line(child, [index, share.hex(), binding])
        require(child.stdout.readline().strip() == "stored", "handoff failed")
    return envelope, children


def collect(children, request, missing):
    responses = []
    for i, child in enumerate(children, 1):
        if i != missing:
            write_line(child, vars(request))
    for i, child in enumerate(children, 1):
        if i != missing:
            result, _ = child.communicate(timeout=5)
            require(child.returncode == 0, "holder failed")
            sig, share = result.split()
            responses.append(Approval(i, bytes.fromhex(share), bytes.fromhex(sig)))
    return responses

@contextmanager
def authenticated_cluster(binary):
    from seed_ha_controller import etcd_args
    with tempfile.TemporaryDirectory() as tmp, ExitStack() as stack:
        root = Path(tmp)
        addresses = ["127.0.0.1"]*3
        certificates(root, addresses)
        ports = [port() for _ in range(6)]
        require(len(set(ports)) == 6, "port collision")
        env = {k: v for k, v in os.environ.items() if not k.startswith("ETCD_")}
        for i in range(3):
            work = root/f"node{i}"
            work.mkdir()
            (root/str(i)).rename(work/"private")
            args = etcd_args(i, addresses, peer_ports=ports[:3], client_port=ports[3+i])
            process = stack.enter_context(subprocess.Popen(
                [binary, *args], cwd=work, env=env, stdout=subprocess.DEVNULL))
            stack.callback(process.kill)
        private = root/"node0/private"
        ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        ctx.load_verify_locations(private/"client.ca")
        ctx.load_cert_chain(private/"client.crt", private/"client.key")
        yield ports[3:], ctx


def race(nodes, rev, fenced, boundary, head, outputs, receipt):
    leases = [secrets.token_bytes(32) for _ in outputs]
    barrier = Barrier(2, timeout=5)

    def claim(i):
        ok, image = evaluate(fenced, b"", lambda path: activate(
            path, boundary, head, outputs[i], leases[i], expected_receipt=receipt))
        require(ok, "invalid proposal")
        barrier.wait()
        return nodes[i].commit(rev, image), image

    with ThreadPoolExecutor(2) as pool:
        proposals = list(pool.map(claim, (0, 1)))
    winners = [i for i, (ok, _) in enumerate(proposals) if ok]
    require(len(winners) == 1, "wrong writer count")
    winner = winners[0]
    loser = 1-winner
    current, owned = nodes[winner].read()
    require(owned == proposals[winner][1], "owner mismatch")
    with staging(owned, b"") as (_, path):
        require(confirm(path, leases[loser]) == confirm(path, b"source") == "fenced",
                "non-owner write")
        require(confirm(path, leases[winner]) == "confirmed", "effect not committed")
        confirmed = path.read_bytes()
    require(nodes[winner].commit(current, confirmed), "confirmation conflict")
    completed = time.monotonic()
    require(not nodes[loser].commit(rev, proposals[loser][1]), "stale activation")
    require(all(v.read()[1] == confirmed for v in nodes), "ledger disagreement")
    with staging(confirmed, b"") as (_, path):
        require(confirm(path, leases[winner]) == "duplicate", "duplicate confirmation")
        with transaction(path) as db:
            require(owns(db, 2, leases[winner]), "wrong durable owner")
            require(db.execute("SELECT id,request,result FROM effects ORDER BY id").fetchall()
                    == [(k, boundary["request"], receipt) for k in ("confirm-1", "reserve-1")],
                    "wrong durable effects")
    return "ab"[winner], completed


def provision_session(nodes, stack, codec, snapshot):
    raw = runtime("source", snapshot)
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)/"vault"
        pins = publish(root, codec, BytesIO(raw))
        image = (root/"authority.db").read_bytes()
        require(nodes[0].commit(0, image), "already published")
        _, expected = evaluate(image, b"", fence)
        envelope, children = provision(stack, (root/"anchor").read_bytes(), sha(expected))
    return pins, envelope, children


def trial(nodes, codec, snapshot, missing):
    with ExitStack() as stack:
        pins, envelope, children = provision_session(nodes, stack, codec, snapshot)
        offline = children[missing-1]
        offline.kill()
        offline.wait(timeout=5)
        start = time.monotonic()
        revision, image = nodes[0].read()
        _, staged = evaluate(image, b"", fence)
        require(sha(staged) == envelope.binding, "wrong checkpoint")
        require(nodes[0].commit(revision, staged), "fence conflict")
        rev, fenced = nodes[1].read()
        require(fenced == staged, "fence not durable")
        request = Request(rev, sha(fenced), secrets.token_hex(32), int(time.time())+30)
        responses = collect(children, request, missing)
        for response in responses:
            try:
                unlock(envelope, request, [response, response])
            except ValueError as exc:
                require(str(exc) == "insufficient distinct approvals", "unexpected rejection")
            else:
                raise ValueError("one holder sufficient")
        require(nodes[2].read() == (rev, fenced), "ledger changed during release")
        anchor, pair = unlock(envelope, request, responses)
        released = time.monotonic()
        with staging(fenced, b"") as (root, _):
            b, actual, ids, sizes, receipt = restore(root, codec, anchor_bytes=anchor)
        require(pins == actual, "wrong chain")
        del anchor, responses
        verified = time.monotonic()
    cursor = struct.pack("<1936I", *ids)
    with ThreadPoolExecutor(2) as pool:
        outputs = list(pool.map(lambda _: runtime("target", snapshot, cursor), (0, 1)))
    require(all(sha(out) == OUTPUT for out in outputs), "output mismatch")
    replayed = time.monotonic()
    winner, completed = race(nodes, rev, fenced, b, pins[-1], outputs, receipt)
    return dict(missing=missing, approved=pair, winner=winner, authorised_writers=1,
                seed_pins=pins, seed_sizes=sizes, cursor_bytes=len(cursor), kv_bytes=0,
                exact_new_tokens=112, output_sha256=OUTPUT, reservations=1, confirmations=1,
                source_fenced=True, loser_fenced=True, duplicate_rejected=True,
                single_holder_rejections=2, fence_to_release_s=released-start,
                fence_to_verified_s=verified-start, cold_replays_s=replayed-verified,
                fence_to_confirmation_s=completed-start)


if __name__ == "__main__":
    os.umask(0o077)
    if sys.argv[1] == "holder":
        holder()
    else:
        binary, codec, snapshot = sys.argv[1:]
        with authenticated_cluster(binary) as (ports, context):
            for missing in SLOTS:
                key = secrets.token_bytes(24)
                nodes = [Voter(p, key, context=context) for p in ports]
                elect(nodes)
                print(json.dumps(trial(nodes, codec, snapshot, missing)), flush=True)
