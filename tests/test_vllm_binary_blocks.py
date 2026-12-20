import json
import struct
import sys
import threading
import urllib.error
import urllib.request
from http.server import HTTPServer
from pathlib import Path

import pytest


sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "adapters"))
from runtime_adapter_utils import AdapterError
from vllm_binary_blocks import CONTENT_TYPE, decode_binary_block
from vllm_runtime_receiver import Receiver


BLOCK_HASH = "sha256:" + "a" * 64
KEY = {"name": "layer.0.key", "shape": [1, 1, 1, 2]}
VALUE = {"name": "layer.0.value", "shape": [1, 1, 2, 1]}


def frame(tensors=(VALUE, KEY), *, block_hash=BLOCK_HASH):
    header = json.dumps({"block_hash": block_hash, "block_size": 2, "tensors": tensors}).encode()
    return b"PKV1" + struct.pack("<I", len(header)) + header + struct.pack("<4f", 2, -2, -0.0, 1.5)


def native_frame(dtype="bfloat16"):
    header = json.dumps({"block_hash": BLOCK_HASH, "block_size": 2,
                         "tensors": [KEY, VALUE], "dtype": dtype}).encode()
    words = [0x8000, 0x3f80, 0x0001, 0x4000]
    raw = (struct.pack("<4I", *(w << 16 for w in words)) if dtype == "float32"
           else struct.pack("<4H", *words))
    return b"PKV2" + struct.pack("<I", len(header)) + header + raw


@pytest.mark.parametrize("data", [native_frame("bad"), native_frame()[:-1], native_frame()+b"x"])
def test_native_rejects_malformed(data):
    with pytest.raises(AdapterError):
        decode_binary_block(data)


@pytest.mark.parametrize("dtype", ["bfloat16", "float16", "float32"])
def test_native_write_bytes(dtype, monkeypatch):
    torch = pytest.importorskip("torch")
    from vllm_live_runtime_registry import _write_combined_cache

    layer = decode_binary_block(native_frame(dtype))["layers"][0]
    cache = torch.zeros((1, 2, 2, 1, 1), dtype=getattr(torch, dtype))
    assert _write_combined_cache(cache, layer) == "batched_torch"
    raw = layer["key_tensor"]["data"].raw + layer["value_tensor"]["data"].raw
    assert bytes(cache.view(torch.uint8).flatten().tolist()) == raw
    if dtype == "bfloat16":
        monkeypatch.delenv("PERMEANT_ALLOW_BF16_TO_FP16", raising=False)
        half = cache.half().zero_()
        with pytest.raises(RuntimeError, match="dtype differs"):
            _write_combined_cache(half, layer)
        assert torch.count_nonzero(half) == 0
        monkeypatch.setenv("PERMEANT_ALLOW_BF16_TO_FP16", "1")
        _write_combined_cache(half, layer)
        assert torch.equal(half, cache.half())


def test_pinned_comparison_readback(monkeypatch):
    torch = pytest.importorskip("torch")
    from vllm_live_runtime_registry import _write_combined_cache

    monkeypatch.setenv("PERMEANT_RECOVERY_CHECKPOINT_SHA", "a" * 64)
    monkeypatch.setenv("PERMEANT_ALLOW_BF16_TO_FP16", "1")
    digests = []
    for dtype in ("bfloat16", "float32"):
        monkeypatch.setenv("PERMEANT_PRECISION_ARM", dtype)
        layer = decode_binary_block(native_frame(dtype))["layers"][0]
        cache = torch.zeros((1, 2, 2, 1, 1), dtype=torch.float16)
        _write_combined_cache(cache, layer)
        placement = layer["key_tensor"]["placement"]
        assert placement["rounded"] == 1
        digests.append(placement["sha256"])
    assert digests[0] == digests[1]
    layer["value_tensor"]["data"].raw[0] = 1
    cache.zero_()
    with pytest.raises(RuntimeError, match="exactly widened"):
        _write_combined_cache(cache, layer)
    assert torch.count_nonzero(cache) == 0
    monkeypatch.delenv("PERMEANT_PRECISION_ARM")
    with pytest.raises(RuntimeError, match="dtype differs"):
        _write_combined_cache(cache, layer)


def test_binary_decode_preserves_shape_and_float32_bits():
    state = decode_binary_block(frame())
    key = state["layers"][0]["key_tensor"]
    value = state["layers"][0]["value_tensor"]
    assert key["shape"] == KEY["shape"]
    assert value["data"] == [2, -2]
    assert struct.pack("<2f", *key["data"]) == bytes.fromhex("000000800000c03f")


@pytest.mark.parametrize("data", [
    frame()[:-1], frame() + b"x", frame((KEY, KEY)), frame((KEY, {**VALUE, "shape": [1, 2, 2, 1]})),
    frame(block_hash="../bad"), frame((KEY,)), b"PKV1" + struct.pack("<I", 2**32 - 1),
])
def test_binary_decode_rejects_malformed_frames(data):
    with pytest.raises(AdapterError):
        decode_binary_block(data)


@pytest.mark.parametrize("consumer_success", [False, True])
def test_binary_receiver_only_acknowledges_completed_consumer(tmp_path, consumer_success):
    def consume(payload):
        if "layers" in payload:
            assert payload["layers"][0]["value_tensor"]["data"] == [2, -2]
            return {"success": consumer_success}
        return {"success": True}

    with HTTPServer(("127.0.0.1", 0), Receiver) as server:
        server.state_dir = tmp_path
        server.token = "test-token"
        server.consumer_hook = consume
        server.binary_recovery = True
        worker = threading.Thread(target=server.serve_forever)
        worker.start()
        try:
            def post(path, data, content_type="application/json"):
                request = urllib.request.Request(
                    f"http://127.0.0.1:{server.server_port}{path}",
                    data=data,
                    headers={"Content-Type": content_type, "Authorization": "Bearer test-token"},
                )
                with urllib.request.urlopen(request, timeout=5) as response:
                    return json.load(response)

            with pytest.raises(urllib.error.HTTPError) as error:
                post("/inject_binary_block", frame()[:-1], CONTENT_TYPE)
            assert error.value.code == 400
            assert list(tmp_path.iterdir()) == []
            assert post("/inject_binary_block", frame(), CONTENT_TYPE)["success"] is consumer_success
            assert (tmp_path / f"{BLOCK_HASH}.pkv").read_bytes() == frame()
            with pytest.raises(urllib.error.HTTPError) as error:
                post("/inject_binary_block", frame(), CONTENT_TYPE)
            assert error.value.code == 400
            result = post("/verify_continuation", json.dumps({"block_hashes": [BLOCK_HASH]}).encode())
            assert result["success"] is consumer_success
        finally:
            server.shutdown()
            worker.join(timeout=5)
