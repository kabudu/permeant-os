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
