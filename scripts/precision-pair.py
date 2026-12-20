"""Prepare and check the two arms of the pinned Qwen recovery drill."""
import hashlib
import json
from pathlib import Path
import struct
import sys


def pins():
    evidence = Path(__file__).resolve().parents[1] / "docs/native-kv-samples.jsonl"
    return json.loads(evidence.read_text().splitlines()[0])


def prepare(root):
    source = root / "checkpoint.capture.json"
    if source.stat().st_size != 23592984:
        raise ValueError("unexpected checkpoint size")
    raw = source.read_bytes()
    if (struct.unpack("<4s5I", raw[:24]) != (b"PKC1", 1, 24, 1920, 2, 64)
            or hashlib.sha256(raw).hexdigest() != pins()["bfloat16"]):
        raise ValueError("expected the pinned BF16 capture")
    # LE BF16 words occupy the high half of each widened F32 word.
    wide = bytearray(24 + 2 * (len(raw) - 24))
    wide[:24] = raw[:4] + struct.pack("<I", 3) + raw[8:24]
    wide[26::4], wide[27::4] = raw[24::2], raw[25::2]
    if hashlib.sha256(wide).hexdigest() != pins()["float32"]:
        raise ValueError("widened checkpoint differs from the independent F32 pin")
    for arm in ("bfloat16", "float32"):
        (root / arm).mkdir(mode=0o700)
    with (root / "float32/checkpoint.capture.json").open("xb") as out:
        out.write(wide)
    source.rename(root / "bfloat16/checkpoint.capture.json")


def placements(probe, arm):
    result = []
    blocks = [e for e in probe["events"] if e["event"] == "register_permeant_block"]
    if len(blocks) != 8:
        raise ValueError("expected eight restored blocks")
    for block in blocks:
        layers = sorted(block["written_layer_summaries"], key=lambda layer: layer["layer_index"])
        if [layer["layer_index"] for layer in layers] != list(range(24)):
            raise ValueError("missing or repeated layer")
        for layer in layers:
            p = layer["placement"]
            if (p["source"] != arm or p["destination"] != "float16"
                    or len(bytes.fromhex(p["sha256"])) != 32 or not layer["full_tensor_verified"]):
                raise ValueError("unverified placement")
            result.append((p["sha256"], p["rounded"]))
    return result


def compare(root):
    reports = {}
    baseline = None
    for arm, pin in pins().items():
        directory = root / arm
        report = json.loads((directory / "integrity-recovery.json").read_text())
        if (report["checkpoint_sha256"] != pin or report["exact_continuation_tokens"] != 128
                or report["reused_prefix_tokens"] != 1904 or not report["off_host_checkpoint_verified"]
                or not report["stale_source_write_rejected"] or not report["target_task_replay_rejected"]):
            raise ValueError("recovery evidence mismatch")
        actual = placements(json.loads((directory / "vllm-runtime-probe.json").read_text()), arm)
        if baseline is not None and actual != baseline:
            raise ValueError("FP16 device readbacks disagree")
        baseline = actual
        reports[arm] = report
    return {"arms": reports, "matching_fp16_layer_blocks": len(baseline),
            "rounded_values_per_arm": sum(n for _, n in baseline)}


if __name__ == "__main__":
    action, path = sys.argv[1:]
    if action == "prepare":
        prepare(Path(path))
    elif action == "compare":
        print(json.dumps(compare(Path(path)), indent=2))
    else:
        raise SystemExit("expected prepare or compare")
