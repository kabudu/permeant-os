"""Single-host AgentSeedV1 fault fixture. Supervisor owns the ledger and keys."""
import hashlib
import json
import secrets
import sqlite3
import struct
import subprocess
import sys
import tempfile
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
from pathlib import Path
from threading import Barrier

from seed_mlx import CURSOR, OUTPUT, PROFILE, require


def digest(raw):
    return "sha256:" + hashlib.sha256(raw).hexdigest()


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def invoke(argv, payload):
    proc = subprocess.run(argv, input=payload, capture_output=True, timeout=120)
    if proc.returncode:
        raise ValueError(f"{Path(argv[0]).name} refused request (exit {proc.returncode})")
    return proc.stdout


def runtime(role, snapshot, data=b""):
    return invoke([sys.executable, "-B", Path(__file__).with_name("seed_mlx.py"), role, snapshot], data)


@contextmanager
def transaction(path):
    with closing(sqlite3.connect(path, timeout=10)) as db, db:
        db.execute("BEGIN IMMEDIATE")
        yield db


def prepare(path, session, memory):
    # The request ID is also the destination's idempotency key.
    request = digest(canonical([session, "reserve-1", digest(memory)]))
    with transaction(path) as db:
        db.execute("CREATE TABLE authority(epoch INTEGER, owner TEXT, head TEXT, witness TEXT)")
        db.execute("INSERT INTO authority VALUES(1,?,NULL,NULL)", (digest(b"source"),))
        db.execute("CREATE TABLE journal(id TEXT PRIMARY KEY, request TEXT, receipt TEXT)")
        db.execute("INSERT INTO journal VALUES('reserve-1',?,NULL)", (request,))
        db.execute("CREATE TABLE objects(hash TEXT PRIMARY KEY, contents BLOB)")
        db.execute("INSERT INTO objects VALUES(?,?)", (digest(memory), memory))
        db.execute("CREATE TABLE effects(id TEXT PRIMARY KEY, request TEXT, result TEXT)")
    # Separate durable transaction: destination commits but the source gets no ACK.
    with transaction(path) as db:
        require(owns(db, 1, b"source"), "invalid source lease")
        db.execute("INSERT INTO effects VALUES('reserve-1',?,?)", (request, secrets.token_hex(16)))
    return request


def owns(db, epoch, lease):
    return db.execute("SELECT epoch,owner FROM authority").fetchone() == (epoch, digest(lease))


def check_observation(db, request, claimed):
    row = db.execute("SELECT request,receipt FROM journal WHERE id='reserve-1'").fetchone()
    require(row == (request, claimed), "unwitnessed reservation observation")


def certify(db, boundary, head, now):
    epoch, owner, pin, witness = db.execute("SELECT * FROM authority").fetchone()
    require((epoch, owner, pin, witness) == (boundary["epoch"] + 1, None, head, boundary["witness"])
            and head is not None and witness is not None, "no trusted fenced head")
    require(boundary["issued"] <= now < boundary["expires"], "expired")
    require(boundary["cursor"] == 1 and boundary["objective"] == "confirm-reservation"
            and boundary["operation"] == "reserve-1", "unexpected task cursor")
    obj = db.execute("SELECT contents FROM objects WHERE hash=?", (boundary["memory"],)).fetchone()
    require(obj and digest(obj[0]) == boundary["memory"], "missing memory")
    request = digest(canonical([boundary["session"], boundary["operation"], digest(obj[0])]))
    require(request == boundary["request"], "wrong request")
    intent = db.execute("SELECT request,receipt FROM journal WHERE id=?", (boundary["operation"],)).fetchone()
    require(intent == (request, None), "missing or fabricated observation")
    effect = db.execute("SELECT result FROM effects WHERE id=? AND request=?",
                        (boundary["operation"], request)).fetchone()
    require(effect and effect[0], "unresolved reservation")
    return effect[0]


def activate(path, boundary, head, output, lease, *, expected_receipt=None):
    with transaction(path) as db:
        return activate_in_transaction(db, boundary, head, output, lease, expected_receipt)


def activate_in_transaction(db, boundary, head, output, lease, expected_receipt):
    require(hashlib.sha256(output).hexdigest() == OUTPUT, "continuation mismatch")
    if db.execute("SELECT owner FROM authority").fetchone()[0] is not None:
        return False
    receipt = certify(db, boundary, head, int(time.time()))
    if expected_receipt is not None:
        require(receipt == expected_receipt, "reservation changed before activation")
    db.execute("UPDATE journal SET receipt=? WHERE id='reserve-1'", (receipt,))
    db.execute("UPDATE authority SET owner=?", (digest(lease),))
    return True


def confirm(path, lease):
    with transaction(path) as db:
        if not owns(db, 2, lease):
            return "fenced"
        row = db.execute("SELECT j.request,j.receipt FROM journal j JOIN effects e ON "
                         "j.id=e.id AND j.request=e.request AND j.receipt=e.result "
                         "WHERE j.id='reserve-1'").fetchone()
        require(row is not None, "no reconciled receipt")
        inserted = db.execute("INSERT OR IGNORE INTO effects VALUES('confirm-1',?,?)", row).rowcount
        return "confirmed" if inserted else "duplicate"


def drill(path, codec, snapshot):
    def bridge(**fields):
        return json.loads(invoke([codec], canonical(fields)))

    session = secrets.token_hex(16)
    key = list(secrets.token_bytes(32))
    memory = canonical({"item": "A", "quantity": 1, "next": "confirm-reservation"})
    request = prepare(path, session, memory)
    with transaction(path) as db:
        check_observation(db, request, None)
    raw = runtime("source", snapshot)  # process exits; no source or KV available to targets
    require(hashlib.sha256(raw).hexdigest() == CURSOR, "unwitnessed input")
    witness = digest(canonical([session, CURSOR, request, "pending"]))
    now = int(time.time())
    boundary = dict(agent="reservation", session=session, generation=1, predecessor=None,
                    epoch=1, issued=now, expires=now+300, profile=digest(canonical(PROFILE)),
                    policy=digest(canonical(["greedy", OUTPUT, "one-writer"])), memory=digest(memory),
                    witness=witness, objective="confirm-reservation", cursor=1,
                    operation="reserve-1", request=request, input_count=1920, evaluated_count=1935)
    sealed = bridge(action="Seal", signing=list(secrets.token_bytes(32)), key=key,
                    seed=dict(boundary=boundary, tokens=list(struct.unpack("<1936I", raw))))
    del raw
    wire = bytes(sealed.pop("wire"))
    head = digest(wire)
    require(head == sealed["digest"], "publication mismatch")
    with transaction(path) as db:
        db.execute("INSERT INTO objects VALUES(?,?)", (head, wire))
        db.execute("UPDATE authority SET head=?,witness=?", (head, witness))
    # A subsequent candidate claims it saw a receipt. Never publish that cursor.
    with transaction(path) as db:
        try:
            check_observation(db, request, "forged")
        except ValueError:
            pass
        else:
            raise ValueError("fabricated receipt accepted")
    start = time.monotonic()
    with transaction(path) as db:
        require(db.execute("UPDATE authority SET epoch=2,owner=NULL WHERE epoch=1").rowcount == 1,
                "fence failed")
    with transaction(path) as db:
        require(not owns(db, 1, b"source"), "stale lease survived")
        receipt = certify(db, boundary, head, int(time.time()))
        packet = db.execute("SELECT contents FROM objects WHERE hash=?", (head,)).fetchone()[0]
    opened = bridge(action="Open", key=key, signer=sealed["signer"], digest=head,
                    session=session, generation=1, fenced_epoch=2, now=int(time.time()), wire=list(packet))
    require(opened["boundary"] == boundary, "unexpected execution boundary")
    history = struct.pack("<1936I", *opened["tokens"])
    require(hashlib.sha256(history).hexdigest() == CURSOR, "unexpected token cursor")
    ready = Barrier(2, timeout=120)

    def candidate(_):
        result = runtime("target", snapshot, history)
        ready.wait()
        lease = secrets.token_bytes(32)
        return activate(path, opened["boundary"], head, result, lease), lease

    with ThreadPoolExecutor(max_workers=2) as pool:
        results = list(pool.map(candidate, range(2)))
    require(sum(ok for ok, _ in results) == 1, "not a single winner")
    winner = next(lease for ok, lease in results if ok)
    loser = next(lease for ok, lease in results if not ok)
    require(confirm(path, b"source") == confirm(path, loser) == "fenced", "write escaped")
    require(confirm(path, winner) == "confirmed", "confirmation failed")
    elapsed = time.monotonic() - start
    require(confirm(path, winner) == "duplicate", "duplicate effect")
    with transaction(path) as db:
        require(db.execute("SELECT count(*) FROM effects").fetchone() == (2,), "effect count")
        require(db.execute("SELECT result FROM effects WHERE id='confirm-1'").fetchone() == (receipt,),
                "wrong confirmation")
    return dict(seed_bytes=len(wire), memory_bytes=len(memory), kv_transferred=0, cursor=1936,
                forged_observation_rejected=True, stale_lease_rejected=True,
                evaluated=1935, generated_per_target=112, continuation_sha256=OUTPUT,
                targets=2, writers=1, confirmations=1, reservations=1, seed_digest=head,
                fence_to_confirmation_s=elapsed, profile=boundary["profile"])


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp:
        print(json.dumps(drill(Path(tmp)/"gateway.db", Path(sys.argv[1]), Path(sys.argv[2])), indent=2))
