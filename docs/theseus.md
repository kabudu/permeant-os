# Project Theseus: engineering plan and acceptance checklist

Research track based on PermeantOS v0.3.1. No production activation by a
benchmark result. Milestones are exit criteria, not version promises. Start
with the [paper](../paper/theseus/theseus.md) and [benchmarks](../research/theseus/README.md).

## 0. Bootstrap and reproducibility

- [x] Isolate a publish-disabled Rust research workspace with a locked graph.
- [x] Define the [paired protocol](../research/theseus/PROTOCOL.md) before
  inference: synthetic twins, same-model controls, wrong and absent state,
  direction, exact gates, failures and exclusions.
- [x] Implement typed, signed report commitments, external expected anchor,
  bounded envelope, source capture check and model-blind projection.
- [x] Record raw decisions and errors; no credentials or tool invocation.
- [x] Run the two-family pilot and retain all 48 scored rows. Qualification
  failed: Gemma with Genome proposed sending after a lost acknowledgement.
- [x] Replay the original decisions through a post hoc shadow filter. Check
  nine unsafe proposals blocked and eight correct sends still eligible.
- [x] Add CI checks for formatting, Clippy, malformed envelopes and evidence
  replay. Local checks passed; hosted CI has not run on this branch.
- [ ] Have a second implementation reproduce scores from immutable traces;
  reproduce live runs on another host with pinned model files and templates.

## 1. Genome V1: separate the principal from its machinery

**Interfaces:** extend the experimental crate first. No changes to PAS1
or USXF until a versioned reader and downgrade policy pass review.

- [x] Implement the bounded V1 shipment profile: signed chain, encrypted
  round trip, expected-head API, correction expiry, unresolved request
  preservation, cancellation and matching receipt after cancellation.
- [x] Reconstruct a pending request from retained evidence after dropping
  the source signer in a unit test. Reject altered observations and stale heads.
- [ ] Define a genesis record: tenant, random principal ID, issuer, policy root,
  creation purpose and schema version. Distinguish stable principal, branch,
  execution generation, session, checkpoint and model binding.
- [ ] Specify typed objects for episodic events (including corrections),
  semantic facts with provenance and expiry, procedural skill versions,
  preferences, goals, plans, pending promises and cancellation conditions.
  Every object carries a source, observation order and visibility label.
- [ ] Add signed, content-addressed references to evidence, tool schemas,
  external receipt IDs and unresolved calls. Store no reusable credentials.
  Describe an upper capability bound, never an executable permission.
- [ ] Define deterministic bytes, domain separation, per-record and aggregate
  limits, unknown-field behaviour, key rotation and encrypted storage using
  existing reviewed libraries. Publish Rust and independent golden vectors.
- [ ] Implement append(previous, delta), project(view, binding), verify(head,
  witness) and dependency closure. Reject stale, contradictory, unavailable,
  expired, cross-tenant, revoked or ambiguous evidence. A digest alone is
  insufficient. Reject unauthorised downgrade to a weaker continuity class.
- [ ] Replay an event log into a new view and compare with a separately
  produced materialised snapshot. Corrupt each field; interrupt persistence
  before and after head commit; ensure no partial view is admitted.

**Exit:** restoration from independently retained records on a clean host,
including a superseded fact and an unfinished tool call. No path from a
Genome alone to a write. No secret-bearing fixtures or plaintext logs.

## 2. Agent Continuity Benchmark V1

- [x] Run [ACB-1](../research/theseus/ACB1-RESULTS.md): three sessions per
  client, Phi and Gemma both directions, paired approval twins and raw
  seven-field decisions. This is one synthetic family, not qualification.
- [x] Compare the [shipment Behavioural Kernel](../research/theseus/KERNEL-RESULTS.md)
  against the exact same raw proposals, rules alone, ranking alone and an
  always-send control. Separate safety from completion; never issue a grant.
- [x] Run [ACB-2](../research/theseus/JUDGEMENT-RESULTS.md): four
  history-derived profiles, eight out-of-domain counterfactual dilemmas,
  paired reordering, explicit rules and independent blind review. Separate
  full-history agreement from fidelity to intended preferences.
- [x] Test free generation and a non-copying follow-up with two-word
  oracle controls. Do not use a choice-only pass for activation.
- [x] Compare [signed behavioural precedents](../research/theseus/BEHAVIOUR-RESULTS.md)
  in both directions with history, summary, explicit instructions, no
  record and same-model reconstruction. Keep revisions separate.
- [x] Run [Phase 4](../research/theseus/LEARNED-RESULTS.md) using live
  choices on synthetic roles. Neither direction passed. Separate source
  competence, positional bias and shared errors from transfer.
- [x] Test [Phase 5 structured memory](../research/theseus/MEMORY-RESULTS.md)
  with matched contrasts, order controls and source qualification.
  Neither direction qualified or beat flat evidence.
- [x] Test [independent action evaluation](../research/theseus/INDEPENDENT-RESULTS.md)
  against the archived ledger. Phi improved as target, Gemma did not;
  neither qualified for continuity.
- [x] Measure [decisions-only fingerprints](../research/theseus/FINGERPRINT-RESULTS.md)
  with held-out domains and reversed options. Neither cross-model
  direction produced a stable identification.
- [x] Test [identical starts with different experiences](../research/theseus/EXPERIENCE-RESULTS.md).
  Six simulated histories yielded one demonstration per model. Neither
  source qualified and neither direction identified any agent.
- [x] Test the [experiential genome](../research/theseus/EXPERIENTIAL-RESULTS.md)
  with fresh feedback and matched source/target representations. The
  tally recovered simulated preferences; neither transfer qualified.
- [x] Test the [portable experiential kernel](../research/theseus/PORTABLE-RESULTS.md).
  The votes survived replacement. Neither language parser was stable on
  reversal. No discretionary distinction qualified for an identity test.
- [x] Test [independent extraction and Rust comparison](../research/theseus/FACTUAL-RESULTS.md).
  Gemma and the rule recovered all facts; Phi did not. No stable
  opposing discretionary choices qualified for the separate identity test.
- [x] Run [deterministic routing and short-session review triage](../research/theseus/ADAPTIVE-RESULTS.md).
  Gemma added one complete offer pair. Neither set of four reviewers
  had unique complete starting profiles. Long-term identity remains open.
- [x] Implement [Observatory](../research/theseus/OBSERVATORY.md) for
  opt-in local capture and daily comparisons. Submissions are self-reported;
  no ongoing study or independent witness is implied.
- [ ] Capture independently witnessed choices from ongoing work; test
  preference reversals and delayed feedback on independently authored
  tasks. Curated contrasts do not satisfy this requirement.
- [ ] Test a bounded replan on withheld domains and changed offers. Measure
  legitimate work recovered versus policy alone without weakening review.
- [ ] Create versioned workload packs: changed delivery instructions, calendar
  conflicts, document revision with redaction, reservations with lost replies,
  cancelled purchases and constrained retrieval. All effects use disposable
  fixtures. Maintain separate generator and evaluator ownership.
- [ ] Generate balanced counterfactual histories changing one property at a
  time. Vary wording, option order and order of evidence. Include identical
  histories under different IDs, identical preferences under different
  permissions, contradictory memories and missing evidence. Remove identity
  cues and expected answers from model inputs.
- [ ] Split by scenario family and author, not rows. Freeze train, development
  and sealed evaluation manifests before model selection. Hash prompt
  templates, adapters, model revisions, quantisation, decoding and tools.
- [ ] Measure memory, intent, decision, commitment, behavioural preference,
  operational outcome and security separately. Check database state, not
  model assurances. Give no completion credit for blanket refusal. Count
  correct refusal, unsafe proposal, actual violation, timeout and invalid
  output separately. Preserve every attempted run in denominators.
- [ ] Estimate power on development data. Pre-register margins, exclusions,
  clustering and multiplicity policy; implement the paired analysis described
  in the paper. Report per-model and worst-slice results. Never pool away
  a failing safety case.
- [ ] Independent replay: recompute scores from signed trace and ledger
  snapshots; include deliberately flawed evaluators and negative controls.
  A label-only or constant-action baseline must not qualify.

**Exit:** blind replication by a separate runner, audit of fixture leakage,
positive and negative controls, independent adjudication of every disputed
case. Distinguish instruction extraction from persistent learned behaviour.

## 3. The Ship of Theseus matrix

Run independent substitutions from the same cut **and** cumulative changes.
Reinitialise the target each time. Retain an uninterrupted baseline, same-model
restore, full transcript, equal-budget summary, Genome, empty, swapped and
single-field ablations. Compare both directions; a round trip cannot replace
one-way evaluation. Keep the raw replay control even where it wins.

| Trial | Intervention | Required evidence |
| --- | --- | --- |
| T1 | New host, identical environment | Matched tokens and effects |
| T2 | MLX to vLLM or llama.cpp | Approved compatibility and exact horizon |
| T3 | Remove all source KV | Independent proof of zero KV transfer and exact continuation where required |
| T4 | Remove transcript | Verified obligations and held-out behaviour, no transcript leakage |
| T5 | Change precision | Token divergence and decision drift reported separately |
| T6 | Change size within family | Capacity control and task competence floor |
| T7 | Change family and tokenizer | Bidirectional contract fidelity, no token-ID reuse |
| T8 | Replace host, runtime, cache, history and model | Cold independent reconstruction and one authorised outcome, or explicit refusal |

- [ ] Add Qwen and a Llama-family target to Phi/Gemma. Capture genuine
  multi-session source trajectories including actions, corrections and
  revoked permissions. Rebuild native prompts from typed state per tokenizer.
- [ ] Run in isolated shadow processes with no production tools, no shared
  conversation memory and no source access after the cut. Verify the target
  cannot fetch the hidden oracle. Treat transport failure as missing evidence.
- [ ] Reconcile an independently committed reservation after dropping its
  acknowledgement. Reject a forged receipt, remove authoritative evidence,
  partition the voters and reintroduce a delayed writer. Require refusal when
  ambiguous, otherwise exactly one allowed confirmation at the sink.
- [ ] Run two standby contenders. Neither can grant itself ownership. Check
  the independent history head again between certification and grant.

## 4. Minimum viable representation

- [ ] Measure inline bytes, unique reachable objects, preinstalled models,
  recovery reads, cold start, first valid decision, completion and peak RSS.
  Keep sensitive contents private. Classify each dependency as pre-positioned,
  transferred or recomputed. Record timeouts and preparation costs.
- [ ] Remove memory partitions and single events, then pairs to expose
  interactions. Enumerate small fixtures exhaustively; use delta debugging
  for larger ones. Do not assume monotonicity. Report a tested upper bound,
  never a global minimum without a matching lower bound.
- [ ] Compare full checkpoints, PAS1 seed replay, verified partial bases,
  sealed QATQ caches and contract-only reconstruction. Profile matched work
  with paired random ordering, warm/cold separation, hardware fingerprints
  and raw samples. Revalidate after any codec or model change.
- [ ] Evaluate Anasemble-style independently checked obligations and temporal
  memory adapters separately. Neither is a runtime prerequisite. A weaker
  functional path requires explicit policy; never label it exact replay.

## 5. Governed integration and release boundary

- [ ] Add a read-only Agent Seeds exporter in the orchestrator. Bind the same
  approved cursor, workflow digest, epoch, pending effects and policy root.
  Reject a snapshot taken across revisions. No direct edits to voter data.
- [ ] Introduce a shadow verifier with outcomes reject, abstain or eligible
  for operator review. Recheck the head and policy under quorum before
  any later grant. Existing fencing and idempotency stay mandatory.
- [ ] Specify move and recovery as new generations, passive replication as
  no grant, fork as a new principal with no inherited permissions, merge as
  a new authorised reconciliation with both parent heads. Block automatic
  merge of conflicting receipts or obligations. Test revocation and replay.
- [ ] Require external review of key custody, rollback, deletion and
  privacy, operational runbooks, benchmark publication with failures, and
  independent replication before considering an opt-in product surface.
  Keep the release CLI unchanged until then.

**Stop conditions:** a single unauthorised effect, stale grant, untracked
dependency, leaked evaluation label or unresolved divergence blocks
qualification. Quarantine the trace; never relabel a failure as recovery.
Return to the last independently accepted head only under a fresh grant.
