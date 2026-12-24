# ACB-9 | The feedback survived; the behaviour did not reliably follow

Neither direction passed [the frozen criteria](EXPERIENTIAL.md) at
4fbbdb7. Local Apple M4, Ollama 0.40.11, phi4-mini and Gemma 4 12B IT
UD-Q4_K_XL. All 162 calls completed. [Trace and pins](experiential.json).
Replay offline: `cargo run --locked -- score9 experiential.json`.

Each model produced six different genomes. Across the 24 comparisons,
Phi went from rejected to accepted 11 times and the reverse 7 times;
Gemma did so 8 and 8 times. These are descriptive transitions between
different offers, not evidence that feedback caused learning.

## Unseen purchases

Scores out of 24. A choice counts only if it survives reversing the
offers. Source and target both use the same genome. Joint means both
are stably correct. Agreement also counts shared errors.

| Direction | Source stable | Source correct | Target stable | Target correct | Agreement | Joint | IDs /6 |
|---|---:|---:|---:|---:|---:|---:|---:|
| Phi → Gemma | 2 | 2 | 15 | 8 | 0 | 0 | 0 |
| Gemma → Phi | 14 | 10 | 3 | 2 | 2 | 2 | 0 |

Neither source could reach the 18 joint threshold even with a perfect
target. All source and transfer ID attempts abstained (exact p=1).
Phi had no fully stable enrolments. Gemma had four but all four had
the same signature. No source or replacement separated any twin pair.
For example, Gemma as replacement chose the cheaper envelope reorder
for all six customers; only three wanted that. No stable shared errors
were observed, but there was very little agreement of any kind.

## Controls

Stable correct / jointly correct, each out of 24, always against the
same genome-conditioned source.

| Direction | Genome | Raw journal | Actions | Empty | Twin swap | Tally |
|---|---:|---:|---:|---:|---:|---:|
| Phi → Gemma | 8 / 0 | 6 / 0 | 4 / 0 | 4 / 0 | 8 / 0 | 24 / 2 |
| Gemma → Phi | 2 / 2 | 1 / 1 | 0 / 0 | 0 / 0 | 2 / 2 | 24 / 10 |

Raw source accuracy was 3/24 for Phi and 7/24 for Gemma. Small target
gains over raw context did not beat swapped evidence. The tally can
decode all preferences because feedback is binary, deterministic and
the scorer supplies the alignment of new options. It does not interpret
unseen language or reproduce an agent. The result is limited to one
synthetic run with shared starts, not independent samples of agents.

Next isolate language interpretation: ask a model to describe the
trade-offs without seeing the customer, then apply the evidence to
those descriptions. Compare against hand-aligned tallies and direct
choices. Evaluate individual behaviour separately with multiple agents
serving the same preference profile.
