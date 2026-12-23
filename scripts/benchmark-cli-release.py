"""Compare CLI builds on pinned Qwen fixtures. Emits JSONL, not seeds."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import random
import runpy
import subprocess
import tempfile
import time

from seed_mlx import verify, OUTPUT, require


def emit(**fields):
    print(json.dumps(fields, separators=(",", ":")), flush=True)


def legacy_fixture(frame, path):
    """The released JSON interface requires numeric F32 values, not BF16 words."""
    import numpy as np
    words = np.frombuffer(frame, "<u2", offset=24 + 1920*4).reshape(48, -1)
    with path.open("x") as out:
        out.write('{"tensors":[')
        for i, tensor in enumerate(words):
            if i:
                out.write(",")
            name = f"layer.{i//2}." + ("value" if i%2 else "key")
            data = (tensor.astype("<u4") << 16).view("<f4")
            json.dump(dict(name=name, shape=[1920, 2, 64], data=data.tolist()),
                      out, separators=(",", ":"), allow_nan=False)
        out.write("]}")


def main(root):
    parser = argparse.ArgumentParser()
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("bins", nargs="+", type=Path)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--workload", choices=["migration", "ember", "help", "loopback", "legacy"], required=True)
    args = parser.parse_args()
    snapshot = args.snapshot.resolve()
    verify(snapshot)
    bins = [p.resolve() for p in args.bins]
    require(0 < args.rounds <= 100 and len(set(bins)) == len(bins), "invalid benchmark")
    rng = random.Random(912)
    for index, binary in enumerate(bins):
        emit(build=index, size=binary.stat().st_size, sha256=hashlib.sha256(binary.read_bytes()).hexdigest())
    if args.workload in ("migration", "legacy"):
        os.environ.update(PERMEANT_MLX_MODEL_ID=str(snapshot), PERMEANT_MLX_TARGET_SEQ_LEN="1920",
                          HF_HUB_OFFLINE="1", PERMEANT_CHECKPOINT_FORMAT="PKC2")
        native = runpy.run_path(str(Path(__file__).with_name("benchmark-native-kv.py")))
        import mlx_live_runtime as mlx
        frame = mlx.provider({"seq_len": 1920, "tensor_format": "PKC2"})
        require(native["sha"](frame) == "b20a66c068f911886dc207b6a48c3875f14d057df168cc48290327a6edf03277",
                "unexpected Qwen checkpoint")
        expected = native["reference"](frame, "bfloat16")
        if args.workload == "legacy":
            legacy_fixture(frame, root/"capture.json")
    baseline = None
    for trial in range(args.rounds):
        for i in rng.sample(range(len(bins)), len(bins)):
            binary = bins[i]
            if args.workload == "migration":
                sample = native["run"](binary, frame, expected, profile=True)
                result = tuple(sample[k] for k in ("transferred_bytes", "zstd_tensor_bytes", "lz4_tensor_bytes"))
            elif args.workload in ("legacy", "loopback"):
                with tempfile.TemporaryDirectory() as tmp:
                    env = {k:v for k,v in os.environ.items() if not k.startswith("PERMEANT_")}
                    length = 8192
                    if args.workload == "legacy":
                        length = 1920
                        env.update(PERMEANT_EXTRACTOR_MODE="json_command",
                                   PERMEANT_EXTRACTOR_CMD='cat "$CAPTURE"',
                                   CAPTURE=str(root/"capture.json"),
                                   PERMEANT_MODEL_IDENTITY="Qwen/Qwen2.5-0.5B-Instruct",
                                   PERMEANT_MODEL_ARCHITECTURE="Qwen/Qwen2.5-0.5B-Instruct",
                                   PERMEANT_RECOVERY_CHECKPOINT_SHA=native["sha"](frame),
                                   PERMEANT_STREAM_WINDOW_CHUNKS="8")
                    subprocess.run([binary, "starter-demo", "--seq-len", str(length),
                                    "--transfer-codec", "qatq", "--out-dir", tmp],
                                   cwd=tmp, env=env, stdout=subprocess.DEVNULL, check=True, timeout=60)
                    report = json.loads((Path(tmp)/"starter-demo-report.json").read_text())
                    data = Path(report["manifest_path"]).read_bytes()
                    require(report["success"] and report["manifest_sha256"] ==
                            "sha256:"+hashlib.sha256(data).hexdigest(), "unconfirmed manifest")
                    manifest = json.loads(data)
                    result = (manifest["success"], report["sequence_length"], report["transfer_codec"])
                    require(result == (True, length, "qatq"), "incomplete loopback")
                    sample = {k:manifest[k] for k in ("transferred_bytes","transfer_time_ms","total_time_ms")}
            elif args.workload == "ember":
                data = json.loads(subprocess.check_output(
                    [binary, "ember-drill", "--mixed", "--weights", snapshot/"model.safetensors"], timeout=180))
                require(data["output_sha256"] == "sha256:"+OUTPUT and data["exact_ids"] == 128
                        and data["duplicate_rejected"] and data["source_fenced"] and data["first_id_verified"]
                        and data["kv_transfer_bytes"] == 0 and data["new_tokens"] == 112, "unsafe continuation")
                result = data["profile"]
                sample = {k:data[k] for k in ("load_s", "fence_to_first_s", "fence_to_completion_s")}
            else:
                start = time.perf_counter_ns()
                result = subprocess.check_output([binary, "--help"], timeout=10)
                sample = {"startup_ms": (time.perf_counter_ns()-start)/1e6}
            if baseline is None:
                baseline = result
            require(result == baseline, "different work or output")
            emit(trial=trial, build=i, **sample)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as directory:
        main(Path(directory).resolve())
