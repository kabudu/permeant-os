# Deliberium Ember: elimination gate (before timing)

Do not split until every necessary condition passes. First test whether
the embedded decoder earns a place. Compare a single greedy routing token
on 30 synthetic support tickets (10 renewal, 10 delivery, 10 access).
Inputs include a 1,920-token history, deliberately repetitive archived
filler, independently labelled before inference. No live effects.
Compare exact model IDs, correctness and correct responses within 5 s,
not fastest wrong answer. Classify all non-labels as misses. Compare a
literal keyword baseline too. This is a small screening set, not a claim
that all classification requires neural inference.

One M4, matched local pinned Qwen BF16 weights, one request at a time,
seed 312. Six fresh process triples, two per category. Then 30 resident
triples with a separate warm-up. Randomise engine order per case. Compare
release Ember mixed CPU against embedded MLX CPU and MLX GPU (primary).
Include process startup through observed output on cold trials; exclude
tokenisation throughout. Resident trials rebuild KV. Record peak process
RSS, not GPU allocations. Cap each request at 30 s. Capture errors.
No cold filesystem assumption. No model tuning or retries.

Necessary gates: identical IDs to GPU on all measured cases, at least
27/30 correct resident, more correct resident decisions than literal
rules, at least 20% lower paired median elapsed time than CPU MLX warm
and GPU restart cold, no decrease in timely correct counts against
either, and CPU process peak RSS below 2 GiB. Time ratios require all
pairs. Report medians and ranges; no tail inference. Stop on a failed
necessary gate. Only if passed, progress to the independent disconnection,
resource-constrained and actual handback qualification in EMBER.md.
