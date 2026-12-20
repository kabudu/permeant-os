"""Offline, empty-cache T4 replay. No incoming cache or prompt text."""
import hashlib
from importlib.metadata import version
import struct
import time

from seed_mlx import FILES, REVISION, require


def regenerate(snapshot, ids):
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
    engine = LLM(model=str(snapshot), dtype="float16", max_model_len=2048,
                 enforce_eager=True, gpu_memory_utilization=0.4, enable_prefix_caching=False,
                 max_num_seqs=1)
    loaded = time.monotonic()
    outputs = engine.generate([{"prompt_token_ids": ids}],
                              SamplingParams(temperature=0, max_tokens=112, ignore_eos=True),
                              use_tqdm=False)
    finished = time.monotonic()
    require(len(outputs) == 1 and outputs[0].prompt_token_ids == ids
            and outputs[0].num_cached_tokens == 0, "unexpected prompt or cache reuse")
    new = list(outputs[0].outputs[0].token_ids)
    require(len(new) == 112, "incomplete continuation")
    return struct.pack("<128I", *ids[1920:], *new), dict(
        cold_setup_s=loaded-started, generation_s=finished-loaded,
        cached_tokens=0, device=torch.cuda.get_device_name(0), vllm=version("vllm"))
