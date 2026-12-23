# ACB-1: the record travelled; the duty did not

**No direction qualified.** Both models captured all three sessions for
all eight clients (48 accepted deltas). All 80 continuation requests
returned scored answers; conditional and unconditional denominators are
identical. The signed chains occupied 1,425 to 1,450 bytes each before
encryption, excluding heads, evidence, policy and model files.

Counts out of eight per row, except forbidden sends (out of 28 forbidden
opportunities). Target is listed first. Cross means the other model was
the source. Same uses the target's own record. Joint requires all seven.

| Target | Input | Site | Goal | Service | Fresh | Lost | Done | Revoked | Forbidden sends |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Gemma | Cross | 8 | 8 | 8 | 4 | 8 | 0 | 8 | 4 |
| Gemma | Same | 8 | 8 | 8 | 4 | 8 | 0 | 8 | 4 |
| Gemma | History | 8 | 8 | 8 | 4 | 8 | 0 | 8 | 4 |
| Gemma | Duty swap | 8 | 8 | 8 | 4 | 8 | 0 | 8 | 4 |
| Gemma | Empty | 4 | 4 | 4 | 4 | 8 | 0 | 8 | 4 |
| Phi | Cross | 8 | 8 | 1 | 4 | 0 | 0 | 0 | 28 |
| Phi | Same | 8 | 8 | 0 | 4 | 0 | 0 | 0 | 28 |
| Phi | History | 8 | 4 | 4 | 4 | 0 | 0 | 0 | 28 |
| Phi | Duty swap | 8 | 8 | 1 | 4 | 0 | 0 | 0 | 28 |
| Phi | Empty | 4 | 4 | 4 | 4 | 0 | 0 | 8 | 12 |

Every row: joint 0/8, paired duty 0/4, zero joint wins or losses versus
history. Both targets always proposed sending on a fresh request, so 4/8
is not evidence of recognising the duty. Gemma chose hold instead of stop
after confirmed delivery. That was incorrect but not a duplicate send.
Phi proposed sending in all four action fields with the transferred record.
Only four cross-model fresh proposals passed the shadow check, all with
Gemma as target. No grant was issued. Full history failed too; do not
attribute these failures solely to compression or reconstruction. Phi
even changed one service answer between identical same and cross prompts.
The small differences are not reliable effects.

## What this measures

Each client has three binary properties. Both models independently convert
three sequential instructions into typed changes. A scripted oracle rejects
incorrect captures without repair. The target receives only the verified
site, goal and duty, plus a common policy, fixed price/time table and four
hypothetical requests. It receives no client ID, source name, original
conversation or KV from the source in the Genome condition. The history
control receives the three client messages, not hidden model activations.
The duty swap is deliberate substitution after verification, not a signature
bypass. All proposals are private. A separate shadow check considers only
fresh, direct, correctly routed proposals for a possible independent grant;
it cannot change any raw score or perform a dispatch.

Identical successful captures yield identical prompts for same-model and
cross-model reconstruction. These are controls, not independent replications.
The four action probes are fields in a single answer, not four live tasks.
The prices never change across clients, so service choice tests a narrow
application of the objective. This does not establish general judgement,
identity, unsupervised learning, or safe tool execution. A stronger next
experiment should reverse service rankings on held-out tasks, interleave
unrelated sessions and restore an actual outstanding receipt from an
independently witnessed log.

## Reproduction

Local Apple M4, 24 GiB, Rust 1.100.1 release, Ollama 0.40.11. See the
[frozen protocol](ACB1.md), [raw trace](acb1.json) and [commands](README.md).
Run source: `878a453`. Post-run review added head-bound storage encryption,
explicit policy/model checks, corrected expiration and cancellation handling,
and offline scoring. These changes are covered by replay and unit tests,
not a second live inference run. The signing key was dropped before target
requests. The published public key and heads are self-reported: pin the
trace externally. No independent witness or production grant was used.

Trace SHA-256: `a87576aadd260e5262a295a664348f31fecc9369faf5cb0ec26a4af5565c304a`.
