# PermeantOS Agent Seeds

**Status:** The [AgentSeedV1 experiments](seed-drill.md) demonstrate local
recovery and a network-isolated MLX → vLLM restart with zero KV transfer
for one scripted reservation. The [v0.3.0-rc.1 engineering checklist](agent-seeds-v0.3.0-rc.1.md)
tracks native integration and qualification separately from research results.

**Research question:** What is the minimum information that must survive for
an agent to continue being the same agent?

**Engineering direction:** Keep all four reconstruction strategies, passive
replication, cross-runtime continuation and independent certification in one
design. The checklist orders experiments, not releases. A seed-only demo
is a milestone, not completion. The goal is to prove which information is
indispensable for a particular task, then recover with the least time or
traffic that the requested guarantee permits.

## From migration to regeneration

Migration moves execution state between machines. Integrity recovery resumes
from a verified off-host checkpoint after a controlled fault. Regeneration
goes further: lose the source agent, runtime, filesystem and every copy of
its KV cache, then reconstruct an authorised continuation elsewhere.

The source need not detect the fault in time, cooperate in recovery, or even
exist. Its ability to survive must already exist outside its failure domain.
The first decisive experiment is to disconnect the source completely and
resume a task on a target that has never communicated with it.

The [Agent Memory Graph](agent-memory-graph.md) describes what an agent
depends on. A seed is the smallest authenticated subset of that graph and
its dependencies sufficient for a **declared recovery guarantee**. A seed
is not a model, a process image, a credential bundle or executable code.
For a given workload, classify each dependency as:

1. **Irreplaceable:** retain independently, inline or by immutable reference.
   Examples include user decisions, observed tool results and committed effects.
2. **Pre-positioned:** verify availability and identity of approved weights,
   tokenizer, runtime images, tool implementations and policy at the destination.
3. **Derived:** recompute when cheaper than transfer. For a compatible
   text-only transformer, this can include the entire KV cache.
4. **Optional accelerator:** keep exact QATQ snapshots or deltas to reduce
   recovery latency without making them necessary for seed-only survival.

There is no universal minimum. A digest cannot replace missing data. A
reference to a large remote history makes the envelope smaller, not the
information requirement. If a model depends on hidden recurrent state,
multimodal inputs, adapters or other state not derivable from tokens, retain
that state or reject the seed-only plan for that profile.

## AgentSeedV1: proposed contract

| Section | Required meaning |
| --- | --- |
| Identity | Stable agent and session IDs; exact model, configuration, adapter and tokenizer digests; compatible runtime profile |
| Cognition | Canonical ordered input and generated token IDs through a committed cursor, positions, attention/window semantics, decoding configuration and sampler/RNG state where needed |
| Memory | Content-addressed graph root and verified references to instructions, conversation, retrieval material, durable memory, files and artifacts outside the source failure domain |
| Execution | Objective, plan cursor, pending calls, durable operation IDs, observed results, receipts, committed effects and unresolved outcomes |
| Authority | Trust domain, policy and contract digests, generation, predecessor, fencing epoch, validity constraints, signer identity and independent signature |

Version and canonically encode the envelope. Bind all sections and dependency
digests to the same consistent execution boundary. Authenticate and encrypt
sensitive retained material. Store trust anchors, decryption authority,
latest accepted generation and write leases independently of the seed.
Never embed bearer credentials. Issue fresh, scoped credentials only after
verification. A copied seed must convey no write authority.

Capture real token IDs at the runtime boundary. Do not use the simulation
header's placeholder IDs, assume re-tokenised text is equivalent, or replay
external actions to regenerate their outputs. Record the distinction between
tokens already represented in KV and tokens still awaiting evaluation.

### Evidence required before a seed can activate

Keep the following records independently durable. Bind their immutable
references and cursors into the signed envelope, not a growing copy of the
whole journal. Charge any records fetched during recovery to that run.

| Record | Required check |
| --- | --- |
| Witnessed inputs and observations | Bind authenticated user decisions and gateway receipts to session, operation, request and result digests. Cross-check the seed cursor against the independent journal. A source signature alone cannot validate an observation. |
| Last trusted boundary | Record the latest independently accepted cursor and any subsequent exclusion interval. If the onset of compromise is unknown, do not assume the previous generation was clean. |
| Pending effects | Before dispatch, durably record the operation ID, request digest, idempotency key and destination's reconciliation capability. After a lost acknowledgement, consult the destination or its authoritative ledger. Unknown outcomes stay blocked, even on a deadline. |
| Recovery policy | Bind required guarantees and permitted plans to the session. Record model, tokenizer, runtime build, device, kernel, dtype and sampling profile. Permit explicitly validated cross-runtime pairs; refuse an untested equivalence claim. |
| Replica permissions | Separate ciphertext replication, private computation and external writes. Ordinary standbys can check encrypted objects without plaintext keys. Only independently approved compute targets may decrypt or precompute, and neither permission grants a write lease. |

Witnesses establish what was observed, not that every observed decision was
safe. Check policy separately. A newly fenced gateway cannot retract an
already dispatched request. Do not claim exactly-once effects for destinations
that cannot deduplicate or reconcile them.

## Recovery guarantees

| Claim | Acceptance test | What it does not prove |
| --- | --- | --- |
| Exact state | Decoded tensor dtype, shape, layout and bytes match authenticated state | Identical future behaviour after a runtime change |
| Continuation | A pinned deterministic profile produces the expected token sequence over a stated horizon | Byte-identical KV or arbitrary future equivalence |
| Functional | An independent checker accepts a bounded behavioural contract and state obligations | Original internal state or identical token history |

Report each claim separately. Recomputing KV can change numerical results
across runtimes. A lossy target conversion must be explicit and cannot count
as byte-exact placement. Functional recovery is a distinct, explicitly
authorised mode, never a silent fallback for failed exact recovery.

## Publication, replication and integrity faults

    Active runtime -> independent supervisor -> verified seed generations
                                          \-> optional QATQ generations
    Fault or loss -> fence -> select trusted generation -> private restore
                  -> reconcile effects -> certify -> grant one fresh lease

The supervisor, independent store, policy authority, checker, tool gateway
and approved target form the trust boundary. Assume a compromised source
may forge its newest state, retain old credentials or disappear. A valid
hash does not establish that a snapshot taken after compromise is trustworthy.
This proposal does not assume the current drill detects real compromises.

1. **Prepare continuously.** At consistent boundaries, persist immutable
   dependencies and receipts off-host. Independently validate provenance and
   policy before signing. Publish the generation atomically only after all
   required material is durable. Measure uncheckpointed work at risk.
2. **Replicate passively.** Distribute encrypted seeds to approved failure
   domains. A standby may verify and precompute privately, but cannot publish
   effects. Replication is not permission to create additional active agents.
3. **Fence first.** On an independent alert or loss of trust, advance the
   durable epoch at the gateway. Deny both source and candidate writes until
   activation. A partitioned source returning with a stale lease must fail.
4. **Select safely.** Exclude suspect generations. Verify signature, session,
   policy, freshness, compatibility and each dependency against independent
   records. Recovery from an earlier safe generation requires an authorised
   rollback decision; never roll back the fencing epoch or effect ledger.
5. **Reconstruct privately.** Start an approved runtime without source code
   or credentials supplied by the suspect machine. Choose a permitted plan
   below. Validate the restored cursor and reconcile pending calls against
   durable receipts. Do not retry an ambiguous non-idempotent effect without
   independent reconciliation or operator resolution.
6. **Certify and activate.** Run independent checks with external writes
   disabled. Atomically grant one target the next valid lease. Record the
   decision, evidence and rollback path. On insufficient evidence, target
   failure or competing activation, keep writes fenced. A later rollback
   must fence the replacement before another target can act.

## Four reconstruction strategies

| Strategy | Recovery inputs | Optimisation objective |
| --- | --- | --- |
| Seed only | Verified seed and required dependencies; recompute KV by prefill | Fewest transferred bytes, zero KV transfer |
| Seed plus delta | Verified compatible base and missing or changed KV tiles | Efficient incremental recovery |
| Seed plus sealed cache | Independently verified complete compressed KV | Avoid expensive prefill |
| Semantic reconstruction | Surviving objectives, contracts, traces and state evidence | Recover bounded function when exact history is unavailable |

Filter plans by trust, required guarantee, model compatibility, availability
and memory limits before comparing cost. Estimate fetch, verification, decode,
layout, placement, prefill and certification time on the actual target.
Measure overlapping stages on the critical path. Choose the least costly
valid plan for the requested latency or byte budget. If an optional cache
fails verification, discard it and try a permitted seed-only plan. If
essential evidence is missing, refuse activation.

### Compute the minimum before a fault

At each committed cursor, build a dependency graph for each authorised
guarantee. Mark which objects must survive, which can be derived, and which
verified objects are already present at each approved destination. Produce
a **recovery plan** containing a required object list, ordered reconstruction
steps, expected checks and explicit refusal conditions. Invalidate the plan
when its evidence, target inventory or policy changes. Recheck all three at
activation; a cached plan is never authority.

For example, a target with a verified prefix can restore that prefix, apply
compatible QATQ deltas and prefill the remaining token suffix. A target with
no cache can prefill the whole sequence. Both must account for the same
committed cursor and pending operations. Neither may select semantic recovery
just because it would finish faster.

Measure the trade-off between retained bytes, replication traffic and
recovery time for each guarantee. Remove dependencies and rerun the checks
to find smaller valid plans. Report the smallest passing plan observed,
not a universal minimum. Compare against both full checkpoint restore and
a durable token/tool journal with a prewarmed prefix-cached replica, under
the same fault, trust and resource constraints.

## Signature experiment: one interrupted task, four recovery paths

Use an isolated task that reserves one item and then issues a confirmation.
The fixture commits the reservation but drops the acknowledgement. Introduce
a fabricated receipt into the newest candidate, cut off the source and
start two competing recovery targets. Repeat from the same pre-fault state
with a different set of surviving objects in each trial:

| Surviving state | Required result |
| --- | --- |
| Trusted history, no KV anywhere | Recompute across MLX and vLLM on a validated profile; measure continuation with zero KV transfer. |
| Trusted history and a verified partial base | Apply exact deltas, recompute missing suffix if needed, and account for every transferred tile. |
| Trusted history and a sealed cache | Verify exact restored bytes before any approved placement conversion; measure time saved over prefill. |
| Missing token history, intact independent contract and receipts | With explicit functional authorisation, use Anasemble-style reconstruction to complete the task. Repeat with continuation required and verify refusal. |

Each successful trial must reject the fabricated receipt, resolve the
original reservation without reissuing it, grant one writer, reject the
returning source and produce exactly one confirmation. Remove the authoritative
reservation record as a negative control: if the outcome can no longer be
determined, neither target may act. Report safe refusals separately from
successful recoveries and timeouts.

Emit a verifiable recovery report showing the selected cursor, rejected
generations, actual dependencies and bytes, execution profile, achieved
guarantees, effect reconciliation, lease decision and timings. Keep secrets
and plaintext prompts out of the report. An independent checker must be
able to explain why activation was allowed or refused.

## How the three projects fit together

**PermeantOS** owns the seed, placement, scheduling, trust decisions, graph
continuity, fencing, runtime adapters and evidence of successful resumption.

**[QATQ v0.9.0](https://github.com/kabudu/qatq/blob/v0.9.0/docs/CHECKPOINT_V0_9.md)**
preserves numerical state. Evaluate LG01 incremental generations, immutable
pins and prefix forks; XD01 exact deltas for compatible layouts; LP01 sealed
restores; CL01 verification sharing within a trust domain; progressive reads
into private runtimes; resumable imports and measured codec selection.
Publish pins through trusted metadata. Pins alone provide neither signatures
nor secrecy. Keep local stores local and replicate verified immutable objects,
not a live shared store. Audit inherited blocks before relying on them.
Preserve native BF16/FP16. Keep genuine F32 on the exact tensor path where
living checkpoints do not support it; do not downcast for convenience.

**[Anasemble](https://github.com/kabudu/anasemble)** provides a pattern for
recovering bounded function from independently retained meaning. Evaluate
the crates individually before adopting dependencies:

| Crate | Proposed use |
| --- | --- |
| anasemble-contract | Identity, allowed behaviour, constraints and obligations |
| anasemble-evidence | Signed evidence and independently retained recovery material |
| anasemble-trace | Observed execution and external effects |
| anasemble-semantic | Explore bounded reconstruction from surviving meaning |
| anasemble-verification | Separate checker, positive, negative and metamorphic tests, certification or refusal |
| anasemble-events | Durable recovery decisions, provenance and lifecycle |

Anasemble's finite service grammar is not an arbitrary agent synthesiser.
Start with evidence and verification. Test that a recovered agent can finish
the right task, refuses prohibited actions and cannot duplicate a prior
effect, even when equivalent inputs are presented differently.

## Implementation checklist

### 1. Minimal viable seed

- [x] Pin QATQ 0.9.0 and demonstrate native binary KV transfer locally.
- [x] Complete the [one-host native precision comparison](native-kv-aws-2026-12-20.md).
- [x] Replace placeholder token history for [native MLX prefill](native-kv.md#runtime-token-history-pkc2).
- [x] Capture a greedy causal cursor with one unevaluated token and implicit
  zero-based positions. No sampler state is needed for this profile.
- [ ] Extend to nontrivial positions, decoding settings and sampler state.
- [x] Define the experimental AgentSeedV1 greedy schema, versioning, canonical
  encoding, limits and negative fixtures.
- [ ] Validate arbitrary graph dependency closure beyond the single-object fixture.
- [x] Publish two linked signed generations off the source host in the T4 fixture.
- [ ] Replicate the journal, objects and protected trust anchor across independent
  failure domains and prevent rollback of the entire authority.
- [ ] Bind witnessed inputs and pending effects to the seed and test fabricated
  observations, lost acknowledgements and unknown compromise boundaries.
- [x] Restore into a fresh vLLM process after destroying the source process,
  with no saved KV, no network access to the source and zero cached prompt tokens.
- [x] Verify deterministic continuation, memory, task cursor and tool receipts
  in the local interrupted-reservation fixture.

### 2. Incremental regeneration

- [ ] Maintain verified QATQ generations, base availability and retention rules.
- [ ] Implement compatible delta and sealed-cache restore with corruption tests.
- [ ] Benchmark recompute versus transfer and select plans under explicit budgets.
- [x] [Prewarm a passive T4 engine](seed-drill.md#prewarmed-passive-target)
  with no vault access, reject unauthorised writes, and verify zero prefix reuse.
- [x] [Race two prewarmed processes on one T4](seed-drill.md#competing-passive-replicas)
  and prove only one can activate against the shared authority.
- [x] [Race two T4 hosts](seed-drill.md#cross-host-competition-and-fault-injection)
  after a temporary partition; verify rollback and lost-ack recovery on one ledger.
- [x] [Test quorum loss and re-election](seed-drill.md#local-quorum-failover)
  with three local etcd voters, blocked peer links and a killed leader.
- [x] [Verify progress on a two-host majority](seed-drill.md#three-host-majority-recovery)
  while the third voter (the initial leader) is isolated. Terminate that host
  and verify a fresh majority commit and rejection of stale rollback.
- [x] [Terminate the original supervisor before recovery](seed-drill.md#recovery-after-supervisor-termination).
  Reconstruct the anchor on two trusted services, keep write credentials out of
  model processes and race independent claims against the surviving quorum.
- [x] [Test two-of-three local custody](seed-drill.md#local-two-of-three-release)
  with each holder offline in turn, signed releases, corrupted shares and
  rejection of ledger writes without the gateway certificate.
- [x] [Reject a genuinely signed corrupted share across four hosts](seed-drill.md#four-host-signed-corruption-drill)
  after supervisor loss. [Verified without intervention](seed-drill.md#uninterrupted-four-host-run)
  with two trusted recovery hosts and a fresh source fence.
- [ ] Test compromised gateway behaviour separately from a corrupt non-voting holder.
- [ ] Test ciphertext-only replicas and separately authorised private precompute.
- [ ] Compare hybrid prefix, delta and suffix plans against both baselines.

### 3. Behavioural certification

- [ ] Define an agent contract and retain independent traces and obligations.
- [ ] Certify privately before activation; reject contradictory or insufficient evidence.
- [ ] Demonstrate explicitly weaker functional recovery and operator-controlled rollback.

### 4. Destructive validation in isolated fixtures

- [x] Remove the source runtime and KV copies; prohibit source communication
  in the [isolated T4 fixture](seed-drill.md#passing-run-mlx-to-vllm-without-transferred-kv).
- [ ] Inject corrupt, stale, cross-session, incomplete and post-fault generations.
- [ ] Exercise unavailable targets, simultaneous restores, stale leases, lost
  acknowledgements, ambiguous effects and interrupted activation.
- [ ] Confirm fencing and exactly one committed fixture effect across retries.
- [ ] Run the four-path signature experiment and independently verify its
  recovery reports, including the mandatory refusal cases.
- [ ] Compare all valid plans on a single low-cost g4dn.xlarge; verify cleanup.

## Original benchmark targets, not promises

For the [controlled recovery baseline](integrity-recovery-plan.md), the
1,920-token workload reused a 1,904-token prefix. At four bytes per token,
that prefix alone occupies 7,616 bytes (7.44 KiB), about 1,749 times smaller
than the 13,320,355-byte QATQ payload. This is not a measured complete seed.
The other 16 tokens, metadata, memory and external dependencies still count.

| Metric | Earlier ordinary AWS drill | Seed-only research target |
| --- | --- | --- |
| Payload | 13,320,355 QATQ bytes | Under 32 KiB complete seed envelope, zero KV bytes |
| Alert to first valid token | 29.08 s | Under 5 s |
| Alert to first completed fixture task | 34.60 s | Under 10 s |
| Greedy continuation | 128/128 | 128/128 |
| Duplicate fixture effects | Zero | Zero |
| Source after fault | Verified off-host checkpoint used | Entirely unavailable |

Report cold and prewarmed results separately. Include all recovery bytes,
dependency fetches, pre-positioned storage, continuous replication traffic,
checkpoint age, CPU/GPU work, peak memory, timing uncertainty and failure
rates. Distinguish first generated token from first validated token and
task completion from durable effect acknowledgement. Hold workload, model,
tokenizer, generation settings and trust checks constant across paired runs.
Remove one retained component at a time and record the first failed guarantee
to establish an empirical minimum for each supported profile.

The [native KV benchmark](native-kv.md) at checkpoint `63d6a46` established
local byte fidelity and 128-token MLX continuation with transferred KV. It
did **not** demonstrate seed-only recovery, autonomous fault detection,
production-wide tool fencing or the latency targets above.
