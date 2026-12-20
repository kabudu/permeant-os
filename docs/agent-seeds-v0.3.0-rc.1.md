# Agent Seeds: v0.3.0-rc.1 engineering plan

**Decision: not ready to tag.** This is the release checklist for the
[full proposal](agent-seeds.md), not a separate reduced feature. The goal:
after loss of the machine, runtime, files and KV, reconstruct the smallest
sufficient state for a declared guarantee, or prove why it is unsafe to act.
Keep the current migration and integrity-recovery commands compatible and
make regeneration opt-in. An unchecked item blocks the candidate.

## Evidence at entry

- [x] Preserve the experimental baseline on GitHub at `a0bd510`.
- [x] [Uninterrupted four-host fixture](seed-aws-20261220-184407.json):
  supervisor lost, signed bad share rejected, one writer, one reservation
  and confirmation, zero KV, 16 retained plus 112 regenerated tokens.
  The 1.185 s first token and 3.145 s task measurements start with connected
  services, not the integrity alert. This does not qualify the native build.

## 1. Native boundary (usxf-core, CLI, runtime bridge)

- [x] Verify the existing PAS1 pair in Rust. Require external signer, both
  pins, expected boundaries and little-endian token digests, a fresh clock
  and post-fence epoch. Reject forks, rewrites, mismatched tasks and stale
  cursors. Return the latest replay input only after both records pass.
- [x] Route off-host recovery through that API and provide read-only CLI
  verification with bounded private input, redacted output and no lease.
  Exercise a valid pair and adversarial cases through real processes.
  [Reproduce the local checks](seed-drill.md#native-replay-check).
- [ ] Replace the drill bridge with a long-lived orchestrator service and
  typed SDK operations publish, replicate, recover, inspect and refuse.
  Keep private buffers out of argv, telemetry and crash reports. Restrict
  local IPC by identity, cap aggregate bytes, concurrency and deadlines,
  clear key material on drop. Test cancellation at every transition.
- [ ] Freeze versioned wire and report schemas with Rust/Python golden
  vectors. Fuzz truncation, unknown versions, nesting, overflow and
  noncanonical encodings. Test mixed versions against 0.2 migration:
  negotiate explicitly or refuse before mutation, never downgrade trust.

## 2. Publish continuously and survive faults (depends on 1)

- [x] [Local native publication and autonomous recovery](seed-drill.md#continuous-native-publication):
  publish every independently signed greedy cut, sync an immutable PAS1
  object before replacing the single-writer head, and automatically fence
  on divergence. Reopen the durable gateway before private replay. Verify
  exact deterministic continuation, stale lease rejection and one completion.
- [x] Exercise refusal for invalid witnesses, missing clean history, forks,
  stale or cross-session cuts, interrupted head publication, damaged storage
  and failed fencing. A stopped stream cannot publish or fence again.
- [x] Connect live MLX publication to the native off-host witness and
  prewarmed vLLM target. [One T4 run](seed-aws-20261220-210538.json)
  detected a changed token, fenced the source and recovered generation 2
  with zero KV transfer and 128/128 matching IDs.
- [ ] Detect silence separately from changed IDs, support live publication
  from vLLM and isolate signing authority from the gateway and target host.
  Replace fixed reference digests with independent workload-specific witnesses.
- [ ] Extract actual IDs, evaluated vs pending positions, masks, sampler/RNG,
  model/tokenizer, adapters, modality inputs and runtime inventory at a
  consistent cut. Bind policy, objective, workflow cursor, observations,
  tool intents and receipts to [graph](agent-memory-graph.md) roots.
  Reject unsupported profiles before publication.
- [ ] Compute the transitive closure: retain irreplaceable state, identify
  immutable pre-positioned assets, recomputable data and optional accelerators.
  Pin versions and ACLs. Rebuild on a blank host. Remove each dependency
  in turn; prove refusal, equivalent regeneration or measurable savings.
- [ ] Publish encrypted immutable objects before advancing a witnessed head
  by compare-and-swap. Persist rollback floor, timestamps and independent
  receipt roots. Crash between each write; prove no partial head is usable.
  Test rotation, revocation, retention, deletion and tenant isolation.
- [ ] Feed authenticated integrity events into the orchestrator. Durably
  fence first, exclude suspect generations, then select the newest
  independently trusted cut above the floor. Unknown compromise onset
  without a clean witness means refusal. Test duplicate and delayed alerts,
  clock skew, forged newest observations and total loss of the source.

## 3. One writer and independent custody (depends on 2)

- [ ] Persist fenced → selected → reconstructed privately → reconciled →
  certified → active, with a durable refusal state. Bind attempts to session,
  generation, policy, epoch and target. Recheck authority and evidence at
  activation and each write. Race two hosts, interrupt every step and restart;
  stale owners, minority partitions and losing replicas must remain fenced.
- [ ] Separate blind ciphertext mirrors, approved private prewarm and write
  authority. Test cross-host failover without supervisor, fresh challenges,
  replay rejection, two-of-three custody with each holder absent or corrupt,
  and refusal below threshold. Exercise a compromised gateway separately:
  independently validate outcomes or block, never trust its claim alone.
- [ ] Journal intent and idempotency key before dispatch. Reconcile lost ACKs
  with the destination, persist receipts before advancing and block unknown
  non-idempotent outcomes. Test an external tool plus files, retrieval,
  multi-turn decisions and unfinished work beyond the reservation fixture.
  Compare canonical logical records across platforms, not SQLite file bytes.

## 4. Minimum-cost reconstruction (depends on 2; activation requires 3)

- [x] [Benchmark three exact-continuation paths on one T4](seed-aws-20261220-212842.json).
  Run the Rust cost planner on measured local completion medians, enforce
  policy and budgets and execute its choice. Validate the restored full
  prefix by GPU readback and verify every continuation and ledger effect.
- [ ] Extend calibration beyond this one profile: use independent held-out
  checkpoints, measured remote transfer rates and peak memory. Exercise
  runtime invalidation and budget-aware retry, not just offline ranking.
- [ ] Implement four policy-filtered plans: seed-only prefill; verified
  QATQ base plus changed tiles and suffix replay; sealed full cache; explicitly
  authorised bounded functional reconstruction. Never relax an exact request.
- [ ] Verify base identity, lineage, block positions, layouts and per-tile
  integrity before reuse. Preserve native BF16/F16/F32 binary buffers.
  Reject corrupt caches, retry only a permitted path within budget and
  discard private state on failure. Compare MLX and vLLM to pinned baselines.
- [ ] Rank eligible plans by predicted transfer, validation, decode and
  recomputation cost under memory, latency and bandwidth budgets. Log
  rejected alternatives and prediction error. Sweep context length, churn,
  cold vs prewarmed targets and compression settings on identical inputs.

## 5. Independent certification (depends on 3 and 4)

- [ ] Define signed recover/refuse reports with verifier build, trust roots,
  generation, policy, graph obligations, trace commitments, lease decision,
  reason codes, timings and byte accounting. An offline checker must reject
  missing evidence, replay, substitution and contradictory traces.
- [ ] Separately certify exact tensor bytes, deterministic continuation and
  Anasemble-inspired functional contracts. Use held-out probes, forbidden
  actions and metamorphic tests. Prove refusal on insufficient evidence and
  operator-controlled rollback under a new fence, never an old lease.
- [ ] Run the proposal's signature experiment across all four paths: drop
  the reservation ACK, inject a fabricated newer receipt, select the same
  clean cut, race contenders and verify one effect. Remove the authoritative
  record: require refusal and zero new effects on every path.

## 6. Qualification, release and rollback (depends on all above)

- [ ] Require locked workspace tests, rustfmt, Clippy with warnings denied,
  native CLI and adapter smoke tests, schema compatibility and Python tests
  in CI. Pin etcd and Cryptodome; fail if custody/quorum cases skip.
  Independently review trust boundaries, dependencies and evidence.
- [ ] From one clean immutable SHA run paired single-T4 comparisons then
  multi-host fault drills with supervisor termination. Record all trials,
  failures, p50/p95, sample counts, clock uncertainty, alert-to-fence,
  first generated vs validated token and durable completion. Record total
  wire bytes including fetched dependencies, replication/storage, age,
  peak RAM/VRAM, CPU/GPU work and cost. Verify resource inventories after
  success, interruption and failure. No resumed run counts as uninterrupted.
- [ ] Seed-only gate: source absent, zero KV, complete envelope <32 KiB,
  128/128 pinned greedy IDs, one authorised winner, no duplicate effects.
  Demonstrate prewarmed alert-to-valid-token <5 s and alert-to-durable-task
  <10 s; publish cold numbers separately. Explain any miss before tagging.
- [ ] Ship operator setup, recovery/refusal examples, compatibility matrix,
  incident runbook and a plain-language README and website after integration.
  Canary in observe-only mode, then isolated opt-in writes. Rehearse disable,
  fence, reconcile and return to a compatible checkpoint without rolling
  back the epoch. Stop on fidelity drift, evidence gaps or duplicate effects.
- [ ] Align crate versions, path dependency constraints, lockfile and release
  notes. Dry-run packaging, verify signed artifacts and provenance, install
  on clean hosts and replay the smoke suite. Review the evidence manifest
  before authorising `v0.3.0-rc.1`; tagging and publishing are separate actions.
