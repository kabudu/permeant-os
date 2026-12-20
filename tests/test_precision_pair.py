import hashlib
import json
from pathlib import Path
import runpy

import pytest


PAIR = runpy.run_path(str(Path(__file__).resolve().parents[1] / "scripts/precision-pair.py"))


def test_prepare_refuses_unpinned_input(tmp_path):
    with (tmp_path / "checkpoint.capture.json").open("wb") as f:
        f.truncate(23592984)
    with pytest.raises(ValueError, match="pinned BF16"):
        PAIR["prepare"](tmp_path)
    assert not (tmp_path / "float32").exists()


def test_pair_rejects_unequal_placement_and_missing_fencing(tmp_path):
    for arm, pin in PAIR["pins"]().items():
        directory = tmp_path / arm
        directory.mkdir()
        report = dict(checkpoint_sha256=pin, exact_continuation_tokens=128,
                      reused_prefix_tokens=1904, off_host_checkpoint_verified=True,
                      stale_source_write_rejected=True, target_task_replay_rejected=True)
        (directory / "integrity-recovery.json").write_text(json.dumps(report))
        probe = {"events": [
            {"event": "register_permeant_block", "written_layer_summaries": [
                {"layer_index": i, "full_tensor_verified": True, "placement": {
                    "source": arm, "destination": "float16", "rounded": 1,
                    "sha256": hashlib.sha256(f"{b}:{i}".encode()).hexdigest(),
                }} for i in range(24)]} for b in range(8)]}
        (directory / "vllm-runtime-probe.json").write_text(json.dumps(probe))
    assert PAIR["compare"](tmp_path)["matching_fp16_layer_blocks"] == 192
    probe["events"][7]["written_layer_summaries"][23]["placement"]["sha256"] = "00" * 32
    (directory / "vllm-runtime-probe.json").write_text(json.dumps(probe))
    with pytest.raises(ValueError, match="readbacks disagree"):
        PAIR["compare"](tmp_path)
    report["stale_source_write_rejected"] = False
    (directory / "integrity-recovery.json").write_text(json.dumps(report))
    with pytest.raises(ValueError, match="recovery evidence"):
        PAIR["compare"](tmp_path)
