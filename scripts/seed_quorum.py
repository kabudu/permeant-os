"""Quorum adapter and local drill: immutable SQLite images committed by etcd revision CAS."""
import base64
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
from threading import Barrier
import time

from seed_drill import activate, confirm, owns, runtime, transaction
from seed_mlx import OUTPUT, require
from seed_offhost import fence, publish, restore


def encode(data):
    return base64.b64encode(data).decode()


class Unavailable(Exception):
    """An unknown write outcome is never permission to act."""


class Voter:
    def __init__(self, port, key, *, host="127.0.0.1", context=None):
        require(context is not None or host == "127.0.0.1", "remote voter needs TLS")
        self.host, self.context = host, context
        self.port = port
        self.key = encode(key)

    def post(self, method, body, timeout=2):
        if self.context is None:
            conn = http.client.HTTPConnection(self.host, self.port, timeout=timeout)
        else:
            conn = http.client.HTTPSConnection(self.host, self.port, timeout=timeout,
                                               context=self.context)
        try:
            conn.request("POST", "/v3/" + method, json.dumps(body),
                         {"Content-Type": "application/json"})
            response = conn.getresponse()
            data = json.loads(response.read())
            if response.status in (408, 500, 503, 504):
                raise Unavailable(data.get("message"))
            require(response.status == 200 and "error" not in data, f"{method}: {data}")
            return data
        except (OSError, http.client.HTTPException) as exc:
            raise Unavailable(str(exc)) from exc
        finally:
            conn.close()

    def read(self):
        rows = self.post("kv/range", {"key": self.key})["kvs"]
        require(len(rows) == 1 and rows[0]["key"] == self.key, "missing authority")
        return int(rows[0]["mod_revision"]), base64.b64decode(rows[0]["value"], validate=True)

    def commit(self, revision, image, timeout=2):
        request = {"compare": [{"key": self.key, "target": "MOD", "result": "EQUAL",
                                "mod_revision": str(revision)}],
                   "success": [{"request_put": {"key": self.key, "value": encode(image)}}]}
        response = self.post("kv/txn", request, timeout)
        require("header" in response, "missing transaction header")
        return response.get("succeeded") is True


@contextmanager
def staging(image, anchor):
    # Staged effects are rows only. Never dispatch an external action before CAS.
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        (root/"anchor").write_bytes(anchor)
        path = root/"authority.db"
        path.write_bytes(image)
        yield root, path


def evaluate(image, anchor, operation):
    with staging(image, anchor) as (_, path):
        result = operation(path)
        return result, path.read_bytes()


def elect(members, timeout=18):
    deadline = time.monotonic()+timeout
    while time.monotonic() < deadline:
        try:
            statuses = [v.post("maintenance/status", {}, 0.5) for v in members]
            leaders = {int(s.get("leader", 0)) for s in statuses}
            ids = [int(s["header"]["member_id"]) for s in statuses]
            require(len(set(ids)) == len(members), "duplicate voter")
            if len(leaders) == 1 and next(iter(leaders)) in ids:
                leader = members[ids.index(next(iter(leaders)))]
                leader.post("kv/range", {"key": leader.key}, 1)
                return leader
        except Unavailable:
            pass
        time.sleep(.1)
    raise TimeoutError("no majority leader")


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def url(number):
    return f"http://127.0.0.1:{number}"


class Cluster:
    """One disposable TCP forwarding process per advertised Raft peer endpoint."""
    def __init__(self, binary, root):
        self.binary, self.root = binary, root
        ports = [port() for _ in range(9)]
        require(len(set(ports)) == 9, "port collision")
        key = secrets.token_bytes(24)
        self.voters = [Voter(n, key) for n in ports[:3]]
        self.incoming, self.actual = ports[3:6], ports[6:]
        self.token = secrets.token_hex(16)
        self.links, self.processes = [], {}

    def start(self, voter):
        i = self.voters.index(voter)
        cluster = ",".join(f"m{k}={url(n)}" for k, n in enumerate(self.incoming))
        args = [self.binary, "--name", f"m{i}", "--data-dir", self.root/f"m{i}",
                "--initial-cluster", cluster, "--initial-cluster-token", self.token,
                "--initial-advertise-peer-urls", url(self.incoming[i]),
                "--listen-peer-urls", url(self.actual[i]), "--listen-client-urls", url(voter.port),
                "--advertise-client-urls", url(voter.port), "--enable-grpc-gateway=true",
                "--log-level", "error"]
        clean = {k: v for k, v in os.environ.items() if not k.startswith("ETCD_")}
        self.processes[voter] = subprocess.Popen(args, env=clean, stdout=subprocess.DEVNULL)

    def heal(self):
        for incoming, actual in zip(self.incoming, self.actual):
            p = subprocess.Popen([sys.executable, "-B", __file__, "link", str(incoming), str(actual)],
                                 stdout=subprocess.PIPE)
            self.links.append(p)
            require(p.stdout.readline() == b"ready\n", "peer link unavailable")

    def split(self):
        for p in self.links:
            p.kill()
            p.wait(timeout=5)
            p.stdout.close()
        self.links.clear()

    def kill(self, voter):
        p = self.processes[voter]
        p.kill()
        p.wait(timeout=5)

    def close(self):
        for voter in self.processes:
            self.kill(voter)
        self.split()

def link(incoming, actual):
    import asyncio

    async def pump(reader, writer):
        try:
            while data := await reader.read(65536):
                writer.write(data)
                await writer.drain()
        except OSError:
            pass
        finally:
            writer.close()

    async def forward(reader, writer):
        try:
            src, dst = await asyncio.open_connection("127.0.0.1", actual)
        except OSError:
            writer.close()
            return
        await asyncio.gather(pump(reader, dst), pump(src, writer))

    async def serve():
        async with await asyncio.start_server(forward, "127.0.0.1", incoming) as server:
            print("ready", flush=True)
            await server.serve_forever()

    asyncio.run(serve())


def trial(cluster, codec, snapshot):
    from io import BytesIO
    import struct
    leader = elect(cluster.voters)
    members = [v for v in cluster.voters if v != leader]
    raw = runtime("source", snapshot)
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)/"vault"
        pins = publish(root, codec, BytesIO(raw))
        anchor = (root/"anchor").read_bytes()
        require(leader.commit(0, (root/"authority.db").read_bytes()), "duplicate session")
    del raw
    start = time.monotonic()
    revision, image = leader.read()
    _, staged = evaluate(image, anchor, fence)
    require(leader.commit(revision, staged), "fence lost")
    rev, fenced = leader.read()
    with staging(fenced, anchor) as (root, _):
        b, actual, ids, sizes, receipt = restore(root, codec)
    require(pins == actual, "wrong chain")
    verified = time.monotonic()
    cursor = struct.pack("<1936I", *ids)
    with ThreadPoolExecutor(2) as pool:
        outputs = list(pool.map(lambda _: runtime("target", snapshot, cursor), members))
    require(all(hashlib.sha256(out).hexdigest() == OUTPUT for out in outputs), "output mismatch")
    generated = time.monotonic()
    leases = [secrets.token_bytes(32) for _ in members]

    def proposal(index):
        accepted, candidate = evaluate(fenced, anchor, lambda path: activate(
            path, b, pins[-1], outputs[index], leases[index], expected_receipt=receipt))
        require(accepted, "invalid activation proposal")
        return candidate

    proposals = [proposal(i) for i in range(2)]
    cluster.split()
    isolated = time.monotonic()
    def probe():
        errors = []
        for i, voter in enumerate([leader, *members]):
            try:
                voter.commit(rev, proposals[i % 2], timeout=.6)
            except Unavailable as exc:
                errors.append(str(exc))
            else:
                raise ValueError("isolated voter returned a commit decision")
        return errors

    early = probe()
    while time.monotonic()-isolated < 6:
        time.sleep(.1)
    for v in cluster.voters:
        status = v.post("maintenance/status", {})
        require(not int(status.get("leader", 0)), "voter still sees a leader")
    late = probe()
    cluster.kill(leader)
    healed = time.monotonic()
    cluster.heal()
    new = elect(members)
    require(new.read() == (rev, fenced), "uncertain proposal changed fenced state")
    elected = time.monotonic()
    gate = Barrier(2, timeout=5)

    def race(i):
        gate.wait()
        return members[i].commit(rev, proposals[i])

    with ThreadPoolExecutor(2) as pool:
        granted = list(pool.map(race, range(2)))
    require(sum(granted) == 1, "expected exactly one grant")
    winner = granted.index(True)
    loser = 1-winner
    current, owned = new.read()
    require(owned == proposals[winner], "wrong winning state")
    with staging(owned, anchor) as (_, path):
        require(confirm(path, leases[loser]) == confirm(path, b"source") == "fenced",
                "non-owner write")
        require(confirm(path, leases[winner]) == "confirmed", "confirmation failed")
        confirmed = path.read_bytes()
    require(new.commit(current, confirmed), "confirmation conflict")
    completed = time.monotonic()
    cluster.start(leader)
    elect(cluster.voters)
    require(not leader.commit(rev, proposals[loser]) and not leader.commit(current, confirmed),
            "stale replay accepted")
    observations = [v.read() for v in cluster.voters]
    require(len(set(observations)) == 1 and observations[0][1] == confirmed, "inconsistent reads")
    with staging(confirmed, anchor) as (_, path):
        require(confirm(path, leases[winner]) == "duplicate", "duplicate confirmation")
        with transaction(path) as db:
            require(owns(db, 2, leases[winner]), "wrong owner")
            require(db.execute("SELECT id,request,result FROM effects ORDER BY id").fetchall()
                    == [(k, b["request"], receipt) for k in ("confirm-1", "reserve-1")],
                    "wrong effects")
    return dict(seed_pins=pins, seed_sizes=sizes, kv_bytes=0, cursor_bytes=len(cursor),
                output_sha256=OUTPUT, exact_new_tokens=112, winner="ab"[winner],
                authorised_writers=sum(granted), reservations=1, confirmations=1,
                unavailable_attempts=len(early)+len(late), early=early, late=late,
                old_leader_rejoined=True, stale_cas_rejected=True,
                source_fenced=True, loser_fenced=True, duplicate_rejected=True,
                image_bytes=len(confirmed), fence_to_verified_s=verified-start,
                verified_to_cold_replays_s=generated-verified, split_s=healed-isolated,
                heal_to_elected_read_s=elected-healed, elected_to_confirm_s=completed-elected,
                fence_to_confirmation_s=completed-start, rejoin_checks_s=time.monotonic()-completed)


if __name__ == "__main__":
    os.umask(0o077)
    if sys.argv[1] == "link":
        link(int(sys.argv[2]), int(sys.argv[3]))
    else:
        binary, codec, snapshot = sys.argv[1:]
        with tempfile.TemporaryDirectory() as directory:
            cluster = Cluster(binary, Path(directory))
            try:
                cluster.heal()
                for member in cluster.voters:
                    cluster.start(member)
                report = trial(cluster, codec, snapshot)
            finally:
                cluster.close()
        print(json.dumps(report, indent=2))
