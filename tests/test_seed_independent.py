from pathlib import Path
import sys
from types import SimpleNamespace

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import seed_independent as seed
import seed_independent_controller as controller


@pytest.mark.parametrize("fault", ["missing", "duplicate", "corrupt", "revision", "mixed", None])
def test_two_distinct_bound_shares_required(fault):
    a, b = seed.split(b"secret", b"ledger", 42)
    if fault is None:
        assert seed.combine(a, b) == seed.combine(b, a) == b"secret"
        return
    if fault == "missing":
        b["part"] = ""
    elif fault == "duplicate":
        b = a
    elif fault == "corrupt":
        b["part"] = seed.xor(bytes.fromhex(b["part"]), bytes([1])*6).hex()
    elif fault == "revision":
        b["revision"] += 1
    else:
        _, b = seed.split(b"other!", b"ledger", 42)
    with pytest.raises(ValueError):
        seed.combine(a, b)


@pytest.mark.parametrize("state", ["running", "shutting-down", "stopped", "None", "terminated"])
def test_termination_gate(tmp_path, monkeypatch, state):
    data = dict(region="us-east-1", instance_id="fixture", pem_file=str(tmp_path/"key"))
    monkeypatch.setattr(controller, "run", lambda *a, **kw: SimpleNamespace(stdout=state))
    with pytest.raises(ValueError):
        controller.check_loss(data)
    data["cleanup_verified_at"] = "checked"
    if state == "terminated":
        assert controller.check_loss(data)
    else:
        with pytest.raises(ValueError):
            controller.check_loss(data)


@pytest.mark.parametrize("fault", [None, "revision", "history", "key", "changed", "owner"])
def test_resume_only_accepts_exact_unowned_fence(tmp_path, fault):
    import base64
    from seed_drill import prepare, transaction
    path = tmp_path/"ledger"
    prepare(path, "test", b"item")
    original = path.read_bytes()
    piece = dict(revision=2, image_sha256=seed.sha(original))
    row = dict(mod_revision=2, key="key", value=base64.b64encode(original))
    local = SimpleNamespace(key="key", post=lambda *args: {"kvs": [row]})
    seed.fence(path)
    revision = 3
    if fault == "revision":
        revision += 1
    if fault == "history":
        row["mod_revision"] = 1
    if fault == "key":
        row["key"] = "other"
    if fault == "changed":
        row["value"] = base64.b64encode(original+b"changed")
    if fault == "owner":
        with transaction(path) as db:
            db.execute("UPDATE authority SET owner='other'")
    if fault:
        with pytest.raises(ValueError):
            seed.resume_publication(local, piece, revision, path.read_bytes())
    else:
        assert seed.resume_publication(local, piece, revision, path.read_bytes()) == (2, original)
