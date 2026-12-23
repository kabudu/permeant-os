"""Single-host Linux Ember qualification. Supply CLI, qualify binary and BF16 model."""
import json
import os
import platform
import random
import resource
import subprocess
import sys
from pathlib import Path


def run(*args):
    result = subprocess.run(args, env={"PATH": "/nonexistent"}, capture_output=True,
                            text=True, timeout=240)
    if result.returncode:
        raise RuntimeError((result.returncode, result.stdout, result.stderr))
    return json.loads(result.stdout)


def main():
    cli, qualify, weights, *previous = (str(Path(arg).resolve()) for arg in sys.argv[1:])
    if len(previous)>1:
        raise ValueError("supply at most one baseline CLI")
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        raise RuntimeError("requires Linux x86-64")
    reference = run(qualify, weights)
    print(json.dumps(reference), flush=True)
    if reference["matches"] != 9:
        raise RuntimeError("invalid fidelity")
    modes = ["mixed", "previous" if previous else "f32"]
    random.Random(20261221).shuffle(modes)
    for trial in range(1, 4):
        for mode in modes:
            flags = ["--f32"] if mode == "f32" else []
            binary = previous[0] if mode == "previous" else cli
            # Isolate ru_maxrss in a fresh parent for each measured process.
            pid = os.fork()
            if not pid:
                sample = run(binary, "ember-drill", "--weights", weights, *flags)
                sample.update(mode=mode, trial=trial,
                              peak_rss_bytes=resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss * 1024)
                print(json.dumps(sample), flush=True)
                if not (sample["first_id_verified"] and sample["source_fenced"]
                        and sample["duplicate_rejected"] and sample["exact_ids"] == 128
                        and sample["kv_transfer_bytes"] == 0 and sample["new_tokens"] == 112
                        and (sample["profile"] == reference["profile"]) == (mode != "f32")):
                    raise RuntimeError("recovery contract failed")
                os._exit(0)
            if os.waitpid(pid, 0)[1]:
                raise RuntimeError("trial failed")
        modes.reverse()


if __name__ == "__main__":
    main()
