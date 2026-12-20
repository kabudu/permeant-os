import io
import json
from concurrent.futures import ThreadPoolExecutor
from threading import Barrier
import time
from pathlib import Path
import sys
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import seed_offhost as s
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
        wire = bytes(fields["wire"])
        s.require(s.digest(wire) == fields["digest"], "bad pin")
        return json.loads(wire)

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
