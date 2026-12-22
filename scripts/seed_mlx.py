"""Isolated artifact staging and offline inference for the interrupted Qwen fixture."""
import hashlib
import io
import os
import struct
import sys
import zipfile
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
    elif mode == "ember":
        # Private pipe from the local fixture. The first 16 outputs were
        # retained, then Ember produced 32 more before yielding the cursor.
        raw = sys.stdin.buffer.read(1968 * 4 + 1)
        require(len(raw) == 1968 * 4, "invalid handoff length")
        require(hashlib.sha256(raw[:1936 * 4]).hexdigest() == CURSOR, "unexpected seed")
        prompt = list(struct.unpack("<1968I", raw))
        count = 80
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
    if mode == "ember":
        require(hashlib.sha256(struct.pack("<128I", *ids[1920:])).hexdigest() == OUTPUT,
                "unexpected continuation")
        result = ids[1968:]
    else:
        result = ids if mode == "source" else ids[1920:]
    sys.stdout.buffer.write(struct.pack(f"<{len(result)}I", *result))
    if mode in ("publish", "live"):
        sys.stdout.buffer.flush()
        # Keep only this disposable model process alive until durable publication.
        sys.stdin.buffer.read(1)


MAX_BUNDLE = 512 * 1024 * 1024
PREFIX_BYTES = 331951136
MODEL_BYTES = 988097824
BLOCK = 1024 * 1024


def block_size(offset, total, model):
    stop = PREFIX_BYTES if model and offset < PREFIX_BYTES else total
    return min(BLOCK, total - offset, stop - offset)


def pack_compact(source, destination, model):
    """ECB1: independently bounded DEFLATE blocks; store noisy BF16 low bytes raw."""
    import zlib

    size = source.stat().st_size
    require(size == MODEL_BYTES if model else 0 < size <= MAX_BUNDLE, "invalid source size")
    sha = hashlib.sha256()
    with source.open("rb") as src, destination.open("xb") as out:
        out.write(struct.pack("<4sBI", b"ECB1", model, size))
        while src.tell() < size:
            n = block_size(src.tell(), size, model)
            raw = src.read(n)
            require(len(raw) == n, "short source")
            sha.update(raw)
            payload = (raw[::2] + zlib.compress(raw[1::2], 6)) if model else zlib.compress(raw, 6)
            out.write(struct.pack("<I", len(payload)))
            out.write(payload)
    return sha.hexdigest()


def compact_blocks(stream, length, model):
    import zlib

    def take(n):
        nonlocal length
        require(0 < n <= length, "invalid frame length")
        data = stream.read(n)
        require(len(data) == n, "short frame")
        length -= n
        return data

    magic, kind, total = struct.unpack("<4sBI", take(9))
    require(magic == b"ECB1" and kind == int(model), "wrong compact format")
    require(total == MODEL_BYTES if model else 0 < total <= MAX_BUNDLE, "invalid decoded size")
    offset = 0
    while offset < total:
        n = block_size(offset, total, model)
        size, = struct.unpack("<I", take(4))
        low = n // 2 if model else 0
        require(low < size <= n + 1024, "invalid block size")
        payload = take(size)
        decoder = zlib.decompressobj()
        data = decoder.decompress(payload[low:], n - low + 1)
        require(len(data) == n - low and decoder.eof and not decoder.unused_data
                and not decoder.unconsumed_tail, "invalid compressed block")
        if model:
            raw = bytearray(n)
            raw[::2], raw[1::2] = payload[:low], data
            yield raw
        else:
            yield data
        offset += n
    require(length == 0, "trailing compact bytes")


def fetch(origin, pin, root, ca=None, *, ready=None, progressive=False, compact=False):
    """Only the operator selects the mirror and trust roots. Never read the seed."""
    import http.client
    import re
    import ssl
    from urllib.parse import urlsplit

    require(re.fullmatch(r"https://[A-Za-z0-9.-]+(?::[0-9]+)?(?:/[A-Za-z0-9_-]+)*/?", origin),
            "expected HTTPS mirror without credentials or query")
    url = urlsplit(origin)
    require(url.hostname and url.port != 0 and re.fullmatch("[0-9a-f]{64}", pin),
            "invalid mirror or pin")
    require(not any(root.iterdir()), "staging directory must be empty")
    context = ssl.create_default_context(cafile=ca)
    require(not compact or (progressive and ready is not None), "compact requires progressive")
    wire = 0

    def plain_blocks(response, length, model):
        offset = 0
        while offset < length:
            data = response.read(block_size(offset, length, model and progressive))
            require(data, "truncated artifact")
            yield data
            offset += len(data)

    def download(relative, digest, limit):
        nonlocal wire
        model = relative == f"{REVISION}/{weights}"
        packed = compact and (model or relative == "runtime.zip")
        remote = relative + ".ecb" if packed else relative
        conn = http.client.HTTPSConnection(url.hostname, url.port, context=context, timeout=15)
        try:
            conn.request("GET", url.path.rstrip("/") + "/" + remote)
            with conn.getresponse() as response:
                length = response.getheader("Content-Length", "")
                require(response.status == 200 and response.getheader("Transfer-Encoding") is None
                        and response.getheader("Content-Encoding") is None
                        and re.fullmatch("[0-9]{1,10}", length)
                        and 0 < int(length) <= limit, "invalid artifact response")
                wire += int(length)
                sha = hashlib.sha256()
                blocks = compact_blocks if packed else plain_blocks
                with (root / relative).open("xb") as out:
                    for chunk in blocks(response, int(length), model):
                        sha.update(chunk)
                        out.write(chunk)
                        if progressive and model and out.tell() == PREFIX_BYTES:
                            # Availability only. Rust authenticates its private copy.
                            out.flush()
                            ready.write(struct.pack("<Q", PREFIX_BYTES))
                            ready.flush()
                    decoded = out.tell()
                require(sha.hexdigest() == digest, "artifact mismatch")
                return decoded
        finally:
            conn.close()

    weights = "model.safetensors"
    total = 0
    (root / REVISION).mkdir()
    if ready is not None:
        total = download(f"{REVISION}/{weights}", FILES[weights], MODEL_BYTES)
        # The file is closed and authenticated. Never modify it after signalling.
        ready.write(struct.pack("<Q", total))
        ready.flush()
    total += download("runtime.zip", pin, MAX_BUNDLE)
    for name, digest in FILES.items():
        if ready is None or name != weights:
            limit = MODEL_BYTES if name == weights else 16 * 1024 * 1024
            total += download(f"{REVISION}/{name}", digest, limit)
    return f"{total} {wire}" if compact else total


def pack_runtime(site, destination, *, compact=False):
    """Offline operation on an operator-vetted, platform-specific environment."""
    compression = zipfile.ZIP_DEFLATED if compact else zipfile.ZIP_STORED
    with zipfile.ZipFile(destination, "x", compression=compression,
                         compresslevel=3 if compact else None) as bundle:
        for path in sorted(site.rglob("*")):
            relative = path.relative_to(site)
            if "__pycache__" in relative.parts or path.suffix in (".pyc", ".pth"):
                continue
            require(not path.is_symlink(), "symlink in runtime")
            if path.is_file():
                bundle.write(path, relative.as_posix())
        require(sum(e.file_size for e in bundle.infolist()) <= MAX_BUNDLE, "oversized runtime")
    require(destination.stat().st_size <= MAX_BUNDLE, "oversized bundle")
    with destination.open("rb") as f:
        print(hashlib.file_digest(f, "sha256").hexdigest())


def provision(bundle, pin, root):
    # Authenticate the very bytes we extract, before opening the ZIP.
    with bundle.open("rb") as f:
        raw = f.read(MAX_BUNDLE + 1)
    require(len(raw) <= MAX_BUNDLE and hashlib.sha256(raw).hexdigest() == pin,
            "runtime digest mismatch")
    require(not any(root.iterdir()), "runtime directory not empty")
    with zipfile.ZipFile(io.BytesIO(raw)) as archive:
        entries = archive.infolist()
        require(0 < len(entries) <= 30000, "invalid file count")
        require(sum(e.file_size for e in entries) <= MAX_BUNDLE, "oversized runtime")
        for entry in entries:
            parts = entry.filename.split("/")
            require(entry.compress_type in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED) and
                    not any(p in ("", ".", "..") or "\\" in p for p in parts),
                    "invalid runtime member")
            target = root.joinpath(*parts)
            target.parent.mkdir(parents=True, exist_ok=True)
            with archive.open(entry) as member, target.open("xb") as out:
                while chunk := member.read(1024 * 1024):
                    out.write(chunk)
                require(out.tell() == entry.file_size, "truncated runtime member")


def run_handoffs():
    """Private pipe: only the first frame selects the approved runtime."""
    import json
    data = json.loads(sys.stdin.buffer.readline(65536))
    if "bundle" in data:
        require(sys.flags.isolated and sys.flags.no_site, "isolated interpreter required")
        root = Path(data["root"])
        provision(Path(data["bundle"]), data["pin"], root)
        sys.path.append(str(root))
    model = load_model(Path(data["snapshot"]))
    print("true", flush=True)
    while line := sys.stdin.buffer.readline(65536):
        print(json.dumps(handoff(json.loads(line), model)), flush=True)


def handoff(data, model):
    ids, count = data["history"], data["count"]
    bridge = data.get("bridge")
    n, m = len(ids), len(bridge) if bridge is not None else data["bridge_count"]
    source = io.BytesIO(struct.pack(f"<II{n}III", n, m, *ids, n+m, count))
    sink = io.BytesIO()
    session(model, source, sink)
    words = struct.unpack(f"<{4+m+count}I", sink.getvalue())
    require(words[:2] == (n+m, m) and words[m+2:m+4] == (n+m+count, count),
            "MLX disagrees with the cursor")
    if bridge is None:
        # Native service compares these independent IDs to Ember before commit.
        return words[2:m+2] + words[m+4:]
    require(list(words[2:m+2]) == bridge,
            "MLX disagrees with Ember or the cursor")
    return words[m+4:]


def load_model(snapshot):
    verify(snapshot)
    from mlx_lm import load
    return load(str(snapshot))[0]


def serve(snapshot, source, sink):
    session(load_model(snapshot), source, sink)


def session(model, source, sink):
    """Only weights are shared. Each job owns its prompt, cursor and cache."""
    import mlx.core as mx
    from mlx_lm.models.cache import make_prompt_cache

    cache = make_prompt_cache(model)
    cursor = 0
    while True:
        header = source.read(8)
        if not header:
            return
        position, count = struct.unpack("<II", header)
        require(0 < position and 1 <= count <= 128 and position + count <= 2048,
                "invalid request")
        if cursor == 0:
            prompt = list(struct.unpack(f"<{position}I", source.read(position * 4)))
            require(max(prompt) < 151936 and all(c.offset == 0 for c in cache), "invalid prefill")
            cursor = position
        require(position == cursor, "stale or skipped cursor")
        ids = []
        for _ in range(count):
            logits = model(mx.array([prompt]), cache=cache)
            prompt = [mx.argmax(logits[0, -1]).item()]
            ids.extend(prompt)
        cursor += count
        require(all(c.offset == cursor - 1 for c in cache), "invalid pending token")
        sink.write(struct.pack(f"<II{count}I", cursor, count, *ids))
        sink.flush()


if __name__ == "__main__":
    if sys.argv[1] == "compact":
        require(sys.argv[2] in ("model", "runtime"), "expected model or runtime")
        print(pack_compact(Path(sys.argv[3]), Path(sys.argv[4]), sys.argv[2] == "model"))
    elif sys.argv[1] in ("pack", "pack-small"):
        pack_runtime(Path(sys.argv[2]), Path(sys.argv[3]), compact=sys.argv[1] == "pack-small")
    elif sys.argv[1] in ("fetch", "fetch-stream", "fetch-progressive", "fetch-compact"):
        require(sys.flags.isolated and sys.flags.no_site, "isolated interpreter required")
        ready = sys.stdout.buffer if sys.argv[1] != "fetch" else None
        print(fetch(sys.argv[2], sys.argv[3], Path(sys.argv[4]), *sys.argv[5:], ready=ready,
                    progressive=sys.argv[1] in ("fetch-progressive", "fetch-compact"),
                    compact=sys.argv[1] == "fetch-compact"))
    elif sys.argv[1] == "serve":
        require(sys.flags.isolated and sys.flags.no_site, "isolated interpreter required")
        root = Path(sys.argv[5])
        provision(Path(sys.argv[3]), sys.argv[4], root)
        sys.path.append(str(root))
        os.environ["HF_HUB_OFFLINE"] = "1"
        serve(Path(sys.argv[2]), sys.stdin.buffer, sys.stdout.buffer)
    else:
        generate(sys.argv[1], Path(sys.argv[2]))
