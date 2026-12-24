# Uninterrupted SDK capability control

| Target | Task | Native | Recovered | Already passing at restore |
|---|---|---:|---:|---:|
| Phi | Framing | 7/11 | 7/11 | 5/11 |
| Phi | Snapshot | 0/12 | 6/12 | 6/12 |
| Gemma | Framing | 11/11 | 11/11 | 5/11 |
| Gemma | Snapshot | 12/12 | 12/12 | 0/12 |

No native pass was lost in recovery. Phi failed the same fragmented reads
and valid encoding check natively. On snapshots the six gained checks
were all inherited from Gemma. Neither run completed that assignment with
Phi as target. Gemma completed both assignments without retries but neither
restored any verified Phi edits. All 12 matching prompt hashes yielded
identical replies across runs; this is a controlled comparison, not 12
independent successes. The results implicate the model-plus-editing setup
on these tasks, not necessarily the model alone. To test continuation,
choose targets that pass independently and require actual source progress.

Protocol frozen at db5b32c; comparison against the archived bounded run
(3cd85e9). Question: did the recovered target fail any task it can finish
from scratch? A native full pass paired with a recovery failure is a
counterexample to parity. Require 11/11 for framing and 12/12 for snapshots.
Also compare individual checks, including regressions and inherited passes.

Each pinned model starts both full tickets on the original SDK with an
empty edit history. One driver retains working state and the same model
stays resident. There is no checkpoint input, other model, or interruption.
As in recovery the driver dispatches one issue clause per function in sorted
order, not a single free-form prompt. Calls use separate prompts; residency
does not give a new request conversational history. Same model pins, seed
312, temperature 0, development probes, edit search and up to two retries
per unresolved function. No newer duplicate-stop or compatibility guards:
they would change the comparison. Final scores are unavailable to the model.
The original runs used separate generation processes with unload between
calls; do not compare latency here.

Reproduce from research/theseus using the local image pinned in drill.py:

    python3 -B handoff/native.py handoff/native --replay
    python3 -B handoff/loop.py handoff/bounded --replay --frozen
    python3 -B handoff/compare_native.py

The second command exits 1 for the recorded two incomplete tasks. For fresh
native inference use a new directory without --replay. The comparator reads
the archived directories. The two tasks are previously seen, not independent
samples of general coding ability. Do not treat checks as independent trials.
