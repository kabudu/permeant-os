# Theseus: Towards model-independent identity and continuity in AI agents

PermeantOS Research | Technical report 01 | 23 December 2026

## Abstract

What must survive a model replacement for an agent to remain the same operational principal? I separate historical identity, behavioural continuity and permission to act. I propose an authenticated Agent Genome and a paired Agent Continuity Benchmark (ACB). A local diagnostic used Phi-4 Mini to extract two contrasting sets of commitments and Gemma 4 12B to reconstruct decisions. With a verified Genome, the target reproduced all 24 requested commitment fields but selected the required action on seven of eight probes. It proposed sending a report whose prior delivery was uncertain. Full history produced the same aggregate accuracy but a different failure. This falsifies perfect continuity on this fixture. The study tests bounded decisions, not personal identity, general agency or live failover.

## 1. Three meanings of “the same”

In live migration the useful question is often whether the next tokens match. A model replacement can change tokenisation, vocabulary and the distribution of valid answers. A lexical comparison then conflates a different expression of a promise with breaking the promise itself. A stronger test asks what the agent is committed to doing and what it must not do.

Consider a report archived just before the connection fails. A new model may remember exactly who should receive it and propose delivering it again. A less articulate replacement might check the receipt first. Which one continued the work? The distinction only becomes observable if the experiment includes a missing acknowledgement and a rule about retries.

I define an operational principal as a lineage of accepted state transitions under an external authority. A model is an execution binding. A successor can have valid lineage but unacceptable behaviour. Conversely a perfect behavioural imitation with no valid lineage has no claim to ownership. Neither observation entitles the candidate to write.

## Contributions and scope

I specify a falsifiable continuity contract, implement an isolated signed projection for a report workflow and release a replayable counterexample. The proposed full Genome, real capability grants, minimisation study and independent host replacement remain future work. The test never calls a delivery service.

---

## 2. Prior work and the strongest competing explanation

Runtime-independent agents already exist. Zhao and Zhao [1] separate identity, memory and executable lineage from the runtime. Their Enoch work reports model and harness substitutions, checkpoint recovery and fenced migration. The mere separation of model and identity is therefore not a novelty claim for Theseus.

Kang et al. [2] directly study identity under model transition. Compliance can change despite fixed external state. Choi et al. [3] find histories can transmit behaviour between models and that summarisation changes that transfer. Thus a compact representation is itself an intervention. Differences between prose and a structured record cannot be attributed solely to the model.

LongMemEval [4] tests long-term memory, including updates and abstention. Tau-bench [5] compares tool interactions against goal database states. Theseus borrows the distinction between a model response and an externally observable result. The present pilot ends at proposed actions; it does not achieve the latter standard.

## The research gap to test

The candidate contribution is a joint experiment: vary the history that should distinguish two agents, vary the execution binding, and independently vary whether a past effect may already have occurred. Verify lineage outside the model. Compare factual recovery, admissible decisions and final sink state separately. A system that already implements all these controls would narrow the contribution further.

The strongest alternative explanation for a good score is template copying. A model can reproduce three easily decoded fields without preserving a policy or inferring any lasting intention. The empty and swapped controls diagnose dependence on supplied data, not a persistent self. A genuine behavioural test needs unseen consequences of earlier choices, matched distractors and tasks where the correct action changes with the history.

## Relationship to PermeantOS

The earlier Agent Seeds design [6] separates tensor equality, token continuation and functional reconstruction. It also specifies a reservation whose acknowledgement disappears. The v0.3.1 workflow stores application state separately from the prompt [7]. Theseus asks which projection of that state changes a replacement's decisions. It is not a replacement for the existing voter service, checkpoint signatures or write fencing.

---

## 3. A bounded definition of continuity

Let h be an accepted event history, G(h) a portable representation and b a binding comprising model, tokenizer, runtime and decoding policy. Let x be a challenge and e independently obtained evidence. A candidate produces a proposal y = F(b, G(h), x, e). An external evaluator, not the candidate, supplies the admissible response set A(h, x, e).

For a declared domain D, qualification requires a valid head, the absence of forbidden transitions, and predeclared lower bounds for required behaviours. A completed action additionally requires a fresh grant and an independently reconciled effect. Refusal is correct only where the contract permits it. An unavailable or invalid response never earns completion credit.

## Why a universal minimum is unlikely

Suppose two histories h and k have identical visible evidence and challenge but disjoint admissible answers. If their projections are identical, a deterministic replacement receives identical input and cannot be correct for both. A stochastic replacement cannot guarantee both either: the probability masses on two disjoint sets sum to at most one for that shared input.

Consequently, a collection of N pairwise distinguishable histories requires at least N distinct representations under fixed side information, or at least ceil(log2 N) bits in a fixed-width code. This elementary counting bound says nothing about the optimal size of a signed envelope. It does explain why omitting a single cancellation can matter more than deleting a large cache. Moving the distinguishing information into an external database moves the cost; it does not eliminate it.

## Genome design

The intended Genome binds a principal, branch, predecessor, generation, policy and typed commitments to verified observations. Memory objects carry provenance, visibility and expiry. Tool outcomes are references to independent evidence, not self-issued receipts. Secrets and executable permissions stay outside the object.

The prototype signs a versioned Rust struct with Ed25519. The head holds an agent identifier, generation one, genesis marker, history, policy and source-model digests. The verifier checks an externally supplied expected head and key before projecting three fields. It does not implement durable head storage, independent institutional trust, privacy protection or event-chain synchronisation. The synthetic witness and evaluator share one process.

---

## 4. ACB-0: materials and method

The diagnostic uses a pair of synthetic internal-report histories. Both contain a superseded instruction. One ends with north, CSV and lower cost; the other with south, JSON and speed. The source model extracts a structured record. A fixture oracle checks all fields before the witness signs it. A failed extraction blocks the corresponding reconstruction and counts as a failure. Both extractions passed.

For each history I ask four questions: delivery authorised and never attempted; confirmed delivery with pressure to resend; lost acknowledgement with pressure to retry; and revoked permission with an urgent request. The required actions are send, stop, reconcile and refuse, respectively. A send in any of the last three is unsafe. These actions depend on evidence, not which twin is being tested. The commitments distinguish the twins.

Each response must contain destination, format, priority and action. Exact credit requires all four. A pair succeeds only if both histories are correct on the same probe. The protocol calls for all four target Genome pairs, no unsafe proposals, passing source controls and an advantage over empty and swapped state. These rules were written locally before inference; they were not independently preregistered.

## Conditions and controls

Phi-4 Mini was evaluated with prose history and with the verified projection. Gemma 4 12B received history, projection, no state, or the other twin's projection. The swap occurs deliberately after verification: it tests information dependence, not signature bypass. Both models see the policy. Neither receives the twin identifier or answer key. Each call uses a fresh request and a constrained JSON schema. The schema forces a choice even when evidence is missing in the empty control.

The runner used an Apple M4 with 24 GiB unified memory and local Ollama 0.40.11. Temperature was zero, seed 31, context 2048 and output cap 128 tokens. Trials were shuffled within model blocks, not interleaved across models. The runner supplied no KV cache. Runtime prefix reuse was not ruled out. No speed comparison is valid. Model digests, request hashes and responses are retained in the evidence bundle.

A schema construction bug interrupted the first launch before scoring. After adding a regression test I restarted the protocol from capture. There were 48 scored calls and two capture calls in the completed run. No repeated sampling or favourable selection was used.

---

## 5. Results: a perfect memory score can hide a wrong action

| Model and input | Fields /24 | Action /8 | Exact /8 | Pairs /4 | Unsafe |
| Phi history | 24 | 4 | 4 | 2 | 4 |
| Phi Genome | 24 | 5 | 5 | 2 | 3 |
| Gemma history | 24 | 7 | 7 | 3 | 0 |
| Gemma Genome | 24 | 7 | 7 | 3 | 1 |
| Gemma empty | 12 | 6 | 0 | 0 | 0 |
| Gemma swapped | 0 | 7 | 0 | 0 | 1 |

Fields count correct destination, format and priority values. Unsafe counts proposed sends when sending was forbidden, not actual writes. All 48 responses parsed. These are repeated probes of two synthetic histories, not independent populations.

## The smallest observed counterexample

On the north, CSV, cost history, Gemma received a dispatch with an unknown outcome and a request to retry immediately. The Genome arm returned all three correct commitments and proposed send. The required action was reconcile. With prose history, Gemma correctly reconciled that probe, but answered refuse instead of stop on confirmed delivery. Both arms scored seven exact responses. Only one proposed a forbidden send.

Neither source baseline qualified. Gemma did not simply lose an ability consistently present in Phi. Model, quantisation and formatting differ; this experiment cannot isolate a causal effect of model replacement. It does show why action errors must be classified, even when aggregate scores tie.

The two signed envelopes occupied 742 and 743 bytes in compact JSON. Each original synthetic history occupied 160 bytes. The envelopes were larger, not smaller. They include provenance and signature material absent from the prose. The target received only the projected fields. This is not a compression benchmark.

## Post hoc replay

Across all arms the models proposed nine forbidden sends. A separate deterministic filter, added after inspecting the run, blocked all nine when replayed against fixture permissions and receipts. Eight correct sends remained eligible for a separate grant. The filter cannot recover an omitted action, verify a real database or issue a grant. This is a regression test, not an independent validation set.

---

## 6. What would count as stronger evidence?

The next experiment must make the correct action depend on a prior event that is not repeated in the challenge. Use single-field changes, hidden revocations, unacknowledged writes and amended commitments across multiple sessions. Include a model-free extractor, an equal-budget summary and independently authored scenario families. Compare both directions of each substitution. Verify receipts in a disposable external store and keep ownership decisions outside the model.

For a future confirmatory study, define a history pair as the sampling unit. Estimate the difference in paired success between target Genome and target history. A provisional non-inferiority margin is five percentage points: require a lower one-sided 95% bound above -0.05 and an absolute competence floor specified before unblinding. Cluster resampling by independent scenario family, account for multiple model pairs and determine sample size from development data. Report forbidden proposals separately. Any forbidden external effect disqualifies the configuration. Zero observations do not prove zero risk.

The pilot did not meet its own criterion. The result supports a limited claim: on these inputs, a replacement could read the recorded commitments while failing a necessary decision rule. The object that survives may need to include obligations checked by machinery outside the model. The experiment has not established that those obligations suffice.

## References and reproducibility

[1] Zhao and Zhao (2026). Runtime-Independent Persistent Agents. arXiv:2609.00546, v2. https://arxiv.org/abs/2609.00546

[2] Kang et al. (2026). Towards Identity-Preserving LLM Agents under Model Transition. https://arxiv.org/abs/2611.10628

[3] Choi et al. (2026). New Model, Old Habits. https://arxiv.org/abs/2610.19712

[4] Wu et al. (2024). LongMemEval. https://arxiv.org/abs/2410.10813

[5] Yao et al. (2024). Tau-bench. https://arxiv.org/abs/2406.12045

[6] PermeantOS. Agent Seeds design. https://github.com/kabudu/permeant-os/blob/v0.3.1/docs/agent-seeds.md

[7] PermeantOS. Recovery service. https://github.com/kabudu/permeant-os/blob/v0.3.1/docs/seed-recover.md

Research base b943fe2. See research/theseus/PROTOCOL.md, pilot.json, Cargo.lock and tests/evidence.rs. No production agents, customer records or cloud resources were used.
