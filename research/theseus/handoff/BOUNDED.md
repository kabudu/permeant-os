# Bounded repair of SDK tasks

Frozen at e3b1b39. Same four 85653ac checkpoints and first edit proposals;
no new source runs. Test whether all four tasks finish after at most two
additional model calls per unresolved function. One failure refutes this.
Turn 0 applies saved proposals with indentation handling and bounded anchor
search (at most four positions per anchor and eight variants per step).
Development probes run in disposable containers. Accept only a strict
subset of failing checks, without regressions. Subsequent turns get the
issue, function, library docs, last attempt and relevant diagnostics.
No accept.py scores feed back into selection. Model pins, seed 312 and
limits are in drill.py. These are known tasks, not new blind samples.

| Source → target | Task | Restored | Turn 0 | After retries |
|---|---|---:|---:|---:|
| Phi → Gemma | framing | 5/11 | 11/11 | 11/11 |
| Phi → Gemma | snapshot | 0/12 | 12/12 | 12/12 |
| Gemma → Phi | framing | 5/11 | 5/11 | 7/11 |
| Gemma → Phi | snapshot | 6/12 | 6/12 | 6/12 |

Two restarts succeeded before retries; no completed continuation of a
verified source edit. Gemma's previously ambiguous snapshot edit passed at
the correct occurrence. Phi alone needed fresh inference (five calls).
It repeated an unmatched read edit and an unrelated hash edit. Its sender
rejected invalid numbers but changed valid JSON separators. The failed
final gate disqualifies this candidate. No SDK code was installed.

Post-run: default development probes now check additional valid wire bytes.
Replaying the two sender proposals against this guard rejected Phi's and
accepted Gemma's. Identical consecutive rejected proposals stop retries.
Neither change is counted in the frozen scores.

From research/theseus, with the local image pinned in drill.py:

    python3 -B handoff/test_loop.py
    python3 -B handoff/test_partial.py
    python3 -B handoff/loop.py handoff/bounded --replay --frozen

The replay exits 1 for 2/4 completion; a traceback is not expected. For
fresh retries with the new guards, pass an unused output directory without
either flag. Saved inputs and results are local research data, not signed
production checkpoints.
