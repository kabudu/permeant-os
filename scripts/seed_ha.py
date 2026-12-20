"""Three private Raft voters, two prewarmed engines, one scripted effect."""
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import secrets
import socket
import ssl
import struct
import subprocess
import sys
import time
from threading import Barrier

from seed_cross import CODEC, PORT, VAULT, decode, read, receive, send, validate
from seed_drill import activate, confirm, owns, transaction
from seed_mlx import require
from seed_offhost import fence, publish, restore
from seed_quorum import Unavailable, Voter, elect, evaluate, staging

KEY = b"/permeant/fixture"


def tls(role, server=False):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER if server else ssl.PROTOCOL_TLS_CLIENT)
    context.load_verify_locations(f"private/{role}.ca")
    context.load_cert_chain(f"private/{role}.crt", f"private/{role}.key")
    context.verify_mode = ssl.CERT_REQUIRED
    return context


def voters(addresses):
    ctx = tls("client")
    return [Voter(2379, KEY, host=host, context=ctx) for host in addresses]


def bootstrap(nodes):
    leader = elect(nodes, timeout=45)
    witness = nodes[2]
    if leader != witness:
        member = int(witness.post("maintenance/status", {})["header"]["member_id"])
        subprocess.run(["./etcdctl", "--endpoints=https://"+leader.host+":2379",
                        "--cacert=private/client.ca", "--cert=private/client.crt",
                        "--key=private/client.key", "move-leader", f"{member:x}"],
                       check=True, timeout=15)
    for _ in range(30):
        if elect(nodes) == witness:
            print("witness elected", flush=True)
            return
        time.sleep(.1)
    raise RuntimeError("leader transfer failed")


def publish_quorum(nodes):
    pins = publish(VAULT, CODEC, sys.stdin.buffer)
    ledger = VAULT/"authority.db"
    image = ledger.read_bytes()
    require(nodes[0].commit(0, image), "already published")
    require(all(node.read()[1] == image for node in nodes), "publication mismatch")
    ledger.unlink()  # No local authority fallback; retain only the independent anchor.
    print(json.dumps(pins))


def remote(address):
    with socket.create_connection((address, PORT), timeout=60) as raw:
        with tls("peer").wrap_socket(raw, server_hostname=address) as conn:
            result = decode(read(conn, 7744))
            lease = secrets.token_bytes(32)
            send(conn, dict(result, lease=lease.hex()))
            decision = receive(conn)
            require(decision in ("duplicate", "fenced"), "no decision")
            send(conn, lease.hex())
            require(receive(conn) == decision, "retry changed")
            print(json.dumps(dict(retry=decision)))


def prove(conn, ids, elapsed):
    raw = struct.pack("<1936I", *ids)

    def local():
        return decode(raw), elapsed()

    with ThreadPoolExecutor(1) as pool:
        sent_a = elapsed()
        job = pool.submit(local)
        sent_b = elapsed()
        conn.sendall(raw)
        remote_reply = receive(conn)
        end_b = elapsed()
        local_reply, end_a = job.result()
    a, am = validate(local_reply, sent_a, end_a)
    b, bm = validate(remote_reply, sent_b, end_b)
    require(am["duration_s"]+bm["duration_s"] > max(end_a, end_b)-sent_a,
            "unproven replay overlap")
    leases = [secrets.token_bytes(32), bytes.fromhex(remote_reply["lease"])]
    require(len(leases[1]) == 32 and leases[0] != leases[1], "invalid lease")
    return [a, b], leases, dict(a=am, b=bm)


def minority_probe(node, revision, image):
    status = node.post("maintenance/status", {})
    require(not int(status.get("leader", 0)), "witness not leaderless")
    try:
        node.commit(revision, image, timeout=.8)
    except Unavailable as exc:
        require("timed out" in str(exc) or "no leader" in str(exc), "unexpected probe error")
        return str(exc)
    raise ValueError("isolated voter returned a commit decision")


def recover(conn, nodes):
    witness = nodes[2]
    majority = nodes[:2]
    require(elect(nodes) == witness, "witness is not current leader")
    anchor = (VAULT/"anchor").read_bytes()
    print("cut", flush=True)
    require(input() == "isolated", "missing partition acknowledgement")
    start = time.monotonic()
    def elapsed():
        return time.monotonic()-start

    new = elect(majority)
    elected = elapsed()
    rev, before = new.read()
    _, staged = evaluate(before, anchor, fence)
    require(new.commit(rev, staged), "fence lost")
    rev, fenced = new.read()
    with staging(fenced, anchor) as (root, _):
        boundary, pins, ids, sizes, receipt = restore(root, CODEC)
    verified = elapsed()
    outputs, leases, metrics = prove(conn, ids, elapsed)
    proposals = []
    for i in range(2):
        ok, image = evaluate(fenced, anchor, lambda path: activate(
            path, boundary, pins[-1], outputs[i], leases[i], expected_receipt=receipt))
        require(ok, "invalid proposal")
        proposals.append(image)

    gate = Barrier(2, timeout=5)

    def claim(i):
        gate.wait()
        return majority[i].commit(rev, proposals[i])

    with ThreadPoolExecutor(3) as pool:
        probe = pool.submit(minority_probe, witness, rev, proposals[0])
        granted = list(pool.map(claim, range(2)))
        require(sum(granted) == 1, "expected one grant")
        winner = granted.index(True)
        owner_rev, owned = new.read()
        require(owned == proposals[winner], "wrong owner")
        with staging(owned, anchor) as (_, path):
            require(confirm(path, leases[1-winner]) == confirm(path, b"source") == "fenced",
                    "non-owner escaped")
            require(confirm(path, leases[winner]) == "confirmed", "confirmation failed")
            confirmed = path.read_bytes()
        require(new.commit(owner_rev, confirmed), "confirmation conflict")
        completed = elapsed()
        first_probe = probe.result()
    require(not new.commit(rev, proposals[1-winner]), "loser reclaimed")
    retry = "duplicate" if winner == 1 else "fenced"
    send(conn, retry)
    require(receive(conn) == leases[1].hex(), "different retry")
    with staging(confirmed, anchor) as (_, path):
        require(confirm(path, leases[1]) == retry, "remote retry mismatch")
        require(confirm(path, leases[winner]) == "duplicate", "effect repeated")
        with transaction(path) as db:
            require(owns(db, 2, leases[winner]), "wrong durable owner")
            require(db.execute("SELECT id,request,result FROM effects ORDER BY id").fetchall()
                    == [(k, boundary["request"], receipt) for k in ("confirm-1", "reserve-1")],
                    "wrong durable effects")
    send(conn, retry)
    # Hold the partition through confirmation and probe again well after the election.
    time.sleep(max(0, 10-elapsed()))
    late_probe = minority_probe(witness, rev, proposals[1])
    require(all(v.read()[1] == confirmed for v in majority), "majority diverged")
    return dict(winner="ab"[winner], replicas=metrics, seed_pins=pins, seed_sizes=sizes,
                cursor_bytes=7744, kv_bytes=0, exact_new_tokens=112, authorised_writers=sum(granted),
                reservations=1, confirmations=1, stale_write_rejected=True, loser_fenced=True,
                duplicate_rejected=True, remote_retry=retry, initial_leader="c",
                majority_leader="ab"[majority.index(new)], minority_probes=[first_probe, late_probe],
                isolated_to_election_s=elected, isolated_to_verified_s=verified,
                isolated_to_confirmation_s=completed, isolation_checked_s=elapsed(),
                ledger_sha256=hashlib.sha256(confirmed).hexdigest(), ledger_bytes=len(confirmed))


def after_loss(nodes):
    report = json.loads(Path("result.json").read_text())
    start = time.monotonic()
    leader = elect(nodes)
    rev, image = leader.read()
    require(hashlib.sha256(image).hexdigest() == report["ledger_sha256"], "changed after loss")
    # A distinct transaction records a verification marker, not another model task.
    def audit(path):
        with transaction(path) as db:
            require(db.execute("SELECT count(*) FROM effects").fetchone() == (2,), "effect count")
            db.execute("CREATE TABLE verified_after_loss(revision INTEGER PRIMARY KEY)")
            db.execute("INSERT INTO verified_after_loss VALUES(?)", (rev,))
    _, updated = evaluate(image, b"", audit)
    require(leader.commit(rev, updated), "majority write failed")
    require(not leader.commit(rev, image), "stale rollback accepted")
    require(all(v.read()[1] == updated for v in nodes), "post-loss disagreement")
    print(json.dumps(dict(post_loss_commit_verified=True, post_loss_audit_s=time.monotonic()-start)))


if __name__ == "__main__":
    os.umask(0o077)
    action, *addresses = sys.argv[1:]
    if action == "peer":
        remote(addresses[0])
    elif action == "setup":
        bootstrap(voters(addresses))
    elif action == "publish":
        publish_quorum(voters(addresses))
    elif action == "audit":
        after_loss(voters(addresses))
    elif action == "run":
        with socket.socket() as listener:
            listener.bind((addresses[0], PORT))
            listener.listen(1)
            listener.settimeout(40)
            print("ready", flush=True)
            raw, source = listener.accept()
            require(source[0] == addresses[1], "wrong peer")
            raw.settimeout(60)
            with tls("peer", server=True).wrap_socket(raw, server_side=True) as conn:
                report = recover(conn, voters(addresses))
            with Path("result.json").open("x") as out:
                json.dump(report, out, indent=2)
            print(json.dumps(report))
    else:
        raise ValueError("invalid action")
