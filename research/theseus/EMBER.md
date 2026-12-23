# Deliberium Ember: embedded inference for recovery

[Qualification result](EMBER-RESULTS.md): cold restart gate failed.
Keep the engine embedded in PermeantOS. No independent release.

**Working name:** Deliberium Ember. Pitch: *Keep useful work going when
the model server goes down.* Use `deliberium-ember` as the proposed Cargo
name and `deliberium_ember` as the Rust import. Keep the existing
`permeant-ember` crate and CLI stable. No package was renamed or reserved.

The prefix matters: [OtherU already uses Ember for inference](https://www.otheru.ai/docs/ember-inference-engine/).
The crates.io sparse index returned 404 for both candidate spellings
on 2026-12-23. That is a point-in-time package check, not brand clearance.

**Decision: design for independent use now. Keep a single implementation
and prove its value before splitting repositories.** The product promise to
test is *continuity when the inference service disappears*. This is a
hypothesis about a useful specialisation, not a claim of market uniqueness.

## What can already be reused

The [Rust crate](../../crates/ember/Cargo.toml) exposes
[load_as, greedy and stream_greedy](../../crates/ember/src/lib.rs) on token
IDs. A host application can use these without a running PermeantOS daemon,
Python, network service or GPU. It still needs the exact local weights,
a compatible CPU build, and its own tokenisation and output handling.
The pinned Qwen2.5-0.5B-Instruct model has a 988,097,824-byte BF16
artifact and a 496,071,685-byte optional EQ8 representation. Budget for a
private snapshot too. The current decoder caps total context at 2,048 IDs.
A small executable does not imply a small deployment.

The separate replay APIs check a bound profile, prepare a private prefix
and continue it. They depend on USXF. Neither a token match nor a model
decision grants a write. The [existing MLX drill](../../docs/ember.md)
checks a public fixture with simulated fencing; it is not a general proof
of identical decoding. ACB-1 used Ollama, not Ember.

## What should run during an outage?

Use three paths. The host, not the model, chooses the permitted path.

1. **No inference.** If the signed task already specifies the complete
   computation, run it directly. The [EG10 ledger](../../crates/ember/src/eg10.rs)
   has a weight-free `local_report` for exactly this case. ACB-1's two
   service prices and explicit objective are another example.
2. **Local assistance.** For a genuinely ambiguous task, use a pinned
   CPU model to produce a private, checkable proposal. For example, read
   a previously unseen support update, identify which of several existing
   dispatches it refers to, and extract supporting text spans. Bind the
   output to the snapshot. The host verifies references and policy; an
   unresolved conflict or missing evidence goes to review. No autonomous
   resends, no fabricated receipts, no permission inherited across models.
3. **Handback.** For matching profiles transfer a verified cursor and
   token IDs. For a different model transfer evidence and pending duties,
   not incompatible token IDs. Revalidate before use. The application
   owns the effect ledger. Neither path changes who is allowed to write.

The first independent release should be a library, not another server.
A workload-level gate: on held-out messages grouped by customer, compare
accepted correct resolutions before service returns against both a
rule-only resolver and waiting for a warm worker. Count wrong resolutions,
abstentions, recovery deadlines, peak RSS and disk. Require more correct
resolutions at the same error budget before shipping local inference.
Don't claim a small model is useful merely because it generated tokens.

## Proposed seam

1. Extract the CPU inference core from the USXF-bound entry points in
   lib.rs, eg05/eg09.rs, eg10.rs and pocket.rs. Keep these adapters in the
   PermeantOS layer. The core needs verified
   local model bytes, bounded input and decode budgets, explicit precision,
   cancellation, token streaming, and opaque prepared prefixes bound to
   model, history, and execution profile. Reject mismatches before emission.
2. Make the seed adapter optional. Put signature, cursor, profile checks
   and handoff here; retain authority and effects in the host. PermeantOS
   can statically link both layers in its existing executable.
3. Add an optional text interface with pinned tokeniser and chat template,
   EOS, and incremental UTF-8 output. Require conformance fixtures and
   resource budgets for each new model. A second architecture should prove
   this interface before committing to a general model registry.

## Deciding experiment (not run)

Kill a GPU worker at a randomly chosen cursor. Deny the CPU worker network
access and Python. Supply signed history and preinstalled pinned weights,
not KV. Recover on CPU, generate 32 tokens privately, then pass the cursor
and token IDs to a fresh GPU process. Compare the combined stream against
a withheld uninterrupted reference. Inject a one-token mismatch in a
separately committed prefix and require rejection before release. For
unknown future tokens the reference is a lab oracle, not a runtime promise.

Use at least 30 previously unseen 1,920-token histories for each cold/warm
condition, with matched CPU hardware and a conventional CPU decoder as a
control. Include verifier and reload time. Record exact-match count,
abstentions, first validated token, end-to-end p50/p95, peak RSS, installed
and transferred bytes, and duplicate effects at a fenced test sink. Include
every timeout. Proposed target: p95 under 15 seconds through GPU handback,
no silent divergence on checked data and exactly one authorised effect per
successful recovery. Report failures separately from latency. If this
cannot outperform simple restart on useful availability at comparable
cost, keep Ember a focused embedded component.
