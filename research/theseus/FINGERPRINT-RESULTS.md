# ACB-7 | Stable preferences are not unique fingerprints

Neither cross-model direction passed. All 32 cross-model queries abstained.
This did not measure migration: both models received equivalent synthetic
briefs. The task was to recover a profile ID using only aligned decisions.

## Consistency under option reversal

| Model | All /216 | Simple /72 | Aligned /72 | Conflicting /72 | Fully stable enrolments /8 |
|---|---:|---:|---:|---:|---:|
| Phi | 93 | 35 | 32 | 26 | 0 |
| Gemma | 187 | 67 | 70 | 50 | 2 |

Gemma reproduced the assigned simple preference in both orders on 66/72
items; Phi did so on 26/72. On the held-out panels Gemma had 5/16
fully stable signatures. Phi had 2/16, both identical in the first
held-out panel. A single flip disqualifies the whole signature under
the predeclared strict rule. Stability is across option order, not time.

## Distinctiveness and identification

Rows run from enrolment to probe. Same, other and neighbour count stable
equal decisions across different domains. Neighbours differ by one trait.
Both sides must survive reversal; disagreements and unstable answers
contribute zero. These are not accuracy rates against an answer key.

| Direction | Same /144 | Other /1008 | Neighbour /432 | IDs correct /16 | Attempted /16 | Three-bit /16 | Paired items only /16 | Single orders /16 | Exact p |
|---|---:|---:|---:|---:|---:|---:|---:|---|---:|
| Phi → Phi | 4 | 16 | 9 | 0 | 0 | 2 | 0 | 2, 0 | 1 |
| Gemma → Gemma | 102 | 347 | 210 | 2 | 3 | 10 | 2 | 9, 9 | .0357 |
| Phi → Gemma | 8 | 23 | 15 | 0 | 0 | 10 | 0 | 2, 0 | 1 |
| Gemma → Phi | 50 | 281 | 131 | 0 | 0 | 2 | 0 | 1, 2 | 1 |

Gemma shows separation within model (70.8% vs 34.4%). Its three simple
choices identify more profiles than strict matching, though that baseline
requires only three stable items. No evidence here for reliable recognition
beyond the brief. The same-model tests are descriptive, not primary.

Phi → Gemma: 11 unstable probes, four ties and one unstable winner.
Gemma → Phi: 14 unstable probes and two ties. A separate distance calculation
confirmed the predictions and agreement totals. In particular, no Phi
enrolment could pass regardless of replacement quality.

[Protocol](FINGERPRINT.md) frozen at cc4851b after Neon review.
[Trace](fingerprint.json): Apple M4, Rust 1.100.1 debug, Ollama 0.40.11,
96 valid requests, 864 decisions, no retries. See [offline replay](README.md#acb-7-behavioural-fingerprinting).
The classifier used no IDs or model names as inputs, but the alignment of
trade-offs was specified by the authors. Nine answers in one batch are
dependent. A next experiment should isolate conflicts in separate requests
and include multiple agents with identical briefs but different observed
histories before claiming individuality.
