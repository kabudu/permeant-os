"""Paired Qwen MLX capture -> release CLI -> loopback daemon -> byte-checking injector."""
import hashlib
import json
import os
from pathlib import Path
import random
import shlex
import socket
import struct
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "adapters"))


def sha(data):
    return hashlib.sha256(data).hexdigest()


def check():
    from vllm_binary_blocks import decode_binary_block
    expected = json.loads(Path("expected.json").read_text())
    if os.environ["PERMEANT_VLLM_INJECTOR_BINARY_REQUEST"] == "1":
        payload = sys.stdin.buffer.read()
        block = decode_binary_block(payload)
        if os.environ.get("SAVE_BLOCKS") == "1":
            Path(block["hash"][7:]).write_bytes(payload)
        actual = {tensor["name"]: [tensor["data"].dtype, tensor["shape"], sha(tensor["data"].raw)]
                  for layer in block["layers"] for tensor in (layer["key_tensor"], layer["value_tensor"])}
        if actual != expected[block["hash"]]:
            raise ValueError("decoded native bytes differ from source")
        with open("received", "a") as log:
            print(block["hash"], file=log)
    elif (json.load(sys.stdin)["expected_hashes"] != list(expected)
          or Path("received").read_text().splitlines() != list(expected)):
        raise ValueError("missing or reordered blocks")
    print('{"success":true}')


def reference(frame, dtype):
    import numpy as np
    pin = sha(frame)
    offset = 24 + (1920 * 4 if frame.startswith(b"PKC2") else 0)
    words = np.frombuffer(frame, "<u2" if dtype == "bfloat16" else "<u4", offset=offset)
    layers = words.reshape(24, 2, 1920, 2, 64)
    expected = {}
    for b in range(8):
        key = "sha256:" + sha(f"permeant/recovery-kv/v1:{pin}:{b}".encode())
        expected[key] = {}
        for i, pair in enumerate(layers):
            for kind, tensor in zip(("key", "value"), pair):
                rows = tensor[b*256:(b+1)*256]
                padded = np.pad(rows, ((0, 256-len(rows)), (0, 0), (0, 0)))
                data = padded.transpose(1, 2, 0) if kind == "key" else padded.transpose(1, 0, 2)
                expected[key][f"layer.{i}.{kind}"] = [dtype, [1, *data.shape], sha(data.tobytes())]
    return expected


def continuation(root, expected, runtime):
    import mlx.core as mx
    import numpy as np
    from mlx_lm.models.cache import make_prompt_cache
    from vllm_binary_blocks import decode_binary_block

    def greedy(cache, prompt):
        ids = []
        for _ in range(128):
            logits = runtime.model(mx.array([prompt]), cache=cache)
            token = mx.argmax(logits[0, -1]).item()
            ids.append(token)
            prompt = [token]
        return ids

    blocks = [decode_binary_block((root / key[7:]).read_bytes()) for key in expected]
    restored = make_prompt_cache(runtime.model)
    for i, cache in enumerate(restored):
        pair = []
        for field in ("key_tensor", "value_tensor"):
            parts = []
            for block in blocks:
                t = block["layers"][i][field]
                buf = t["data"]
                words = np.frombuffer(buf.raw, "<u2" if buf.width == 2 else "<u4")
                if buf.width == 4:
                    if np.any(words & 65535):
                        raise ValueError("non-reversible widened F32")
                    words = (words >> 16).astype("<u2")
                part = words.reshape(t["shape"])
                parts.append(part.swapaxes(-1, -2) if field == "key_tensor" else part)
            pair.append(mx.array(np.concatenate(parts, axis=2)[:, :, :1904]).view(mx.bfloat16))
        cache.state = pair
    reference_ids = greedy(make_prompt_cache(runtime.model), runtime.prompt_tokens)
    ids = greedy(restored, runtime.prompt_tokens[1904:])
    if ids != reference_ids:
        raise ValueError("MLX continuation mismatch")
    print(json.dumps({"tokens": len(ids), "ids_sha256": sha(struct.pack("<128I", *ids))}), flush=True)


def run(cli, frame, expected, runtime=None, *, profile=False):
    with tempfile.TemporaryDirectory() as directory, socket.socket() as sock:
        root = Path(directory)
        (root / "input").write_bytes(frame)
        (root / "expected.json").write_text(json.dumps(expected))
        sock.bind(("127.0.0.1", 0))
        addr = "127.0.0.1:" + str(sock.getsockname()[1])
        sock.close()
        env = dict(os.environ, PERMEANT_MODEL_IDENTITY="Qwen/Qwen2.5-0.5B-Instruct",
                   PERMEANT_NATIVE_KV="1", SAVE_BLOCKS="1" if runtime else "0",
                   PERMEANT_MODEL_ARCHITECTURE="Qwen/Qwen2.5-0.5B-Instruct",
                   PERMEANT_MODEL_LAYER_COUNT="24", PERMEANT_MODEL_KV_HEADS="2",
                   PERMEANT_MODEL_HEAD_DIM="64", PERMEANT_MODEL_BLOCK_SIZE="256",
                   PERMEANT_STREAM_WINDOW_CHUNKS="32", PERMEANT_RECOVERY_CHECKPOINT_SHA=sha(frame),
                   PERMEANT_EXTRACTOR_MODE="binary_command", PERMEANT_EXTRACTOR_FIXTURE="input",
                   PERMEANT_EXTRACTOR_CMD=shlex.join([sys.executable, "-B", str(ROOT/"adapters/mlx_extractor.py")]),
                   PERMEANT_INJECTOR_MODE="binary_command",
                   PERMEANT_INJECTOR_CMD=shlex.join([sys.executable, "-B", str(Path(__file__).resolve()), "check"]))
        with subprocess.Popen([cli, "daemon", "--addr", addr], cwd=root, env=env, stdout=subprocess.PIPE) as server:
            try:
                if not any(b"listening" in line for line in server.stdout):
                    raise RuntimeError("daemon not listening")
                subprocess.run([cli, "sim-migrate", "--seq-len", "1920", "--target-addr", addr,
                                "--transfer-codec", "qatq"], cwd=root, env=env,
                               stdout=subprocess.DEVNULL, check=True, timeout=60)
            finally:
                server.terminate()
        result = json.loads(next(root.glob("*-manifest.json")).read_text())
        if not result["success"] or result["qatq_compressed_chunks"] != 384:
            raise ValueError("not all chunks committed")
        if runtime:
            continuation(root, expected, runtime)
            print(json.dumps({k: result[k] for k in ("dtype", "raw_tensor_bytes", "zstd_tensor_bytes",
                                                      "lz4_tensor_bytes", "qatq_strategies")}), flush=True)
        if profile:
            return {k: result[k] for k in ("transferred_bytes", "transfer_time_ms", "total_time_ms",
                                           "streaming_profile", "zstd_tensor_bytes", "lz4_tensor_bytes")}
        return [result["transferred_bytes"], result["streaming_profile"]["payload_codec_ms"],
                result["transfer_time_ms"], result["total_time_ms"]]


def main():
    import mlx_live_runtime as mlx
    import mlx.core as mx
    import numpy as np
    cli = Path(sys.argv[1]).resolve()
    frame = mlx.provider({"seq_len": 1920, "tensor_format": "PKC1"})
    if struct.unpack("<4s5I", frame[:24]) != (b"PKC1", 1, 24, 1920, 2, 64):
        raise ValueError("requires pinned Qwen BF16 geometry")
    source = mlx._ensure_runtime(1920)
    if os.getenv("PERMEANT_CHECKPOINT_FORMAT") == "PKC2":
        capture = mlx.provider({"seq_len": 1920, "tensor_format": "PKC2"})
        history = struct.pack("<1920I", *source.prompt_tokens[:1920])
        if capture != b"PKC2" + frame[4:24] + history + frame[24:]:
            raise ValueError("prefill history or tensor mismatch")
        print(json.dumps({"pkc2": sha(capture), "history_bytes": len(history),
                          "pkc1": sha(frame)}), flush=True)
        run(cli, capture, reference(capture, "bfloat16"), source)
        if len(sys.argv) == 3:
            subprocess.run([sys.executable, "-B", str(ROOT / "scripts/replay-prefill.py"),
                            sys.argv[2]], input=capture[24:24 + len(history)],
                           check=True, timeout=120)
        return
    original = np.frombuffer(frame, "<u2", offset=24).reshape(24, 2, 1920, 2, 64)
    for i, cache in enumerate(source.caches):
        for j, tensor in enumerate((cache.keys, cache.values)):
            # Independent comparison via exact numeric widening, not the exporter's word view.
            values = np.asarray(tensor.astype(mx.float32))[0, :, :1920].transpose(1, 0, 2)
            if not np.array_equal(values.view("<u4"), original[i, j].astype("<u4") << 16):
                raise ValueError("source values differ from binary extraction")
    widened = (np.frombuffer(frame, "<u2", offset=24).astype("<u4") << 16).tobytes()
    frames = {"bfloat16": frame, "float32": frame[:4]+struct.pack("<I", 3)+frame[8:24]+widened}
    expected = {k: reference(v, k) for k, v in frames.items()}
    rng = random.Random(910)
    print(json.dumps({k: sha(v) for k,v in frames.items()}), flush=True)
    for pair in range(8):
        for kind in rng.sample(list(frames), 2):
            runtime = mlx._ensure_runtime(1920) if pair == 0 else None
            print(json.dumps([pair, kind, *run(cli, frames[kind], expected[kind], runtime)]), flush=True)


if __name__ == "__main__":
    check() if sys.argv[1:] == ["check"] else main()
