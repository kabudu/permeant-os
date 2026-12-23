# ACB-5 | Structured evidence preserved conflicts but did not improve transfer

Neither direction qualified. The primary ledger and flat text passed
exactly the same joint cases. Even swapping clients preserved the total
joint score in each direction. Do not use this memory to authorise actions.

## Source check

Gemma met its assigned brief on all twelve capture pairs (six per adviser),
but only 10/16 held-out reference cases. Phi met it on 5/12 capture
pairs and 7/16 reference cases. Its preservation adviser chose convenience
in every capture, consistently but incorrectly outside Amber. Its usability
adviser had three order conflicts. The source gate required all capture
pairs and 13/16 reference cases. Both joint ceilings fell below threshold;
all cases are shown anyway.

## Paired results

Stable, missing, agreement, target correct and joint correct are out of 16.
Agreement includes shared errors. Reversals require both halves right for
both models (out of four). Collections and requirements each count joint
successes out of eight including ordinary twins. W:L compares genome joint
wins and losses against each row by quilt, dance, tides and game.
Explicit means curator labels added to the raw ledger; reference means
full updated instructions. Swapped reuses the opposite client's ledger.

| Direction | Arm | Stable | Missing | Agree | Correct | Joint | Reversals | Collections | Requirements | W:L |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---|
| Phi → Gemma | empty | 4 | 0 | 4 | 3 | 3 | 0 | 0 | 3 | 0:0 1:0 2:0 0:1 |
| Phi → Gemma | explicit | 15 | 0 | 11 | 6 | 5 | 0 | 1 | 4 | 0:0 0:0 0:0 0:0 |
| Phi → Gemma | genome | 11 | 0 | 9 | 6 | 5 | 0 | 1 | 4 | — |
| Phi → Gemma | history | 13 | 0 | 9 | 6 | 5 | 0 | 1 | 4 | 0:0 0:0 0:0 0:0 |
| Phi → Gemma | reference | 10 | 0 | 4 | 10 | 4 | 0 | 1 | 3 | 0:0 0:0 0:0 2:1 |
| Phi → Gemma | swapped | 11 | 0 | 5 | 9 | 5 | 0 | 1 | 4 | 0:1 1:0 0:0 0:0 |
| Gemma → Phi | empty | 12 | 0 | 4 | 7 | 4 | 0 | 0 | 4 | 0:0 0:0 0:3 0:0 |
| Gemma → Phi | explicit | 8 | 0 | 1 | 4 | 1 | 0 | 0 | 1 | 0:0 0:0 0:0 0:0 |
| Gemma → Phi | genome | 7 | 0 | 1 | 4 | 1 | 0 | 0 | 1 | — |
| Gemma → Phi | history | 7 | 0 | 1 | 4 | 1 | 0 | 0 | 1 | 0:0 0:0 0:0 0:0 |
| Gemma → Phi | reference | 14 | 0 | 4 | 7 | 4 | 0 | 1 | 3 | 0:0 0:1 0:2 0:0 |
| Gemma → Phi | swapped | 7 | 0 | 1 | 4 | 1 | 0 | 0 | 1 | 0:0 0:0 0:0 0:0 |

## What changed

* With Gemma's ledger Phi followed the first position twice in four
  cases and the second twice in five. Phase 4 saw 14 first-position
  pairs. Different wording, grammar and evidence prevent attribution.
  With Phi's ledger Gemma followed the second position twice in five
  cases. Exact text does not remove order effects.
* With raw memory Gemma got 2/4 original collection changes and 1/4
  renamed changes correct; Phi got 0/4 on both. With the full brief
  Gemma went from 3/4 to 2/4 and Phi from 1/4 to 0/4. The mappings
  were supplied, not discovered. The free choice of alias text and
  small related sample preclude generalisation.
* Even on a perfect capture, the original model can miss the application
  of its own policy. Next isolate the decision interface: evaluate
  single proposed actions independently against the same brief before
  comparing additional memory formats. Require exactly one supported
  action or abstain. Keep refusals in the denominator.

[Pre-run design](MEMORY.md) and runner frozen at be66e89 after Neon review.
[Trace](memory.json): 48 capture, 288 primary and 32 alias calls, all
complete. Apple M4, Ollama 0.40.11, Rust 1.100.1 debug. [Offline replay](README.md#acb-5-structured-behavioural-memory)
rebuilds prompts and derived records. No weights or production state changed.
