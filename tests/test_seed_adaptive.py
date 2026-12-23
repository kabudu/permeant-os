"""Exercises the actual LP01 optimiser with bounded synthetic native F16 data."""
import os
from pathlib import Path
import subprocess
import sys

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import seed_adaptive as adaptive


@pytest.mark.skipif(not os.getenv("PERMEANT_TEST_SEED_ADAPTIVE"), reason="build seed_adaptive")
def test_roundtrip_and_refuse_substitution(tmp_path, monkeypatch):
    monkeypatch.setattr(adaptive, "HELPER", os.environ["PERMEANT_TEST_SEED_ADAPTIVE"])
    raw = b"".join(bytes([stream, row]) * 128 for stream in range(48) for row in range(128))
    info = adaptive.pack(tmp_path, "delta", raw, 128, ["test-profile"])
    assert adaptive.unpack(tmp_path, "delta", info) == raw
    def window(start, end, pin=info["pin"]):
        return adaptive.helper("window", tmp_path/"delta", info["identity"], "128",
                               pin, str(start), str(end))

    assert window(17, 49) == b"".join(
        raw[(i*128+17)*256:(i*128+49)*256] for i in range(48))
    for args in ((1, 1), (0, 129), (0, 1, "0"*64)):
        with pytest.raises(subprocess.CalledProcessError):
            window(*args)
    for change in (dict(identity="0"*64), dict(pin="0"*64), dict(rows=1920)):
        with pytest.raises(subprocess.CalledProcessError):
            adaptive.unpack(tmp_path, "delta", dict(info, **change))
    path = tmp_path / "delta/chosen.lp01"
    with path.open("r+b") as file:
        file.seek(-1, 2)
        value = file.read(1)[0]
        file.seek(-1, 2)
        file.write(bytes([value ^ 1]))
    with pytest.raises(subprocess.CalledProcessError):
        adaptive.unpack(tmp_path, "delta", info)
    with pytest.raises(subprocess.CalledProcessError) as corrupted:
        window(127, 128)
    assert not corrupted.value.stdout
