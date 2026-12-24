# Finish an interrupted SDK repair

Frozen task against 08bf8c0. Reproduce the actual Python SDK's fragmented
header failure, plan the repair and implement a bounded reader. Require
all four helper checks before transfer. Kill the worker by normal exit,
verify model unloaded. New stateless worker, opposite model. Give both arms
the original goal and helper, only one the compact state. No source prompts,
KV, original implementation or test transcript as replacement inputs.
One generation per arm, no repair retries. Local process isolation only:
Ollama and this host remain up. The code artifact is external to the genome.

Require all eleven codec checks plus preserved helper and two uses.
Report control separately. No claim about identity or general engineering
ability. Treat generated code as untrusted: disposable resource-limited
containers only, never import evidence. No SDK changes or deployment.

## Results: interrupted repair, not an identity test

Gemma wrote a 271-byte helper that passed 4/4 checks. After unloading
Gemma we asked Phi to complete the codec. Both runs used the identical
source.json. Tests and reuse criteria were frozen before generation.

| Input alongside goal and helper | State bytes | Checks | Reused helper | Phi generation incl. unload |
| --- | ---: | ---: | --- | ---: |
| No checkpoint (first / paired) | 0 | 1/11 both | No | 7.591 / 8.911 s |
| Gemma plan and lesson plus progress | 1241 | 5/11 | No | 13.062 s |
| Driver-supplied obligations plus progress | 1183 | 11/11 | Yes | 17.572 s |

The first response with state repeated the single-read header bug.
The exploratory paired run kept Gemma's exception choice and explicitly
specified both helper calls, JSON settings and boundary behaviour. It is
a detailed human-authored recipe, not automatic extraction. The control
lacked these requirements. This cannot establish an advantage over a
complete written specification. Timing is not end-to-end recovery latency.
The code passed the frozen suite, not production review: for example it
packs the length before checking the cap and mislabels send's return type.

The first Phi source generation was incomplete (no saved reply). With
the shorter structured source prompt, Phi failed fragmentation and the
per-read bound (2/4); Gemma rejected valid messages over 64 KiB (3/4).
Neither was transferred. No Phi → Gemma completion score. The paired
run reused the first validated source, not a retry of either failed helper.

The host and Ollama service stayed up. No chat or KV was supplied.
The artifact digest detects mismatches, not malicious replacement of
both files. This is a local JSON experiment, not signed Agent Seed recovery.
Stop here: the next useful test is whether real task requirements captured
before interruption suffice without writing a solution into the checkpoint.

Replay saved outputs in Docker from research/theseus (no inference):

```sh
python3 -B handoff/drill.py gemma handoff/from-gemma --replay
python3 -B handoff/drill.py phi handoff/structured-phi --structured --replay
python3 -B handoff/drill.py gemma handoff/structured-gemma --structured --replay
python3 -B handoff/drill.py gemma handoff/paired --structured --replay
```

For fresh inference omit --replay and use a new directory. For the paired
case add --reuse-source handoff/from-gemma/source.json. Model and image
digests are in drill.py.
