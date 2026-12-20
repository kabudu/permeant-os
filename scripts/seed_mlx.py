"""Private, offline source/target processes for the interrupted Qwen fixture."""
import hashlib
import struct
import sys
from importlib.metadata import version
from pathlib import Path

REVISION = "7ae557604adf67be50417f59c2c2f167def9a775"
# Independently recorded MLX prefill + first 16 outputs, then all 128 outputs.
CURSOR = "44c5825448df600a9676112c4bf61cdfd5befaee4cedc69e20adb7081929c2a1"
OUTPUT = "67f8d5c3165e7465a73152e99975b4b1dc59f9aaa77e026b5ad11fb9feb18fe5"
FILES = {
    "config.json": "18e18afcaccafade98daf13a54092927904649e1dd4eba8299ab717d5d94ff45",
    "generation_config.json": "e558847a8b4402616f1273797b015104dc266fe4b520056fca88823ba8f8ebe6",
    "merges.txt": "599bab54075088774b1733fde865d5bd747cbcc7a547c5bc12610e874e26f5e3",
    "model.safetensors": "fdf756fa7fcbe7404d5c60e26bff1a0c8b8aa1f72ced49e7dd0210fe288fb7fe",
    "tokenizer.json": "c0382117ea329cdf097041132f6d735924b697924d6f6fc3945713e96ce87539",
    "tokenizer_config.json": "5b5d4f65d0acd3b2d56a35b56d374a36cbc1c8fa5cf3b3febbbfabf22f359583",
    "vocab.json": "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910",
}
PROFILE = dict(files=FILES, revision=REVISION, mlx="0.31.2", mlx_lm="0.31.3",
               decoding="greedy-argmax", positions="causal-zero-based", dtype="bfloat16",
               model="Qwen/Qwen2.5-0.5B-Instruct", adapter=None, horizon=128)


def require(ok, reason):
    if not ok:
        raise ValueError(reason)


def verify(snapshot):
    require(snapshot.name == REVISION and {p.name for p in snapshot.iterdir()} == set(FILES),
            "unexpected snapshot inventory")
    for name, pin in FILES.items():
        with (snapshot / name).open("rb") as file:
            require(hashlib.file_digest(file, "sha256").hexdigest() == pin, "snapshot mismatch")
    for package in ("mlx", "mlx_lm"):
        require(version(package) == PROFILE[package], "runtime mismatch")


def generate(mode, snapshot):
    verify(snapshot)
    import mlx.core as mx
    from mlx_lm import load
    from mlx_lm.models.cache import make_prompt_cache

    model, tokenizer = load(str(snapshot))
    cache = make_prompt_cache(model)
    require(all(c.offset == 0 for c in cache), "nonempty cache")
    if mode in ("source", "publish", "live"):
        sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "adapters"))
        from mlx_live_runtime import _build_prompt_text
        _, prompt = _build_prompt_text(tokenizer, 1920)
        count = 17 if mode == "live" else 16
    else:
        require(mode == "target", "unknown role")
        raw = sys.stdin.buffer.read(1936 * 4 + 1)
        require(hashlib.sha256(raw).hexdigest() == CURSOR, "unexpected history")
        prompt = list(struct.unpack("<1936I", raw))
        count = 112
    ids = list(prompt)
    for step in range(count):
        logits = model(mx.array([prompt]), cache=cache)
        prompt = [mx.argmax(logits[0, -1]).item()]
        if mode in ("publish", "live") and step == 0:
            require(all(c.offset == len(ids) for c in cache), "unexpected prefill cursor")
            sys.stdout.buffer.write(struct.pack("<1920I", *ids))
            sys.stdout.buffer.flush()
        if mode == "live" and step == 16:
            require(all(c.offset == len(ids) for c in cache), "unexpected fault cursor")
            prompt[0] ^= 1
        ids.extend(prompt)
    require(all(c.offset == len(ids) - 1 for c in cache), "unexpected evaluated cursor")
    result = ids if mode == "source" else ids[1920:]
    sys.stdout.buffer.write(struct.pack(f"<{len(result)}I", *result))
    if mode in ("publish", "live"):
        sys.stdout.buffer.flush()
        # Keep only this disposable model process alive until durable publication.
        sys.stdin.buffer.read(1)


if __name__ == "__main__":
    generate(sys.argv[1], Path(sys.argv[2]))
