"""Native witness and real SQLite gateway; only inference is substituted."""
import hashlib
import io
import os
from pathlib import Path
import struct
import sys
import time

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import seed_drill
import seed_live as live

NATIVE = os.environ.get("PERMEANT_TEST_SEED_LIVE")
pytestmark = pytest.mark.skipif(not NATIVE, reason="build the seed_live Rust example")


@pytest.mark.parametrize("fault", ["last", "early", "wrong-output"])
def test_native_witness_and_gateway(tmp_path, monkeypatch, fault):
    clean = struct.pack("<1937I", *range(1937))
    for key, length in [("PREFILL", 7680), ("CURSOR", 7744), ("NEXT", 7748)]:
        monkeypatch.setattr(live, key, hashlib.sha256(clean[:length]).hexdigest())
    output = struct.pack("<128I", *range(1920, 2048))
    for module in (live, seed_drill):
        monkeypatch.setattr(module, "OUTPUT", hashlib.sha256(output).hexdigest())
    root = tmp_path / "vault"
    pins = []

    def standby(_, ids):
        assert ids == list(range(1936))
        assert seed_drill.confirm(root / "authority.db", b"source") == "fenced"
        return (b"bad" if fault == "wrong-output" else output,
                dict(first_token_monotonic=time.monotonic()))

    monkeypatch.setattr(live, "request_standby", standby)
    raw = bytearray(clean)
    raw[0 if fault == "early" else -1] ^= 1
    args = root, NATIVE, io.BytesIO(raw), pins.append
    if fault == "last":
        report = live.recover(*args)
        assert report["seed_pins"] == pins and len(pins) == 2
        assert report["alert_to_fence_s"] <= report["alert_to_first_token_s"]
        assert report["alert_to_validated_output_s"] <= report["alert_to_confirmation_s"]
    else:
        with pytest.raises(ValueError, match="unexpected divergence|wrong continuation"):
            live.recover(*args)
        with seed_drill.transaction(root / "authority.db") as db:
            assert db.execute("SELECT epoch,owner FROM authority").fetchone() == (2, None)
            assert db.execute("SELECT id FROM effects").fetchall() == [("reserve-1",)]
    assert not (root / "seeds/3.pas1").exists()
