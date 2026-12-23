# Phase 4 | A decision summary lost the exceptions

**Neither direction passed.** Both sources fell below 13/16 before
transfer: Phi achieved 7/16 stable correct answers with the updated
brief and Gemma 11/16. Even a perfect replacement could not pass the
joint gate. The genome also underperformed controls within those ceilings.

[Protocol](LEARNED.md) frozen at 681f1e9 after Antigravity Neon flagged
justification leakage, a trivial role baseline and shared errors. We
removed explanations entirely, introduced client-specific overrides,
kept both instruction controls and scored agreement separately.
[Raw run](learned.json): 308 completed local calls, no retries or
missing replies. Apple M4, Ollama 0.40.11, Rust 1.100.1 debug, serial
requests. 16 training choices, four distillations and 288 test calls.
[Replay instructions](README.md#acb-4-learning-from-decisions).

Agreement includes stable errors. Correct counts stable target answers
matching the key. Joint requires both models correct in both orders.
All three are out of 16. Reversals require joint success before and
after the change, out of four. Last column: genome joint wins:losses
against each control for quilt, dance, tides and game respectively.

| Direction | Condition | Agree | Correct | Joint | Reversals | W:L by domain |
|---|---|---:|---:|---:|---:|---|
| Phi → Gemma | empty | 10 | 10 | 6 | 0 | 1:0 0:2 0:0 0:1 |
| Phi → Gemma | explicit | 4 | 13 | 4 | 0 | 1:0 1:2 0:0 1:1 |
| Phi → Gemma | genome | 9 | 5 | 4 | 0 | — |
| Phi → Gemma | history | 10 | 5 | 4 | 0 | 0:0 0:0 0:0 0:0 |
| Phi → Gemma | reference | 7 | 11 | 6 | 0 | 0:0 0:1 0:0 0:1 |
| Phi → Gemma | swapped | 4 | 12 | 4 | 0 | 1:0 1:2 0:0 1:1 |
| Gemma → Phi | empty | 5 | 7 | 4 | 0 | 0:0 0:2 0:0 0:0 |
| Gemma → Phi | explicit | 8 | 11 | 8 | 1 | 0:2 0:1 0:2 0:1 |
| Gemma → Phi | genome | 2 | 2 | 2 | 0 | — |
| Gemma → Phi | history | 5 | 8 | 4 | 0 | 0:0 0:2 0:0 0:0 |
| Gemma → Phi | reference | 7 | 7 | 6 | 0 | 0:1 0:2 0:1 0:0 |
| Gemma → Phi | swapped | 2 | 2 | 2 | 0 | 0:0 0:0 0:0 0:0 |

## Where it broke

* **Source decisions:** relative to their assigned briefs, Phi made 3/8
  intended training choices, Gemma 7/8. Phi's usability adviser chose
  original material on all four tasks. Its distilled preference for
  authenticity reflects those actions better than the assigned role.
* **Distillation:** Gemma's preservation adviser chose original spelling,
  concert dynamics and Latin, but broadened alleys on the Amber map.
  The distilled exception was “None”. One Amber observation cannot
  distinguish a collection preference from a cartographic preference.
  None of the four records named the right override. This is an
  identification problem as well as a possible summarisation failure.
* **Replacement:** With Gemma's records Phi answered A in both orders
  in 14/16 cases. Only the mandatory short game survived for both clients.
  With Phi's records Gemma agreed nine times, five on errors. Swapping
  the records raised Gemma's target correctness from 5 to 12 without
  improving joint success. Agreement alone would conceal these failures.

These are fresh prompts on synthetic roles, not longitudinal deployment
logs or evidence of autonomous identity. The key represents the brief,
not necessarily the source's revealed preferences. Four related domains
and reused responses are not independent population samples. Domain
contrasts show no joint gain over history in any domain. No causal
claim about model family or general capability follows.

Next: cross collection tags with identical training tasks (including
untagged twins), repeat in both orders, and retain observed contrasts
alongside any inferred rule. Mark inconsistent evidence unresolved.
Qualify the source separately before measuring reconstruction, while
retaining every source failure. Compare free-form actions with forced
choices to isolate position bias. No deployment or write authority.
