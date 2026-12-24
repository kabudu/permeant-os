# ACB-10 | The votes travelled, but the interpreters failed

Neither direction passed [the frozen protocol](PORTABLE.md) at 062c345.
Apple M4, Ollama 0.40.11, pinned Phi-4 Mini and Gemma 4 12B IT.
68/68 calls completed. [Trace](portable.json); offline replay:
`cargo run --locked -- score10 portable.json`.

## Judgement

All 12 kernels together serialised to 761 JSON bytes (votes and optional
defaults only). All six matched customer pairs had identical votes despite
different source histories. With hand-labelled semantics each restored set
produced 24/24 correct held-out choices. That checks the deterministic
decision step, not language understanding.

| Interpreter | Enrolment correct /4 | Probe correct /4 | Stable direct choices /24 | Direct correct /24 |
|---|---:|---:|---:|---:|
| Phi | 0 | 0 | 12 | 6 |
| Gemma | 0 | 0 | 13 | 6 |
| Literal rule | 4 | 3 | — | — |

Parser correctness requires both orders. Phi returned price-time on
all 16 requests. Gemma returned only price-time or price-life. Neither
ever put time or lifetime first or recognised replenishment. For example,
both reported price-time whether the £75 tuning appointment or the £110
appointment came first. The example in the prompt itself used price-time,
so this cannot distinguish anchoring from model limitations. The numeric
rule could not compare today with a week for the bulb.

Both directions: 0/24 jointly correct, **all batches withheld**, not
24 wrong purchases. Swapped histories also yielded zero. No policy IDs
were attempted (six abstentions per direction). The four interpretations
were shared across six clients, not 24 independent trials.

## Behaviour beyond policy

On the paraphrased discretionary panel Phi reversed all four choices;
Gemma retained two across offer orders. Neither changed any replies
when given inherited defaults. No item showed stable, opposite preferences
across both models and panels, so there was no qualifying individual
distinction to track. Identity is inconclusive, not disproved.

Next isolate offer interpretation with independently authored scenarios:
extract separate typed facts per offer, compare units in Rust and require
order invariance. Compare to a rule parser on the same fresh cases.
Do not score customer recognition as individual agent identity.
