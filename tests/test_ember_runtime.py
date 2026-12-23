"""Offline MLX provisioning checks; no model, accelerator or network required."""
import hashlib
import sys
import zipfile
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import seed_mlx as worker


@pytest.mark.parametrize("compact", [False, True])
def test_provision_only_verified_package_bytes(tmp_path, compact):
    site = tmp_path / "site"
    site.mkdir()
    (site / "sample.py").write_bytes(b"VALUE = 1")
    (site / "ignored.pth").write_bytes(b"import sample")
    bundle = tmp_path / "runtime.zip"
    worker.pack_runtime(site, bundle, compact=compact)
    pin = hashlib.sha256(bundle.read_bytes()).hexdigest()
    dest = tmp_path / "dest"
    dest.mkdir()
    with pytest.raises(ValueError, match="digest"):
        worker.provision(bundle, "0" * 64, dest)
    assert not list(dest.iterdir())
    worker.provision(bundle, pin, dest)
    assert (dest / "sample.py").read_bytes() == b"VALUE = 1"
    assert not (dest / "ignored.pth").exists()
    with pytest.raises(ValueError, match="not empty"):
        worker.provision(bundle, pin, dest)


def test_compressed_size_does_not_bypass_extraction_limit(tmp_path, monkeypatch):
    monkeypatch.setattr(worker, "MAX_BUNDLE", 1024)
    bundle = tmp_path / "compressed.zip"
    with zipfile.ZipFile(bundle, "x", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr("large", bytes(4096))
    root = tmp_path / "runtime"
    root.mkdir()
    with pytest.raises(ValueError, match="oversized"):
        worker.provision(bundle, hashlib.sha256(bundle.read_bytes()).hexdigest(), root)
    assert not list(root.iterdir())


def test_parallel_replay_returns_bridge_and_tail_with_verified_cursor(monkeypatch):
    import struct
    def simulate(model, source, sink):
        assert struct.unpack("<5I", source.read()) == (1, 1, 77, 2, 1)
        sink.write(struct.pack("<6I", 2, 1, 99, 3, 1, 7))
    monkeypatch.setattr(worker, "session", simulate)
    assert worker.handoff(dict(history=[77], bridge_count=1, count=1), None) == (99, 7)


def test_divergent_bridge_rejected(monkeypatch):
    import struct
    def divergent(snapshot, source, sink):
        sink.write(struct.pack("<6I", 2, 1, 99, 3, 1, 7))
    monkeypatch.setattr(worker, "session", divergent)
    with pytest.raises(ValueError, match="disagrees"):
        worker.handoff(dict(history=[1], bridge=[2], count=1), None)


@pytest.mark.parametrize("name", ["../escape", "/escape", "a/../escape", r"a\escape"])
def test_unsafe_member_refused_even_with_matching_pin(tmp_path, name):
    bundle = tmp_path / "runtime.zip"
    with zipfile.ZipFile(bundle, "x") as archive:
        archive.writestr(name, b"data")
    dest = tmp_path / "dest"
    dest.mkdir()
    with pytest.raises(ValueError, match="member"):
        worker.provision(bundle, hashlib.sha256(bundle.read_bytes()).hexdigest(), dest)
    assert not (tmp_path / "escape").exists()
    assert not list(dest.iterdir())
