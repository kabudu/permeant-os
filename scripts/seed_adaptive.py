"""One pinned PAS1 history, one local T4 checkpoint, independent trial ledgers."""
import hashlib
import json
from pathlib import Path
import random
import secrets
import shutil
import socket
import statistics
import subprocess
import sys
import time

from seed_drill import activate, canonical, confirm, transaction
from seed_mlx import CURSOR, OUTPUT, require
from seed_vllm import generate, load_engine

HELPER = "target/release/examples/seed_adaptive"
PREFIX, BASE, BLOCK = 1920, 1792, 16
PATHS = ("seed", "delta", "full")
clock = time.monotonic


def sha(data):
    return hashlib.sha256(data).hexdigest()


def helper(*args, raw=b""):
    return subprocess.run([HELPER, *args], input=raw, stdout=subprocess.PIPE,
                          timeout=120, check=True).stdout


def rank(samples, artifacts, bandwidth=None, exact=False):
    candidates = []
    for path in PATHS:
        times = [row["task_s"] for row in samples if row["path"] == path]
        # Local reads are already measured. Only add bytes for a remote store.
        candidates.append(dict(path=path, permitted=True, cache_verified=path != "seed",
                               base_verified=path == "delta",
                               fetch_bytes=artifacts[path]["bytes"] if bandwidth is not None else 0,
                               working_bytes=artifacts[path]["raw_bytes"] + artifacts[path]["resident_bytes"],
                               local_us=round(statistics.median(times)*1e6)))
    budget = dict(bytes_per_second=bandwidth or 0, max_fetch_bytes=64 << 20,
                  max_working_bytes=64 << 20, deadline_us=10_000_000, require_exact_cache=exact)
    return json.loads(helper("plan", raw=canonical(dict(candidates=candidates, budget=budget))))


class Cache:
    def __init__(self, engine, ids):
        import torch
        from vllm import SamplingParams
        from vllm.v1.request import Request
        sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "adapters"))
        from vllm_real_runtime_target import _find_kv_caches

        core = engine.llm_engine.engine_core.engine_core
        self.manager = core.scheduler.kv_cache_manager
        self.pool = self.manager.block_pool
        self.request = Request(request_id="seed-benchmark", prompt_token_ids=ids,
                               sampling_params=SamplingParams(max_tokens=1, temperature=0.0),
                               pooling_params=None, block_hasher=core.request_block_hasher)
        caches, layers = _find_kv_caches(engine)
        require(sorted(layers) == list(range(24)), "unexpected layer count")
        self.layers = []
        for i in range(24):
            cache = caches[layers[i]]
            if tuple(cache.shape[1:]) == (2, 2, BLOCK, 64):
                cache = cache.transpose(2, 3)
            require(tuple(cache.shape[1:]) == (2, BLOCK, 2, 64)
                    and cache.dtype == torch.float16, "unexpected KV layout")
            self.layers.append(cache)

    def lookup(self):
        blocks, count = self.manager.get_computed_blocks(self.request)
        require(count == PREFIX, f"unexpected reusable prefix {count}")
        indices, = blocks.get_block_ids()
        require(len(set(indices)) == PREFIX // BLOCK, "wrong slot count")
        return list(indices)

    def read(self, indices):
        import torch
        slots = torch.tensor(indices, device="cuda")
        return torch.stack([c.index_select(0, slots).transpose(0, 1)
                            for c in self.layers]).contiguous().cpu().numpy().tobytes()

    def write(self, indices, raw):
        import torch
        tiles = torch.frombuffer(bytearray(raw), dtype=torch.float16).reshape(
            24, 2, len(indices), BLOCK, 2, 64).transpose(1, 2).cuda()
        slots = torch.tensor(indices, device="cuda")
        with torch.inference_mode():
            for cache, layer in zip(self.layers, tiles):
                cache.index_copy_(0, slots, layer)
        torch.cuda.synchronize()

    def expose(self, blocks):
        self.pool.cache_full_blocks(request=self.request, blocks=blocks, num_cached_blocks=0,
                                    num_full_blocks=len(blocks), block_size=BLOCK, kv_cache_group_id=0)
        self.pool.free_blocks(blocks)
        require(self.lookup() == [b.block_id for b in blocks], "cache lookup diverged")


def pack(root, kind, raw, rows, parent):
    directory = root / kind
    directory.mkdir()
    identity = sha(canonical([parent, kind, PREFIX-rows, rows, sha(raw)]))
    start = clock()
    info = json.loads(helper("seal", directory, identity, str(rows), raw=raw))
    return dict(info, identity=identity, rows=rows, raw_bytes=len(raw),
                resident_bytes=(PREFIX-rows)*24*2*2*64*2, raw_sha256=sha(raw),
                preparation_s=clock()-start)


def unpack(root, kind, info):
    raw = helper("restore", root / kind, info["identity"], str(info["rows"]), info["pin"])
    require(len(raw) == info["raw_bytes"] and sha(raw) == info["raw_sha256"], "changed LP01")
    return raw

def benchmark(root, codec, snapshot, fence, restore):
    require({name for _, name in socket.if_nameindex()} == {"lo"}, "network not isolated")
    import torch
    engine, prewarm = load_engine(snapshot, adaptive=True)

    def ledger(name):
        # No writes to the frozen publication; effects are sandboxed per arm.
        return shutil.copytree(root, root.with_name(name))

    setup = ledger("capture")
    fence(setup / "authority.db")
    b, pins, ids, sizes, _ = restore(setup, codec)
    output, _ = generate(engine, ids)
    require(sha(output) == OUTPUT, "baseline mismatch")
    cache = Cache(engine, ids)
    slots = cache.lookup()
    raw = cache.read(slots)
    base = cache.read(slots[:BASE//BLOCK])
    tail = cache.read(slots[BASE//BLOCK:])
    parent = [pins[-1], b["profile"], CURSOR, sha(raw), sha(base)]
    artifacts = dict(seed=dict(bytes=0, raw_bytes=0, resident_bytes=0),
                     delta=pack(setup, "delta", tail, PREFIX-BASE, parent),
                     full=pack(setup, "full", raw, PREFIX, parent))
    full_digest, base_digest = sha(raw), sha(base)
    del raw, tail
    print("adaptive: pinned cache prepared", flush=True)

    def trial(kind, number):
        require(engine.reset_prefix_cache() is True, "failed prefix reset")
        require(cache.manager.get_computed_blocks(cache.request)[1] == 0, "residual cache")
        trial_dir = ledger(f"trial-{number}")
        path = trial_dir / "authority.db"
        blocks = []
        if kind == "delta":
            blocks = cache.pool.get_new_blocks(BASE//BLOCK)
            cache.write([block.block_id for block in blocks], base)
        torch.cuda.synchronize()
        start = clock()
        fence(path)
        boundary, actual, replay, _, receipt = restore(trial_dir, codec)
        require(actual == pins and replay == ids, "changed checkpoint")
        verified = clock()
        if kind != "seed":
            if blocks:
                require(sha(cache.read([block.block_id for block in blocks])) == base_digest,
                        "changed base")
            payload = unpack(setup, kind, artifacts[kind])
            new = cache.pool.get_new_blocks(artifacts[kind]["rows"]//BLOCK)
            cache.write([block.block_id for block in new], payload)
            blocks.extend(new)
            require(sha(cache.read([block.block_id for block in blocks])) == full_digest,
                    "GPU readback mismatch")
            cache.expose(blocks)
        ready = clock()
        output, metrics = generate(engine, replay, expected_cached=PREFIX if blocks else 0)
        first = metrics.pop("first_token_monotonic")
        require(ready <= first <= clock() and sha(output) == OUTPUT, "fidelity failure")
        validated = clock()
        lease = secrets.token_bytes(32)
        require(activate(path, boundary, pins[-1], output, lease, expected_receipt=receipt),
                "activation rejected")
        require(confirm(path, lease) == "confirmed", "confirmation failed")
        done = clock()
        require(confirm(path, lease) == "duplicate" and confirm(path, b"source") == "fenced",
                "duplicate or stale lease")
        with transaction(path) as db:
            require(dict(db.execute("SELECT id,result FROM effects")) ==
                    {"reserve-1": receipt, "confirm-1": receipt}, "incorrect effects")
        return dict(path=kind, verify_s=verified-start, placement_s=ready-verified,
                    first_s=first-start, validated_s=validated-start, task_s=done-start,
                    exact_ids=128, **metrics)

    samples = []
    order = list(PATHS)
    random.Random(20261220).shuffle(order)
    for i in range(3):
        for kind in order[i:]+order[:i]:
            samples.append(trial(kind, len(samples)))
            print(json.dumps(samples[-1]), flush=True)
    decision = rank(samples, artifacts)
    replay = trial(decision["path"], "selected")
    return dict(seed_pins=pins, seed_sizes=sizes, prewarm_s=prewarm, checkpoint_sha256=full_digest,
                base_sha256=base_digest, cursor=CURSOR, output_sha256=OUTPUT, profile=b["profile"],
                qatq="0.9.2", artifacts=artifacts, samples=samples, decision=decision, selected=replay,
                exact_cache_decision=rank(samples, artifacts, exact=True))
