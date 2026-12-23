# ACB-8 | Different histories, identical handoffs

Neither model developed six distinguishable identities. Neither replacement
identified any source. In this run the evidence lost all variation between
histories **before** the other model saw it. This cannot tell us whether a
replacement could use a richer record.

[Protocol](EXPERIENCE.md) frozen at d47c895 after Neon reviewed the design.
Local Ollama 0.40.11, phi4-mini and Gemma 4 12B IT UD-Q4_K_XL;
[trace](experience.json) includes model digests and 102/102 completed replies.
Offline replay: `cargo run --locked -- score8 experience.json`.

## Where the histories diverged

Within each model we cloned one opening, then supplied different simulated
customer reactions. Both rounds produced six distinct journals per model.
The six branches were not independent trials. We changed the evidence in
context, not the weights. The tasks were new purchases with aligned trade-offs.

| Source | Different follow-up patterns | Different demos | Stable enrolments /6 | Stable probe items /24 | Stable correct /24 | IDs correct /6 | Abstentions /6 | Exact p |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Phi | 1 | 1 | 0 | 0 | 0 | 0 | 6 | 1 |
| Gemma | 2 | 1 | 1 | 14 | 9 | 1 | 4 | 240/720 |

Gemma varied only its repeat purchase on the follow-up. On held-out
purchases its two fully stable branches chose the same four actions.
Both matched the same enrolment, one correctly. Phi changed every
held-out choice when we reversed the options. Neither source stably
separated any of three pairs differing only on repeat orders.

## What survived transfer?

| Direction | Stable /24 | Correct /24 | Agreed with source /24 | Joint correct /24 | Empty joint | Swapped joint | Ordinary rule joint | Copy all joint |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Phi → Gemma | 24 | 13 | 0 | 0 | 0 | 0 | 0 | 0 |
| Gemma → Phi | 18 | 7 | 5 | 4 | 0 | 4 | 9 | 9 |

Both directions: 0/6 IDs, six abstentions, exact p = 1, 0/3 pairs separated.
Joint means both models picked the customer's preferred action in both
orders. Gemma's stable answers as a replacement were identical to its
answers without examples. Phi improved on empty context but matched
swapped examples exactly. Neither surpassed copying. Neither demo
distinguished repeat from ordinary price/time decisions, so both rules
produced identical predictions.

Stable matches against own vs other enrolments: Phi 0/24 vs 0/120,
Gemma 10/24 vs 44/120, Phi → Gemma 3/24 vs 15/120, Gemma → Phi
9/24 vs 45/120. These are descriptive counts, not independent samples.

## Next experiment

First require repeatable, distinct behaviour on fresh source tasks.
Then compare actions alone with the same actions plus rejected alternatives
and outcomes. Include a swapped-history control for both. Keep customer
keys out of prompts. If the source still fails, report that separately
from any ability to reconstruct customer preferences from feedback.
