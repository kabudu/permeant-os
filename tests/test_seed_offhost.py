import io
import json
import os
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier
import time
from pathlib import Path
import sys
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import seed_offhost as s
import seed_cross as cross
import seed_independent as independent
import seed_vllm as worker
from seed_vllm import first_token_s


def test_standby_refuses_visible_vault(tmp_path, monkeypatch):
    monkeypatch.chdir(tmp_path)
    (tmp_path / "private").mkdir()
    monkeypatch.setattr(worker.socket, "if_nameindex", lambda: [(1, "lo")])
    with pytest.raises(ValueError, match="authority directory"):
        worker.serve(None, Path("standby.sock"))


@pytest.mark.parametrize("cached", [0, 1])
def test_standby_consumes_one_cursor_without_prefix_reuse(tmp_path, monkeypatch, cached):
    monkeypatch.chdir(tmp_path)
    endpoint = Path("standby.sock")
    monkeypatch.setattr(worker.socket, "if_nameindex", lambda: [(1, "lo")])
    monkeypatch.setattr(worker, "CURSOR", worker.hashlib.sha256(bytes(7744)).hexdigest())
    real_listdir = worker.os.listdir

    def listdir(path="."):
        if path == "private":
            raise PermissionError()
        return real_listdir(path)

    monkeypatch.setattr(worker.os, "listdir", listdir)
    monkeypatch.setattr(worker, "load_engine", lambda _: ("loaded", 42))
    calls = []

    def generate(engine, ids):
        calls.append((engine, len(ids)))
        return bytes(512), dict(cached_tokens=cached, device="Tesla T4", vllm="0.23.0")

    monkeypatch.setattr(worker, "generate", generate)
    with ThreadPoolExecutor(1) as pool:
        job = pool.submit(worker.serve, None, endpoint, ready_timeout=5)
        for _ in range(200):
            if endpoint.is_socket() or job.done():
                break
            time.sleep(.01)
        assert not calls
        with pytest.raises(ValueError, match="unverified"):
            worker.request_standby(endpoint, [1]*1936)
        if cached:
            with pytest.raises(ValueError, match="profile"):
                worker.request_standby(endpoint, [0]*1936)
        else:
            data, metrics = worker.request_standby(endpoint, [0]*1936)
            assert data == bytes(512) and metrics["prewarm_s"] == 42
        job.result(timeout=5)
    assert not endpoint.exists() and calls == [("loaded", 1936)]


def test_first_token_must_be_inside_generation():
    metrics = SimpleNamespace(arrival_time=100.25, first_token_latency=0.125)
    assert first_token_s(metrics, 100, 1) == 0.375
    for invalid in (None, SimpleNamespace(is_corrupted=True),
                    SimpleNamespace(arrival_time=99, first_token_latency=1.5),
                    SimpleNamespace(arrival_time=100, first_token_latency=float("nan")),
                    SimpleNamespace(arrival_time=100, first_token_latency=2)):
        with pytest.raises(ValueError):
            first_token_s(invalid, 100, 1)


@pytest.fixture
def published(tmp_path, monkeypatch):
    data = bytes(7744)
    monkeypatch.setattr(s, "PREFILL", s.hashlib.sha256(data[:7680]).hexdigest())
    monkeypatch.setattr(s, "CURSOR", s.hashlib.sha256(data).hexdigest())

    # Simulate the codec only; the Rust suite covers signature and encryption.
    def bridge(codec, action, **fields):
        if action == "Seal":
            wire = s.canonical(fields["seed"])
            return dict(wire=list(wire), digest=s.digest(wire), signer=[0]*32)
        assert action == "Replay"
        for record in fields["pair"]["records"]:
            wire = bytes(record["wire"])
            s.require(s.digest(wire) == record["pin"], "bad pin")
            seed = json.loads(wire)
            s.require(seed["boundary"] == record["expected"], "bad boundary")
        return seed["tokens"]

    if codec := os.environ.get("PERMEANT_TEST_SEED_CODEC"):
        native = s.bridge
        monkeypatch.setattr(s, "bridge", lambda _, **fields: native(codec, **fields))
    else:
        monkeypatch.setattr(s, "bridge", bridge)
    root = tmp_path / "vault"
    pins = s.publish(root, None, io.BytesIO(data))
    path = root / "authority.db"
    s.fence(path)
    return root, path, pins


@pytest.mark.parametrize("fault", [
    "DELETE FROM history WHERE generation=2",
    "DELETE FROM objects WHERE hash=(SELECT pin FROM history WHERE generation=1)",
    "UPDATE history SET issued=issued-1",
    "UPDATE authority SET head=(SELECT pin FROM history WHERE generation=1)",
    "UPDATE effects SET result='forged'",
    "DELETE FROM effects",
    "UPDATE authority SET witness=NULL",
])
def test_damaged_history_stays_fenced(published, fault):
    root, path, _ = published
    with s.transaction(path) as db:
        db.execute(fault)
    with pytest.raises(ValueError):
        s.restore(root, None)
    with s.transaction(path) as db:
        assert db.execute("SELECT epoch,owner FROM authority").fetchone() == (2, None)
        assert not db.execute("SELECT * FROM effects WHERE id='confirm-1'").fetchall()


def test_no_private_replay_before_source_fence(published, monkeypatch):
    root, path, _ = published
    with s.transaction(path) as db:
        db.execute("UPDATE authority SET epoch=1, owner=?", (b"source",))
    monkeypatch.setattr(s, "bridge", lambda *a, **kw: pytest.fail("premature decryption"))
    with pytest.raises(ValueError, match="no trusted fenced head"):
        s.restore(root, None)


def test_reconcile_again_at_activation(published, monkeypatch):
    root, path, pins = published
    boundary, actual, ids, _, receipt = s.restore(root, None)
    assert actual == pins and len(ids) == 1936 and boundary["predecessor"] == pins[0]
    with s.transaction(path) as db:
        db.execute("UPDATE effects SET result='forged'")
    monkeypatch.setattr("seed_drill.OUTPUT", s.hashlib.sha256(b"ok").hexdigest())
    with pytest.raises(ValueError, match="changed"):
        s.activate(path, boundary, pins[1], b"ok", b"target", expected_receipt=receipt)
    assert s.confirm(path, b"target") == "fenced"
    with pytest.raises(ValueError):
        s.fence(path)


@pytest.mark.parametrize("fault", [None, "same_worker", "corruption", "reuse", "missing"])
def test_two_claimants_share_one_durable_lease(published, monkeypatch, fault):
    root, path, pins = published
    b, _, ids, _, receipt = s.restore(root, None)
    both = Barrier(2, timeout=5)
    output = bytes(512)
    expected = s.hashlib.sha256(output).hexdigest()
    monkeypatch.setattr(s, "OUTPUT", expected)
    monkeypatch.setattr("seed_drill.OUTPUT", expected)

    def reply(endpoint, history):
        assert history == ids
        second = endpoint.name == "standby-b.sock"
        both.wait()
        if second and fault == "missing":
            raise ConnectionError("worker disconnected")
        data = b"invalid" if second and fault == "corruption" else output
        return data, dict(first_token_monotonic=time.monotonic(), vault_inaccessible=True,
                          cached_tokens=int(second and fault == "reuse"),
                          peer_pid=2 if second and fault != "same_worker" else 1)

    monkeypatch.setattr(worker, "request_standby", reply)
    args = (path, b, pins[-1], ids, receipt, time.monotonic())
    if fault:
        with pytest.raises((ValueError, ConnectionError)):
            s.compete(*args)
        with s.transaction(path) as db:
            assert db.execute("SELECT epoch,owner FROM authority").fetchone() == (2, None)
            assert db.execute("SELECT id FROM effects").fetchall() == [("reserve-1",)]
    else:
        lease, elapsed, report = s.compete(*args)
        assert report["authorised_writers"] == 1
        assert report["replicas"][report["winner"]]["write"] == "confirmed"
        assert sorted(r["write"] for r in report["replicas"].values()) == ["confirmed", "fenced"]
        assert 0 < report["fence_to_first_token_s"] < elapsed
        assert s.confirm(path, lease) == "duplicate"
        with s.transaction(path) as db:
            assert s.owns(db, 2, lease)
            assert db.execute("SELECT count(*) FROM effects").fetchone() == (2,)


def test_cross_host_crashes_and_replay(published, monkeypatch, tmp_path):
    root, path, pins = published
    b, _, _, _, receipt = s.restore(root, None)
    output = bytes(512)
    expected = s.hashlib.sha256(output).hexdigest()
    monkeypatch.setattr("seed_drill.OUTPUT", expected)
    monkeypatch.chdir(tmp_path)
    (tmp_path / "private").mkdir()
    (tmp_path / "private/vault").symlink_to(root)
    # Run the real process-death paths, substituting only the fixture digest.
    driver = tmp_path / "driver.py"
    driver.write_text(f"import sys,runpy\nsys.path.insert(0,{str(Path(cross.__file__).parent)!r})\n"
                      f"import seed_drill\nseed_drill.OUTPUT={expected!r}\n"
                      "runpy.run_module('seed_cross',run_name='__main__')\n")
    monkeypatch.setattr(cross, "__file__", str(driver))
    args = b, pins[-1], receipt, dict(a=output, b=output), dict(a=b"a", b=b"b")
    assert not cross.crash("rollback", *args)
    cross.untouched(path)
    winner = json.loads(cross.crash("lost-ack", *args))["winner"]
    cross.reconcile(path, *args, winner)
    with pytest.raises(ValueError, match="wrong owner"):
        cross.reconcile(path, *args, "a" if winner == "b" else "b")


def test_cross_host_timing_bounds_and_fidelity(monkeypatch):
    output = bytes(512)
    monkeypatch.setattr(cross, "OUTPUT", s.hashlib.sha256(output).hexdigest())
    reply = dict(output=output.hex(), metrics=dict(device="Tesla T4", vllm="0.23.0",
                 cached_tokens=0, vault_inaccessible=True, first_s=1, duration_s=3))
    _, metrics = cross.validate(reply, 2, 6)
    assert (metrics["first_lower_s"], metrics["first_upper_s"]) == (3, 4)
    with pytest.raises(ValueError, match="timing"):
        cross.validate(reply, 2, 4)
    with pytest.raises(ValueError, match="continuation"):
        cross.validate(dict(reply, output="00"), 2, 6)


def test_independent_contenders_use_separate_leases(published, monkeypatch, tmp_path):
    import socket
    import threading
    root, path, pins = published
    with s.transaction(path) as db:
        db.execute("UPDATE authority SET epoch=1,owner=?", (s.digest(b"source"),))
    image = path.read_bytes()
    pieces = independent.split((root/"anchor").read_bytes(), image, 1)
    revision = [1, image]
    lock = threading.Lock()
    thread = threading.local()

    class Store:
        def read(self):
            with lock:
                return tuple(revision)

        def commit(self, rev, proposed):
            with lock:
                if rev != revision[0]:
                    return False
                revision[:] = [rev+1, proposed]
                return True

    def decode(raw):
        time.sleep(.01)
        return dict(output=bytes(512).hex(), metrics=dict(device="Tesla T4", vllm="0.23.0",
                    cached_tokens=0, vault_inaccessible=True, first_s=.001, duration_s=.005))

    monkeypatch.setattr(independent, "voters", lambda _: [Store(), Store()])
    monkeypatch.setattr(independent, "elect", lambda voters: voters[0])
    monkeypatch.setattr(independent, "VAULT", tmp_path/"missing")
    monkeypatch.setattr(independent, "SHARE", SimpleNamespace(read_bytes=lambda: thread.part))
    monkeypatch.setattr(independent, "decode", decode)
    monkeypatch.setattr(cross, "OUTPUT", independent.sha(bytes(512)))
    monkeypatch.setattr("seed_drill.OUTPUT", cross.OUTPUT)
    sockets = socket.socketpair()

    def run(i):
        thread.part = json.dumps(pieces[i]).encode()
        with sockets[i] as conn:
            conn.settimeout(5)
            return independent.recover("ab"[i], ["a", "b"], conn)

    with ThreadPoolExecutor(2) as pool:
        a, b = pool.map(run, [0, 1])
    assert a["pins"] == b["pins"] == pins and revision[0] == 4
    assert a["granted"] != b["granted"]
    assert {a["retry"], b["retry"]} == {"duplicate", "fenced"}


@pytest.mark.parametrize("outcome", [TimeoutError, ConnectionRefusedError, None])
def test_partition_restores_exact_rule_and_requires_timeout(monkeypatch, outcome):
    from contextlib import nullcontext

    address = "192.0.2.7"
    commands = []
    monkeypatch.setattr(cross.subprocess, "run", lambda cmd, **kwargs: commands.append(cmd))

    def connect(endpoint, timeout):
        assert endpoint == (address, cross.PORT)
        if outcome:
            raise outcome()
        return nullcontext()

    monkeypatch.setattr(cross.socket, "create_connection", connect)
    if outcome is TimeoutError:
        cross.partition(address)
    else:
        with pytest.raises(outcome or ValueError):
            cross.partition(address)
    insert, delete = commands
    assert insert[5] == "-I" and delete[5] == "-D"
    assert insert[6:] == delete[6:] == [
        "OUTPUT", "-p", "tcp", "-d", address, "--dport", str(cross.PORT), "-j", "DROP"]
