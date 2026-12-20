"""Offline, empty-cache T4 replay. No incoming cache or prompt text."""
import hashlib
import json
import os
from pathlib import Path
import socket
import sys
from importlib.metadata import version
import struct
import time

from seed_mlx import CURSOR, FILES, REVISION, require


def first_token_s(metrics, wall_start, duration):
    """Only accept a first-token timestamp inside this generation call."""
    require(metrics is not None and not getattr(metrics, "is_corrupted", False),
            "missing or corrupt vLLM metrics")
    arrival = getattr(metrics, "arrival_time", 0)
    latency = getattr(metrics, "first_token_latency", 0)
    require(arrival >= wall_start and latency > 0 and
            arrival - wall_start + latency <= duration, "invalid first-token timing")
    return arrival - wall_start + latency


def load_engine(snapshot, *, adaptive=False):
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
    from vllm import LLM
    require(torch.cuda.device_count() == 1 and torch.cuda.get_device_name(0) == "Tesla T4",
            "unexpected GPU")
    print("seed: dependencies verified; loading empty vLLM engine", flush=True)
    engine = LLM(model=str(snapshot.resolve()), dtype="float16", max_model_len=2048,
                 enforce_eager=True, gpu_memory_utilization=0.4, enable_prefix_caching=adaptive,
                 **({"block_size": 16} if adaptive else {}),
                 max_num_seqs=1, disable_log_stats=False)
    return engine, time.monotonic()-started


def regenerate(snapshot, ids=None):
    engine, setup = load_engine(snapshot)
    if ids is None:
        # Preflight uses no source data and its process exits before publication.
        print("seed: isolated engine startup passed", flush=True)
        return
    output, metrics = generate(engine, ids)
    return output, dict(metrics, cold_setup_s=setup)


def generate(engine, ids, *, expected_cached=0):
    import torch
    from vllm import SamplingParams
    print("seed: engine loaded; starting generation", flush=True)
    called = time.monotonic()
    wall_start = time.time()
    outputs = engine.generate([{"prompt_token_ids": ids}],
                              SamplingParams(temperature=0, max_tokens=112, ignore_eos=True),
                              use_tqdm=False)
    finished = time.monotonic()
    require(len(outputs) == 1 and outputs[0].prompt_token_ids == ids
            and outputs[0].num_cached_tokens == expected_cached, "unexpected prompt or cache reuse")
    new = list(outputs[0].outputs[0].token_ids)
    require(len(new) == 112, "incomplete continuation")
    first = first_token_s(outputs[0].metrics, wall_start, finished-called)
    return struct.pack("<128I", *ids[1920:], *new), dict(
        generation_s=finished-called,
        first_token_monotonic=called+first,
        cached_tokens=outputs[0].num_cached_tokens, device=torch.cuda.get_device_name(0), vllm=version("vllm"))


def receive(conn, limit):
    with conn.makefile("rb") as stream:
        data = stream.read(limit + 1)
    require(len(data) <= limit, "oversized standby message")
    return data


def serve(snapshot, endpoint, *, ready_timeout=240):
    """One empty engine, one verified cursor. No authority or vault access."""
    require({name for _, name in socket.if_nameindex()} == {"lo"}, "network not isolated")
    try:
        os.listdir("private")
    except PermissionError:
        pass
    else:
        raise ValueError("standby can access the authority directory")
    engine, setup = load_engine(snapshot)
    with socket.socket(socket.AF_UNIX) as listener:
        # The runner uses the socket name as readiness. bind() alone is too early.
        pending = endpoint.with_suffix(".pending")
        require(not endpoint.exists(), "existing standby endpoint")
        listener.bind(str(pending))
        try:
            listener.listen(1)
            listener.settimeout(ready_timeout)
            pending.rename(endpoint)
            ready = time.monotonic()
            print("seed: passive engine ready", flush=True)
            conn, _ = listener.accept()
            with conn:
                conn.settimeout(60)
                raw = receive(conn, 7744)
                require(hashlib.sha256(raw).hexdigest() == CURSOR, "unexpected standby cursor")
                requested = time.monotonic()
                output, metrics = generate(engine, list(struct.unpack("<1936I", raw)))
                conn.sendall(output + json.dumps(dict(metrics, prewarm_s=setup,
                    standby_idle_s=requested-ready, vault_inaccessible=True)).encode())
        finally:
            pending.unlink(missing_ok=True)
            endpoint.unlink(missing_ok=True)


def request_standby(endpoint, ids):
    raw = struct.pack("<1936I", *ids)
    require(hashlib.sha256(raw).hexdigest() == CURSOR, "unverified standby input")
    with socket.socket(socket.AF_UNIX) as conn:
        conn.settimeout(90)
        conn.connect(str(endpoint))
        peer_pid = None
        if sys.platform == "linux":
            credentials = conn.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, struct.calcsize("3i"))
            peer_pid, uid, _ = struct.unpack("3i", credentials)
            require(uid == os.getuid(), "unexpected standby user")
        conn.sendall(raw)
        conn.shutdown(socket.SHUT_WR)
        response = receive(conn, 4096)
    require(len(response) > 512, "missing standby output")
    metrics = json.loads(response[512:])
    metrics["peer_pid"] = peer_pid
    require(metrics["cached_tokens"] == 0 and metrics["vault_inaccessible"] is True
            and metrics["device"] == "Tesla T4" and metrics["vllm"] == "0.23.0",
            "unexpected standby profile")
    return response[:512], metrics


if __name__ == "__main__":
    serve(Path(sys.argv[1]), Path(sys.argv[2]))
