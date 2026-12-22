"""Offline Qwen fixture: regenerate a greedy continuation from IDs only."""
import hashlib
import json
from pathlib import Path
import struct
import sys
import time


REVISION = "7ae557604adf67be50417f59c2c2f167def9a775"
PREFILL = "08a4ae6f2b985432a320783bc880f1e045ea4fbe0339f35fad88cb53959d59c7"
CONTINUATION = "67f8d5c3165e7465a73152e99975b4b1dc59f9aaa77e026b5ad11fb9feb18fe5"


def read_prefill(stream):
    raw = stream.read(1920 * 4 + 1)
    if len(raw) != 1920 * 4 or hashlib.sha256(raw).hexdigest() != PREFILL:
        raise ValueError("expected the pinned 1,920-token prefill")
    return struct.unpack("<1920I", raw)


def replay(snapshot):
    prompt = read_prefill(sys.stdin.buffer)
    if snapshot.name != REVISION or not snapshot.is_dir():
        raise ValueError("expected the local Qwen fixture snapshot")
    import mlx.core as mx
    from mlx_lm import load
    from mlx_lm.models.cache import make_prompt_cache

    model, _ = load(str(snapshot))
    mx.eval(model.parameters())
    cache = make_prompt_cache(model)
    if any(layer.offset for layer in cache):
        raise ValueError("nonempty starting cache")
    ids = []
    started = time.perf_counter_ns()
    for _ in range(128):
        logits = model(mx.array([list(prompt)]), cache=cache)
        token = mx.argmax(logits[0, -1]).item()
        if not ids:
            first = time.perf_counter_ns()
        ids.append(token)
        prompt = (token,)
    finished = time.perf_counter_ns()
    digest = hashlib.sha256(struct.pack("<128I", *ids)).hexdigest()
    if digest != CONTINUATION:
        raise ValueError("greedy replay differs from pinned MLX continuation")
    print(json.dumps(dict(revision=REVISION, input_bytes=7680, transferred_kv_bytes=0,
                          ids_sha256=digest, exact_tokens=len(ids),
                          loaded_model_first_generated_ms=(first-started)/1e6,
                          loaded_model_128_generated_ms=(finished-started)/1e6)))


if __name__ == "__main__":
    replay(Path(sys.argv[1]))
