# ACB-11 | Gemma recovered the facts; Phi did not

[Protocol](FACTUAL.md) frozen at b170cf0. Apple M4, Ollama 0.40.11,
Phi-4 Mini and Gemma 4 12B IT. All 56 requests completed. [Evidence](factual.json)
includes raw replies, request hashes and model pins. Replay offline with
`cargo run --locked -- score11 factual.json`.

## Judgement

| Interpreter | Exact offers /16 | Correct trade-offs /8 | Correct target choices /48 | Withheld /48 |
|---|---:|---:|---:|---:|
| Gemma using Phi's kernel | 16 | 8 | 48 | 0 |
| Phi using Gemma's kernel | 0 | 0 | 0 | 48 |
| Literal Rust rule, either kernel | 16 | 8 | 48 | 0 |

Neither direction passed. Both require the source and replacement to
make the correct choice on the same pair; joint and exact joint were
zero. Gemma recovered the archived policy, not Phi's live behaviour.
With hand-labelled inputs or the literal rule both kernels scored
48/48 versus 36/48 with swapped repeat policies. The 48 decisions reuse
eight pairs across six customers, not 48 independent trials.

Phi marked 15/16 offers as repeat orders (only four were). Eleven
responses failed field validation, including copied instruction text
in absent fields. The five remaining offers had correct quantities but
incorrect repeat flags. For example, both fans were marked as reorders;
the archive contains no repeat policy for delivery versus lifespan.
The kernel withheld the pair. A separate calculation initially omitted
that restriction; after correcting the check it agreed with the frozen
runner. No inference or scoring thresholds changed.

## Behavioural identity

Across four dimensions, Phi retained zero consistent preferences through
the first two panels. Gemma retained one (modernising language) and kept it
on the third. No dimension showed stable opposing preferences. Phi therefore
supplied no stable examples; Gemma supplied one. The eligible set was empty
in both directions, so neither transfer nor the synthetic imitation control
can establish identity. This is inconclusive, not evidence that identity
was lost.

## Implication

For this narrow grammar, typed facts or the literal parser suffice.
Next test independently authored inputs with absent, ambiguous and
conflicting fields. Keep unsupported offers uncommitted. For identity,
first establish repeatable differences across independently observed
histories under the same policy before attempting another handoff.
