# ACB-6 | Evaluating one action at a time helped Phi only

The [predeclared test](INDEPENDENT.md) required two more correct decisions
in each direction. It failed. Relative to [ACB-5](MEMORY-RESULTS.md):

* **Gemma → Phi:** 4 to 9 correct out of 16. Three gains in dance,
  two in tides, no losses. The wrong client's ledger still scored 8.
* **Phi → Gemma:** 6 to 5 correct. One loss in quilt, no gains.
  Gemma did better with no ledger (7) or the wrong one (9).

Neither source qualified. Fresh full-brief correctness was 6/16 for
Phi and 10/16 for Gemma. No arm achieved a joint reversal (0/4).
With Gemma as source, joint success rose from 1 to 7, but only to 4
if the source answers are fixed at Phase 5. With Phi as source it stayed
at 5 either way. Swapping clients matched both fresh joint totals.

## Decisions, including every abstention

Coverage counts exactly one endorsement and one rejection. Both/neither
count abstentions. All 200 calls completed with valid verdicts.
Correct = target matches key, agree = same resolved choice as fresh
source (including errors), joint = both correct, fixed = joint with
old source. All counts out of 16 except holdout (target correct / 4).
Reference uses the full brief, swapped the other client's ledger.

| Direction | Arm | Coverage | Both | Neither | Correct | Agree | Joint | Fixed | Holdout |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Phi → Gemma | empty | 10 | 0 | 6 | 7 | 6 | 5 | 5 | 2 |
| Phi → Gemma | genome | 10 | 0 | 6 | 5 | 6 | 5 | 5 | 2 |
| Phi → Gemma | reference | 10 | 4 | 2 | 10 | 6 | 6 | 6 | 3 |
| Phi → Gemma | swapped | 10 | 0 | 6 | 9 | 5 | 5 | 6 | 2 |
| Gemma → Phi | empty | 8 | 0 | 8 | 7 | 6 | 6 | 3 | 2 |
| Gemma → Phi | genome | 13 | 2 | 1 | 9 | 7 | 7 | 4 | 2 |
| Gemma → Phi | reference | 7 | 0 | 9 | 6 | 6 | 6 | 3 | 1 |
| Gemma → Phi | swapped | 13 | 2 | 1 | 8 | 7 | 7 | 3 | 2 |

On the new casting pair both replacements chose the shallow recess when
the cutter depth was limited, but neither resolved the ordinary case
for either client. Phi endorsed both, Gemma neither. Empty context
also got both depth-limited cases right. The constraint alone sufficed.

## Scope and reproduction

Antigravity Neon flagged absolute plausibility and abstention bias before
testing. The frozen protocol counts all abstentions as misses and keeps
the new holdout separate. No forced tiebreak. These paired cases reuse
the same old observations; this is not a randomised comparison against
a simultaneous paired-choice run. The prompt, answer format and resolution
rule changed together. Four matched domains do not support general claims.

[Trace](independent.json) · [Offline replay](README.md#acb-6-independent-action-evaluation).
Frozen at d67b5b6, Apple M4, Ollama 0.40.11, Rust 1.100.1 debug.
Object-only parser hardening during inference did not exclude any reply.
No production authority. Before further interface experiments, establish
that the original agents reliably distinguish the clients on matched
tasks and that correct records beat swapped records.
