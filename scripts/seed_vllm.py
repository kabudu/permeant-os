"""Offline, empty-cache T4 replay. No incoming cache or prompt text."""
import hashlib
from importlib.metadata import version
import struct
import time

from seed_mlx import FILES, REVISION, require


def first_token_s(metrics, wall_start, duration):
    """Only accept a first-token timestamp inside this generation call."""
    require(metrics is not None and not getattr(metrics, "is_corrupted", False),
            "missing or corrupt vLLM metrics")
    arrival = getattr(metrics, "arrival_time", 0)
    latency = getattr(metrics, "first_token_latency", 0)
    require(arrival >= wall_start and latency > 0 and
            arrival - wall_start + latency <= duration, "invalid first-token timing")
    return arrival - wall_start + latency


def regenerate(snapshot, ids=None):
    started = time.monotonic()
    require(snapshot.name == REVISION and {p.name for p in snapshot.iterdir()} == set(FILES),
            "unexpected snapshot")
    for name, pin in FILES.items():
        sha = hashlib.sha256()
        with (snapshot/name).open("rb") as file:
            for chunk in iter(lambda: file.read(1024*1024), b""):
                sha.update(chunk)
        require(sha.hexdigest() == pin, "model dependency mismatch")
    require(version("vllm") == "0.23.0", "unexpected vLLM")
    import torch
    from vllm import LLM, SamplingParams
    require(torch.cuda.device_count() == 1 and torch.cuda.get_device_name(0) == "Tesla T4",
            "unexpected GPU")
    print("seed: dependencies verified; loading empty vLLM engine", flush=True)
    engine = LLM(model=str(snapshot.resolve()), dtype="float16", max_model_len=2048,
                 enforce_eager=True, gpu_memory_utilization=0.4, enable_prefix_caching=False,
                 max_num_seqs=1, disable_log_stats=False)
    loaded = time.monotonic()
    if ids is None:
        # Preflight uses no source data and its process exits before publication.
        print("seed: isolated engine startup passed", flush=True)
        return
    print("seed: engine loaded; starting generation", flush=True)
    called = time.monotonic()
    wall_start = time.time()
    outputs = engine.generate([{"prompt_token_ids": ids}],
                              SamplingParams(temperature=0, max_tokens=112, ignore_eos=True),
                              use_tqdm=False)
    finished = time.monotonic()
    require(len(outputs) == 1 and outputs[0].prompt_token_ids == ids
            and outputs[0].num_cached_tokens == 0, "unexpected prompt or cache reuse")
    new = list(outputs[0].outputs[0].token_ids)
    require(len(new) == 112, "incomplete continuation")
    first = first_token_s(outputs[0].metrics, wall_start, finished-called)
    return struct.pack("<128I", *ids[1920:], *new), dict(
        cold_setup_s=loaded-started, generation_s=finished-called,
        first_token_monotonic=called+first,
        cached_tokens=0, device=torch.cuda.get_device_name(0), vllm=version("vllm"))
