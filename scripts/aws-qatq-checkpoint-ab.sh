#!/usr/bin/env bash
# Run both checkpoint representations against the same frozen source captures.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
runner="$root/scripts/aws-real-runtime-e2e.sh"
mode="${1:-preflight}"
case "$mode" in preflight|run) ;; *) printf 'usage: %s [preflight|run]\n' "$0" >&2; exit 2 ;; esac
parent="${PERMEANT_STATE_DIR:-$root/.permeant-e2e/checkpoint-ab}"
umask 077
mkdir -p "$parent"
run_dir="$(mktemp -d "$parent/pair.XXXXXX")"
run_dir="$(cd "$run_dir" && pwd)"
export PERMEANT_MIGRATION_TRANSPORT=production-wss
# Freeze and validate the same inputs before either trial provisions resources.
if [[ "$mode" == run ]]; then
  cp "${PERMEANT_CHECKPOINT_BASE_FIXTURE:?set the base fixture}" "$run_dir/base.json"
  cp "${PERMEANT_CHECKPOINT_TARGET_FIXTURE:?set the target fixture}" "$run_dir/target.json"
  cp "${PERMEANT_SOURCE_CONTINUATION_FILE:?set the target continuation}" "$run_dir/continuation.json"
  export PERMEANT_CHECKPOINT_BASE_FIXTURE="$run_dir/base.json"
  export PERMEANT_CHECKPOINT_TARGET_FIXTURE="$run_dir/target.json"
  export PERMEANT_SOURCE_CONTINUATION_FILE="$run_dir/continuation.json"
fi
preflight_failed=0
for format in v1 v2; do
  PERMEANT_TRANSFER_QUANTIZATION="qatq-checkpoint-$format" \
    PERMEANT_STATE_DIR="$run_dir/$format-preflight" bash "$runner" preflight || preflight_failed=1
done
if [[ "$preflight_failed" == 1 ]]; then
  printf 'Checkpoint preflight failed. Reports are under %s\n' "$run_dir" >&2
  exit 1
fi
if [[ "$mode" == preflight ]]; then
  printf 'Preflight verified both arms under %s\n' "$run_dir"
  exit 0
fi

for format in v1 v2; do
  PERMEANT_TRANSFER_QUANTIZATION="qatq-checkpoint-$format" \
    PERMEANT_STATE_DIR="$run_dir/$format" bash "$runner" run
  python3 - "$run_dir/$format/latest/state.json" <<'PYTHON'
import json
import sys

with open(sys.argv[1]) as state:
    if not json.load(state).get("cleanup_verified_at"):
        raise SystemExit(f"AWS cleanup was not verified for {sys.argv[1]}")
PYTHON
done

python3 - "$run_dir" "$root" <<'PYTHON'
from pathlib import Path
import json
import sys

run_dir, repo = map(Path, sys.argv[1:])
results = {}
states = {}
for mode in ("v1", "v2"):
    arm = run_dir / mode / "latest"
    state = json.loads((arm / "state.json").read_text())
    manifest = json.loads((repo / state["manifest"]).read_text())
    proof_lines = [line.removeprefix("Checkpoint proof: ") for line in
                   (arm / "migration.log").read_text().splitlines()
                   if line.startswith("Checkpoint proof: ")]
    if len(proof_lines) != 1 or manifest["success"] is not True:
        raise SystemExit(f"{mode} missing committed checkpoint proof")
    proof = json.loads(proof_lines[0])
    if proof["mode"] != f"qatq-checkpoint-{mode}" or (proof["delta_objects"] > 0) != (mode == "v2"):
        raise SystemExit(f"{mode} did not exercise the requested representation")
    horizons = json.loads((arm / "fidelity-horizons.json").read_text())
    results[mode] = {**proof, "exact_token_horizon": horizons["max_complete_exact_horizon"],
                     "migration_total_ms": manifest["total_time_ms"], "run_directory": str(arm.resolve())}
    states[mode] = state
for key in ("checkpoint_target_sha256", "checkpoint_base_sha256", "qatq_revision", "target_git_tree",
            "target_model_revision", "instance_type", "build_profile"):
    if states["v1"][key] != states["v2"][key]:
        raise SystemExit(f"trials differ in {key}")
if results["v1"]["raw_sha256"] != results["v2"]["raw_sha256"]:
    raise SystemExit("trials restored different tensor bytes")
if results["v2"]["frame_bytes"] >= results["v1"]["frame_bytes"]:
    raise SystemExit("delta trial did not reduce checkpoint frame bytes")
saved = results["v1"]["frame_bytes"] - results["v2"]["frame_bytes"]
report = {"trials": results, "qatq_revision": states["v1"]["qatq_revision"],
          "frame_bytes_saved": saved, "frame_reduction_percent": 100 * saved / results["v1"]["frame_bytes"]}
(run_dir / "checkpoint-ab.json").write_text(json.dumps(report, indent=2) + "\n")
print(run_dir / "checkpoint-ab.json")
PYTHON
