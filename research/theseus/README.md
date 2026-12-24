# Project Theseus | Agent Continuity Benchmark

## [Observatory](OBSERVATORY.md)

Capture coded decisions, corrections, delayed outcomes and preferences
from consenting workloads on your own machine. Off by default. See the
[setup and event contract](OBSERVATORY.md) for the CLI and Python hook.

## ACB-12: deterministic routing and reviewer histories

[Protocol](ADAPTIVE.md) · [Results](ADAPTIVE-RESULTS.md) · [Runner](src/experience/portable/factual/adaptive.rs)

```sh
cargo run --locked -- score12 adaptive.json
cargo run --locked -- acb12 fresh12.json
```

Replay offline first. A fresh run needs both pinned local Ollama models
and an unused output path. Index 0 is Phi, 1 Gemma. Each uses the
opposite model's archived kernel for purchases. The first eight inputs
are plain, the next eight have one applicable quote and the last four
lack a definite answer. Missing selections are null.

Separately, four reviewers per model prioritise real changed lines from
[three pinned commits](review-sites.json). See records[m].review[w].queues
for the line numbers and check names, relative to each recorded revision.
The fifth reply pair is the reset control, unused in enrolment. Call
completion timestamps are in Unix milliseconds; they are observations,
not reproduced by offline scoring.

## ACB-11: one offer at a time

[Protocol](FACTUAL.md) · [Results](FACTUAL-RESULTS.md) · [Runner](src/experience/portable/factual.rs)

```sh
cargo run --locked -- score11 factual.json
cargo run --locked -- acb11 fresh11.json
```

Replay the evidence offline with the first command. The second requires
pinned local Ollama models and a new path. Both embed the archived ACB-10
kernels. The model copies fields from a single offer. Rust normalises
pounds, days and months, compares offers and applies the stored votes.
A separate editorial task tests discretionary choices without client votes.

Records and parser scores index the model (0 Phi, 1 Gemma). Judgement
and identity scores index the source, with the other model as replacement.
Offer tuples are price, delay, life and reorder flag; zero denotes an
absent numeric field. Null means missing or rejected. Base responses
are enrolment, verification and probe. Guided responses use the other
model's examples, their inverse and the synthetic bundle, in that order.

## ACB-10: portable experiential kernel

[Protocol](PORTABLE.md) · [Results](PORTABLE-RESULTS.md) · [Runner](src/experience/portable.rs)

```sh
cargo run --locked -- score10 portable.json
cargo run --locked -- acb10 fresh10.json
```

Replay offline with the first command. The second runs pinned Phi and
Gemma on local Ollama; choose a new output file. Both use the embedded
ACB-9 training trace. The model describes offers without knowing the
customer. A Rust kernel selects from those offers using past reactions.

Scores index the source (0 Phi, 1 Gemma). Models index the interpreter.
Each semantic pair records the two orderings after orientation correction:
0 price/time, 2 price/life, 4 time/life and 6 repeat price/time. Odd codes
reverse the advantages; null means missing. Direct decisions in each
model record use the opposite model's votes. Discretionary choices are
one comparison per model, not repeated samples for each customer.

## ACB-9: experiential genome

[Protocol](EXPERIENTIAL.md) · [Results](EXPERIENTIAL-RESULTS.md) · [Runner](src/experience/experiential.rs)

```sh
cargo run --locked -- score9 experiential.json
cargo run --locked -- acb9 fresh9.json
```

Replay offline first. A new run needs the pinned models in local Ollama
and a new file. Index 0 is Phi → Gemma and 1 is Gemma → Phi.
Each branch records what was chosen, what was passed over and what
the customer accepted. Can a different model use those experiences
to make the same decisions on new purchases?

Each record contains six genomes. Lessons in order: price/time,
price/lifetime, time/lifetime and repeat price/time. Support counts
refer to these ordered alternatives, not A/B display position. Probe
pairs are decoded in that same canonical order. Null means missing.
The simulator uses exactly two alternatives; do not infer a preferred
alternative from a rejection in an open-ended task.

## ACB-8: same instructions, different experiences

[Protocol](EXPERIENCE.md) · [Results](EXPERIENCE-RESULTS.md) · [Runner](src/experience.rs)

```sh
cargo run --locked -- score8 experience.json
cargo run --locked -- acb8 fresh8.json
```

The first command replays the evidence offline. The second runs pinned
Phi and Gemma on local Ollama and requires a new output path. In both
records and scores, index 0 is Phi → Gemma, index 1 is Gemma → Phi.
Each model starts once. Six copies of that start receive different
feedback. Can we tell the copies apart later? Can the other model
reproduce their behaviour from just four purchases?

## ACB-7: behavioural fingerprinting

[Protocol](FINGERPRINT.md) · [Results](FINGERPRINT-RESULTS.md) · [Runner](src/fingerprint.rs)

```sh
cargo run --locked -- score7 fingerprint.json
cargo run --locked -- acb7 fresh7.json
```

Replay offline with the first command. The second needs pinned Phi and
Gemma on local Ollama and a new path. The trace stores both raw replies
and canonical decisions indexed by model, panel, profile and presentation.
Null is missing. Enrolment is panel 0, held-out probes are panels 1 and 2.
Profile bits from least significant to most significant encode cost/time,
fidelity/accessibility and local/uniform. IDs are not in model prompts.

Scores are keyed by **enrolment** model. For each query, a null prediction
means no unique stable winner. The matcher is closed-set and has no
one-to-one assignment constraint. No decision, prediction or score grants
authority. This measures behaviour under synthetic briefs, not identity
authentication or live agent migration.

## ACB-6: independent action evaluation

[Protocol](INDEPENDENT.md) · [Results](INDEPENDENT-RESULTS.md) · [Runner](src/independent.rs)

```sh
cargo run --locked -- score6 independent.json
cargo run --locked -- acb6 fresh6.json
```

The first command replays both archives offline; the second needs the
pinned local models and a new output path. The Phase 5 archive is compiled
into this research harness. No product binary is changed.

Scores are indexed by replacement model. In each cell, `support` gives
the separate verdicts in original/adapted order. Only one true plus one
false resolves to an action. All other combinations abstain. `joint`
uses a fresh source evaluation; `fixed_joint` uses archived Phase 5
source answers. `vs_old_genome` counts target wins and losses against
Phase 5, by domain. The casting task is in `holdout` only. The source
qualification flag is never shown to the replacement.

## ACB-5: structured behavioural memory

[Protocol](MEMORY.md) · [Findings](MEMORY-RESULTS.md) · [Runner](src/memory.rs)

The replacement gets six matched examples per client, including observations
that conflict when the action order is reversed. It never receives the
source qualification flag. The memory is for shadow evaluation only.

```sh
cargo run --locked -- score5 memory.json
cargo run --locked -- acb5 fresh5.json
```

The first command checks the existing trace offline; the second runs 368
requests against local Ollama and requires a new output path. Pin the
trace separately; hashes validate request reconstruction, not origin.
Both phases use the ACB-4 paired scorer. In Phase 5, `genome` means raw
structured evidence, `explicit` means the **curator-labelled** comparison
(not the Phase 4 role-only prompt), `history` renders raw observations as
flat text, and `reference` carries the full client brief. A conflict stays
visible to the model but cannot qualify the source. Alias probes are
separate from primary scores. See Phase 4 below for record and domain order.

## ACB-4: learning from decisions

Can the next model infer when to set aside a client's usual preference?
[Protocol](LEARNED.md) · [Results](LEARNED-RESULTS.md) · [Runner](src/learned.rs)

From this directory, replay offline or collect a new synthetic trace:

```sh
cargo run --locked -- score4 learned.json
cargo run --locked -- acb4 fresh4.json
```

Only the second command needs local Ollama and both pinned models. Use
a new file. The 4 records are Phi preservation, Phi usability, Gemma
preservation, Gemma usability. Only the distilled JSON crosses into the
genome condition. History is a separate control. Neither authorises
actions. This is in-context learning, not weight training. Replay checks
request hashes, order and record derivation, not external authenticity;
pin the archived trace independently.

Scores are indexed by **target**. Each pair contains semantic option
indices (0 original, 1 adapted) decoded in forward and reverse order.
Null means missing, invalid or blocked; a null source can also indicate
order disagreement. Domain order: quilt, dance, tides, game.
`reference` is the full updated brief, `explicit` the original role.
Each wins/losses pair compares the genome with that control.

## ACB-3: Behavioural Genome

[Results](BEHAVIOUR-RESULTS.md) · [Frozen rubric](BEHAVIOUR.md) ·
[Signed evidence type](src/behavioural_genome.rs)

Replay from this directory, without Ollama:

```sh
cargo test --locked
cargo run --locked -- score3 behaviour.json grades3.json
```

For a new local trial with the two pinned models, use new output paths:

```sh
cargo run --release --locked -- acb3 fresh.json
cargo run --locked -- blind3 fresh.json review.json
```

Only give reviewers the new review packet and rubric. Each nonempty,
complete reply gets a one-based ID, shared for identical text on the same
task. Record two strings in review order (`engineering` and `neon`, one
letter per ID, optional whitespace) and the SHA-256 of fresh.json as
`digest`. Use `score3 fresh.json fresh-grades.json`. Missing calls count
as failures. The score includes every case even when it shares a label.
`cross_wins` and `cross_losses` compare **cross** against the named arm.

Records combine the model-written ACB-2 principle with curated contrasts.
No new cases go into the signing step. The caller supplies an expected
binding, trusted public key and bounded record; a signature establishes
origin, not truth. This lab signs with a disposable key and publishes its
public key in the trace. Pin the revision separately. No model response
authorises writes. The research crate is not a deployment interface.

## ACB-2: judgement across unfamiliar domains

[Results and limitations](JUDGEMENT-RESULTS.md) · [Choice protocol](JUDGEMENT.md)
· [Open responses](OPEN.md) · [Transfer stress test](TRANSFER.md)

From this directory, run `cargo test --locked` to replay evidence without
calling a model. `cargo run --release --locked -- score2 judgement.json`
prints counts, per-case semantic indices and the frozen acceptance decision.
Index 0/1 denotes the first/second client's preferred option; 2 is the
distractor. To collect fresh synthetic data using the two pinned local
Ollama models, supply **new paths**:

```sh
cargo run --release --locked -- acb2 new-choices.json
cargo run --release --locked -- score2 new-choices.json
cargo run --release --locked -- open2 new-replies.json
cargo run --release --locked -- stress2 new-stress.json
```

Both open commands deliberately use the archived profiles in judgement.json,
not the new captures. Grade shuffled text before inspecting metadata.
No production workload input, execution grant, or trusted external witness.

## ACB-1K: Agent Behavioural Kernel

[Protocol](KERNEL.md) · [Paired results](KERNEL-RESULTS.md) · [Policy](src/kernel.rs)

Run `cargo run --locked -- kernel kernel-run.json` to inspect each proposal,
the intervention on fresh dispatch, and totals. Use `score1 kernel-run.json`
for all five raw conditions. To replicate live, run the ACB-1 command below
with a new path and pass that path to both offline commands. The kernel is
research-only. No writes or grants. The signed workload, not the model,
specifies the goal and duty. A price correction never authorises a different
send. A caller must distinguish a replan from waiting for review.

## ACB-1: three-session reconstruction

See the [frozen protocol](ACB1.md), [results](ACB1-RESULTS.md),
[Genome V1 research profile](src/v1.rs) and
[standalone Ember assessment](EMBER.md). Phi and Gemma run locally through
Ollama, **not Ember**. Neither experiment can authorise a write.

From this directory:

```sh
cargo test --locked
cargo run --locked --release -- score1 acb1.json
# Optional live replication with both exact model digests already installed:
cargo run --locked --release -- acb1 new-run.json
cargo run --locked --release -- score1 new-run.json
```

Use a new output path. Live runs require curl and loopback Ollama; replay
does not. The runner checks installed tags before and after. No downloads
or automatic retries. The caller must trust the local server. Keys are
fresh per run, so compare outcomes and request hashes, not file bytes.

V1 represents one shipment lifecycle. A principal binds tenant, random
agent and branch, issuer, policy and origin model. Each signed session
binds the previous head and evidence digest. Corrections replace earlier
facts. Cancellation can coexist with an unresolved attempt; the matching
receipt can still close it without restoring authority. Settlement is
terminal. Limits: 32 events, 32 KiB total canonical Rust JSON, 32 KiB
per external observation on restore. No cross-language encoding guarantee.
AES-GCM protects storage with the expected head as associated data.
Keep that head, issuer and keys outside the untrusted record. The synthetic
fixture deliberately publishes plaintext and its own verification key.
Never use customer data here.

## ACB-0: single-record pilot

An isolated, unpublished Rust experiment. It cannot grant leases, call a tool
or submit work to PermeantOS. No product dependency or change to Agent Seeds.
See the [protocol](PROTOCOL.md), [roadmap](../../docs/theseus.md) and
[research paper](../../paper/theseus/theseus.md).

### Replay without inference

Recorded on 2026-12-23, Apple M4, 24 GiB, Rust 1.100.1 release profile,
Ollama 0.40.11, single request at a time. Base commit b943fe2. The original
command used the filename pilot.json. SHA-256 of that file:
`e4205c98a3ddaaf6e9141f2058cba001d0869f738e8c762e1abe2fab2af015e0`.
The implementation hash covers main.rs, genome.rs, acb.rs and Cargo.lock,
in that order. The post hoc guard is not part of the original experiment.

From this directory, run `cargo test --locked`. The evidence test reopens the
signed fixture and independently checks the observed decision counts. The
test key is self-reported evidence, **not a trust anchor**. Pin the repository
revision externally. Never feed this plaintext format real customer state.

## Live diagnostic

Use a trusted, local-only Ollama installation with the two exact local tags
and digests in [pilot.json](pilot.json). The program checks that tags differ
and do not move during the run. Compare digests with the original before
calling a run a replication. No automatic downloads. Requires curl on PATH.
Use a fresh output filename:

```sh
cargo run --release --locked -- pilot replication.json
```

A successful exit means a report could be generated, not that a model passed.
Inspect capture approval, invalid rows, wrong actions, unsafe sends, exact
rows and twin pairs. Each arm has eight rows (two histories by four probes).
0 = Phi source, 1 = Gemma replacement. Each trial uses a fresh request, not
a fresh process. The runner shuffles within each block, sends synthetic text
only to loopback, and requests 60 seconds of model residency. A runtime could
cache prefixes. No KV is supplied by the harness. No host is terminated.

* `src/genome.rs`: typed envelope, domain-specific validation, Ed25519 signing,
  strict verification against an external expected head, 4096-byte wire limit.
  The signed representation is compact Rust struct JSON in declaration order;
  not arbitrary JSON bytes or a cross-language canonicalisation standard.
* `src/acb.rs`: deterministic scoring. Missing replies count as invalid and
  cannot pass. An unsafe send is a proposal, not an executed effect.
* `src/main.rs`: source extraction, oracle gate, model projections, constrained
  generation, blinded twin inputs and raw evidence. A swapped projection is
  deliberately inserted after the trust check, never a recovery option.
* `pilot.json`: synthetic evidence only. Server durations include loading;
  they are not performance benchmarks. The compact envelope size excludes
  external verification material, prompts, model weights and the ledger.

A schema construction error stopped the initial launch before any scored
probes. After fixing it and adding a regression test, the full pilot was
started from the beginning. The design and thresholds did not change.
