import sys
import time
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import seed_drill as drill


@pytest.mark.parametrize("fault", [
    "DELETE FROM effects",
    "DELETE FROM objects",
    "UPDATE objects SET contents=x'00'",
    "UPDATE journal SET receipt='forged'",
    "UPDATE authority SET witness=NULL",
    "UPDATE authority SET head='replaced'",
    "UPDATE authority SET epoch=3",
    "UPDATE effects SET request='different'",
    None,
])
def test_seed_activation_gates(tmp_path, monkeypatch, fault):
    path = tmp_path / "gateway"
    request = drill.prepare(path, "session", b"memory")
    boundary = dict(session="session", memory=drill.digest(b"memory"), request=request,
                    cursor=1, objective="confirm-reservation", operation="reserve-1",
                    witness="witness", issued=1, expires=int(time.time()) + 30, epoch=1)
    with drill.transaction(path) as db:
        with pytest.raises(ValueError):
            drill.check_observation(db, request, "forged")
        db.execute("UPDATE authority SET owner=NULL, epoch=2, head='trusted', witness='witness'")
        if fault:
            db.execute(fault)
    monkeypatch.setattr(drill, "OUTPUT", drill.hashlib.sha256(b"valid").hexdigest())
    with pytest.raises(ValueError):
        drill.activate(path, boundary, "trusted", b"wrong", b"target")
    if fault:
        with pytest.raises(ValueError):
            drill.activate(path, boundary, "trusted", b"valid", b"target")
        with drill.transaction(path) as db:
            assert db.execute("SELECT owner FROM authority").fetchone() == (None,)
        assert drill.confirm(path, b"target") == "fenced"
    else:
        assert drill.activate(path, boundary, "trusted", b"valid", b"target")
        assert not drill.activate(path, boundary, "trusted", b"valid", b"competitor")
        assert drill.confirm(path, b"competitor") == "fenced"
        assert drill.confirm(path, b"target") == "confirmed"
        assert drill.confirm(path, b"target") == "duplicate"
    assert drill.confirm(path, b"source") == "fenced"
