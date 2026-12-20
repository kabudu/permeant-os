import io
import json
from pathlib import Path
import sys
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import seed_offhost as s
from seed_vllm import first_token_s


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
