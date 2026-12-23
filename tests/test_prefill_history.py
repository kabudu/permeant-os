import io
import runpy
import subprocess
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[1]
REPLAY = runpy.run_path(str(ROOT / "scripts/replay-prefill.py"))


@pytest.mark.parametrize("size", [7679, 7680, 7681])
def test_replay_rejects_wrong_length_or_wrong_history(size):
    with pytest.raises(ValueError, match="pinned"):
        REPLAY["read_prefill"](io.BytesIO(bytes(size)))


@pytest.mark.parametrize("fmt", ["PKC1", "PKC2"])
def test_extractor_never_substitutes_another_format(tmp_path, fmt):
    fixture = tmp_path / "frame"
    fixture.write_bytes(fmt.encode() + bytes(24))
    for requested in ("PKC1", "PKC2"):
        result = subprocess.run(
            [sys.executable, "-B", str(ROOT / "adapters/mlx_extractor.py")],
            env={"PERMEANT_EXTRACTOR_FIXTURE": str(fixture)},
            input=b'{"tensor_format":"' + requested.encode() + b'"}',
            capture_output=True, timeout=10,
        )
        assert (result.returncode == 0) == (requested == fmt)
        assert result.stdout == (fixture.read_bytes() if requested == fmt else b"")
