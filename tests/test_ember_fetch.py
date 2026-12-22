"""Loopback-only mirror tests. Real MLX runs are opt-in."""
import hashlib
import http.client
import io
import json
import os
import random
import shutil
import ssl
import struct
import subprocess
import sys
import threading
import time
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import seed_mlx as worker


@pytest.mark.parametrize("model", [False, True])
def test_compact_blocks_preserve_bytes_and_reject_bad_frames(tmp_path, monkeypatch, model):
    raw = bytes(range(256)) * 4
    monkeypatch.setattr(worker, "MODEL_BYTES", len(raw))
    monkeypatch.setattr(worker, "PREFIX_BYTES", 320)
    monkeypatch.setattr(worker, "BLOCK", 256)
    source, packed = tmp_path / "source", tmp_path / "compact"
    source.write_bytes(raw)
    assert worker.pack_compact(source, packed, model) == hashlib.sha256(raw).hexdigest()
    data = packed.read_bytes()
    blocks = list(worker.compact_blocks(io.BytesIO(data), len(data), model))
    assert b"".join(blocks) == raw
    if model:
        assert len(blocks[0]) + len(blocks[1]) == worker.PREFIX_BYTES
    for malformed in (data[:-1], data + b"extra", b"?" + data[1:],
                      data[:9] + b"\xff" * 4 + data[13:]):
        with pytest.raises(ValueError):
            list(worker.compact_blocks(io.BytesIO(malformed), len(malformed), model))


def test_compact_rejects_excess_output():
    payload = zlib.compress(b"x" * 1000)
    data = struct.pack("<4sBII", b"ECB1", 0, 5, len(payload)) + payload
    with pytest.raises(ValueError, match="invalid compressed block"):
        list(worker.compact_blocks(io.BytesIO(data), len(data), False))


@pytest.fixture
def mirror(tmp_path):
    if not shutil.which("openssl"):
        pytest.skip("openssl needed for ephemeral TLS certificate")
    cert, key = tmp_path / "cert.pem", tmp_path / "key.pem"
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                    "-keyout", key, "-out", cert, "-days", "1", "-subj", "/CN=localhost",
                    "-addext", "subjectAltName=IP:127.0.0.1"], check=True,
                   stderr=subprocess.PIPE)
    files = {}
    requests = []

    class Handler(BaseHTTPRequestHandler):
        def do_GET(self):
            requests.append(self.path)
            path, status, length = files[self.path]
            self.send_response(status)
            self.send_header("Content-Length", str(length or path.stat().st_size))
            if status == 302:
                self.send_header("Location", "/repo/other")
            self.end_headers()
            with path.open("rb") as source:
                rate = int(os.environ.get("EMBER_MBIT", "0")) * 125000
                if not rate:
                    shutil.copyfileobj(source, self.wfile)
                    return
                start = time.monotonic()
                while data := source.read(256 * 1024):
                    delay = start + source.tell() / rate - time.monotonic()
                    if delay > 0:
                        time.sleep(delay)
                    self.wfile.write(data)

    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(cert, key)
    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        server.socket = context.wrap_socket(server.socket, server_side=True)
        thread = threading.Thread(target=server.serve_forever, args=(0.02,))
        thread.start()
        try:
            yield f"https://127.0.0.1:{server.server_port}/repo", cert, files, requests
        finally:
            server.shutdown()
            thread.join()


@pytest.mark.parametrize("origin", ["http://mirror", "https://user@host", "https://host/../a",
                                    "https://host?a", "https://host#x", "https://host/%2f"])
def test_invalid_origin(tmp_path, origin):
    with pytest.raises(ValueError):
        worker.fetch(origin, "0" * 64, tmp_path)


@pytest.mark.parametrize("case", ["ok", "tls", "redirect", "large", "short", "runtime", "model"])
def test_mirror(tmp_path, mirror, monkeypatch, case):
    origin, ca, files, requests = mirror
    path = tmp_path / "file"
    path.write_bytes(b"expected")
    pin = hashlib.sha256(path.read_bytes()).hexdigest()
    size = {"large": worker.MAX_BUNDLE + 1, "short": 9}.get(case)
    files[f"/repo/{worker.REVISION}/model.safetensors"] = (path, 200, None)
    files["/repo/runtime.zip"] = (path, 302 if case == "redirect" else 200, size)
    monkeypatch.setattr(worker, "FILES", {"model.safetensors": "0" * 64 if case == "model" else pin})
    root = tmp_path / "empty"
    root.mkdir()
    ready = io.BytesIO()
    if case == "ok":
        assert worker.fetch(origin, pin, root, ca, ready=ready) == 16
        assert (root / worker.REVISION / "model.safetensors").read_bytes() == b"expected"
    else:
        with pytest.raises(ssl.SSLCertVerificationError if case == "tls" else ValueError):
            worker.fetch(origin, "0" * 64 if case == "runtime" else pin, root,
                         None if case == "tls" else ca, ready=ready)
    assert requests == list(files)[:{"tls": 0, "model": 1}.get(case, 2)]
    assert ready.getvalue() == (b"" if case in ("tls", "model") else (8).to_bytes(8, "little"))


def test_prefix_notification_does_not_authorize_corrupt_suffix(tmp_path, mirror, monkeypatch):
    origin, ca, files, requests = mirror
    path = tmp_path / "weights"
    path.write_bytes(b"goodBAD")
    files[f"/repo/{worker.REVISION}/model.safetensors"] = (path, 200, None)
    monkeypatch.setattr(worker, "PREFIX_BYTES", 4)
    monkeypatch.setattr(worker, "FILES", {"model.safetensors": hashlib.sha256(b"goodEND").hexdigest()})
    root = tmp_path / "target"
    root.mkdir()
    ready = io.BytesIO()
    with pytest.raises(ValueError, match="artifact mismatch"):
        worker.fetch(origin, "0" * 64, root, ca, ready=ready, progressive=True)
    assert ready.getvalue() == (4).to_bytes(8, "little")
    assert requests == list(files)


def test_serial_rejects_runtime_before_weights(tmp_path, mirror):
    origin, ca, files, requests = mirror
    path = tmp_path / "runtime.zip"
    path.write_bytes(b"untrusted")
    files["/repo/runtime.zip"] = (path, 200, None)
    root = tmp_path / "target"
    root.mkdir()
    with pytest.raises(ValueError, match="artifact mismatch"):
        worker.fetch(origin, "0" * 64, root, ca)
    assert requests == ["/repo/runtime.zip"]


@pytest.mark.skipif("EMBER_FETCH_CLI" not in os.environ, reason="requires pinned MLX fixture")
def test_real_fetch(tmp_path, mirror):
    origin, ca, files, requests = mirror
    snapshot = Path(os.environ["EMBER_SNAPSHOT"])
    files["/repo/runtime.zip"] = (Path(os.environ["EMBER_BUNDLE"]), 200, None)
    for name in worker.FILES:
        files[f"/repo/{worker.REVISION}/{name}"] = (snapshot / name, 200, None)
    target = tmp_path / "target"
    target.mkdir()
    args = [os.environ["EMBER_FETCH_CLI"], "ember-handoff-drill", "--artifact-origin", origin,
            "--artifact-ca", ca, "--mlx-python", os.environ["EMBER_PYTHON"],
            "--mlx-script", worker.__file__, "--runtime-sha256"]
    weights = f"/repo/{worker.REVISION}/model.safetensors"
    compact = "EMBER_COMPACT_MODEL" in os.environ
    progressive = compact or "EMBER_PROGRESSIVE" in os.environ
    plain = files.copy()
    decoded = sum(p.stat().st_size for p, _, _ in plain.values())
    order = ["wrong-pin"]
    rng = random.Random(42)
    for _ in range(3):
        pair = ["compact" if compact else "progressive" if progressive else "stream"]
        if "EMBER_COMPARE" in os.environ:
            pair.append("progressive" if compact else "stream" if progressive else "baseline")
            rng.shuffle(pair)
        order.extend(pair)
    for variant in order:
        pin = "0" * 64 if variant == "wrong-pin" else os.environ["EMBER_PIN"]
        command = args.copy()
        files.clear()
        files.update(plain)
        if variant == "compact" or (variant == "wrong-pin" and compact):
            command[2:2] = ["--progressive", "--compact"]
            for key, var in [(weights, "EMBER_COMPACT_MODEL"), ("/repo/runtime.zip", "EMBER_COMPACT_RUNTIME")]:
                del files[key]
                files[key + ".ecb"] = (Path(os.environ[var]), 200, None)
        elif variant == "progressive" or (variant == "wrong-pin" and progressive):
            command.insert(2, "--progressive")
        elif variant != "baseline":
            command.insert(2, "--weights-first")
        requests.clear()
        measure = sys.platform == "darwin" and compact
        if measure:
            command[:0] = ["/usr/bin/time", "-l"]
        run = subprocess.run([*command, pin], capture_output=True, text=True, cwd=target,
                             env={"TMPDIR": str(target)}, timeout=240)
        assert not list(target.iterdir())
        if pin == "0" * 64:
            ext = ".ecb" if compact else ""
            assert run.returncode and not run.stdout and requests == [weights + ext, "/repo/runtime.zip" + ext]
            continue
        assert run.returncode == 0, run.stderr
        result = json.loads(run.stdout)
        if measure:
            result["max_rss_bytes"] = int(next(line.split()[0] for line in run.stderr.splitlines()
                                               if "maximum resident set size" in line))
        expected = list(plain)
        if variant in ("progressive", "compact"):
            assert 0 < result["prefix_started_s"] < result["prefix_done_s"]
        if variant != "baseline":
            expected.remove(weights)
            expected.insert(0, weights)
            assert 0 < result["weights_ready_s"] < result["artifact_fetch_s"]
        if variant == "compact":
            expected[:2] = [key + ".ecb" for key in expected[:2]]
        assert requests == expected
        assert result["decoded_artifact_bytes"] == decoded
        assert result["artifact_bytes"] == sum(p.stat().st_size for p, _, _ in files.values())
        assert result["source_fenced"] and result["duplicate_rejected"]
        assert result["kv_transfer_bytes"] == 0 and result["exact_ids"] == 128
        assert result["output_sha256"] == "sha256:" + worker.OUTPUT
        print(json.dumps(dict(result, variant=variant)), flush=True)


@pytest.mark.skipif("EMBER_QUALIFY" not in os.environ or sys.platform != "darwin",
                    reason="requires local model evaluation binaries and macOS time")
def test_pocket_transfer(tmp_path, mirror):
    """Benchmark proposal generation only. A divergent bridge must fail qualification."""
    origin, ca, files, requests = mirror
    from urllib.parse import urlsplit
    url = urlsplit(origin)
    context = ssl.create_default_context(cafile=ca)
    rng = random.Random(42)
    for _ in range(3):
        variants = ["mixed", "12", "24"]
        rng.shuffle(variants)
        for mode in variants:
            src = Path(os.environ["EMBER_MODEL_" + mode.upper()])
            files["/repo/model"] = (src, 200, None)
            target = tmp_path / "download"
            start = time.monotonic()
            conn = http.client.HTTPSConnection(url.hostname, url.port, context=context, timeout=15)
            try:
                conn.request("GET", "/repo/model")
                with conn.getresponse() as response, target.open("xb") as dest:
                    assert response.status == 200
                    shutil.copyfileobj(response, dest)
                transfer = time.monotonic() - start
                assert target.stat().st_size == src.stat().st_size
                run = subprocess.run(["/usr/bin/time", "-l", os.environ["EMBER_QUALIFY"],
                                      target, mode, "bridge"], capture_output=True, text=True,
                                     timeout=120)
                result = json.loads(run.stdout)
                assert (run.returncode == 0) == (result["exact_prefix"] == 32)
                if mode == "mixed":
                    assert run.returncode == 0
                rss = int(next(line.split()[0] for line in run.stderr.splitlines()
                               if "maximum resident set size" in line))
                print(json.dumps(dict(result, mode=mode, transfer_s=transfer, max_rss_bytes=rss,
                                      model_bytes=src.stat().st_size)), flush=True)
            finally:
                conn.close()
                target.unlink(missing_ok=True)
