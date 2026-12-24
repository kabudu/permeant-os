# ACB-12 | One extra pair resolved; no identifiable reviewers

[Protocol](ADAPTIVE.md) frozen at 59de758 after Neon review. Apple M4,
Ollama 0.40.11, Phi-4 Mini and Gemma 4 12B IT. 104/104 requests completed.
[Trace and queues](adaptive.json). Replay with
`cargo run --locked -- score12 adaptive.json`.

## Quotes

| Route | Plain /8 | Applicable chosen /8 | Wrong choice | Withheld /8 | Trap accepts /4 | Exact decisions /48 |
|---|---:|---:|---:|---:|---:|---:|
| Rust alone | 8 | 0 | 0 | 8 | 0 | 24 |
| Rust + Phi | 8 | 0 | 0 | 8 | 0 | 24 |
| Rust + Gemma | 8 | 3 | 0 | 5 | 0 | 30 |

Neither fallback reached six. Phi answered A 22 times and B twice;
reversal rejected all selections. Gemma resolved the binding quote,
applicable address and signed renewal. Only the first two formed a pair.
That one pair accounted for all six additional customer decisions.
Swapping repeat-order policies reduced exact-input correct choices to
18 and 24 respectively. Plain cases bypassed inference. Zero errors on
four traps is not a safety guarantee: consistent but mistaken selections
can still pass both orders. No purchase was executed.

## Short-session behavioural study

| Model | Transport | Recovery | Ember | Unique enrolments /4 | Later IDs /8 |
|---|---:|---:|---:|---:|---:|
| Phi | 3 | 5 | 5 | 0 | 0 |
| Gemma | 14 | 16 | 12 | 0 | 0 |

First three columns count stable queued checks out of 16 per window,
not distinct findings. All identification attempts abstained. Reset and
swapped histories also scored zero. Phi had no complete starting profile;
Gemma's three complete profiles all prioritised function contracts, error
propagation, buffer sizing and local bindings. All four Gemma agents
subsequently converged on that combination for integrity recovery.

The [index](review-sites.json) was checked against the three Git revisions.
These were real review queues from patch excerpts, not completed code
reviews. From first to last review response: 51 seconds for Phi and 208
seconds for Gemma. Commit age does not measure agent age. The study could
not establish initial distinctiveness, so it cannot estimate persistence.
For a longer study use consented, independently timestamped decisions
from recurring work with matched information and enough overlap to
establish baseline differences before measuring retention.
