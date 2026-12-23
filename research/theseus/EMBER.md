# Ember as an independent engine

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
The checkpoint is one Qwen2.5-0.5B-Instruct file (988,097,824 bytes).
A small executable does not imply a small deployment.

The separate replay APIs check a bound profile, prepare a private prefix
and continue it. They depend on USXF. Neither a token match nor a model
decision grants a write. The [existing MLX drill](../../docs/ember.md)
checks a public fixture with simulated fencing; it is not a general proof
of identical decoding. ACB-1 used Ollama, not Ember.

## Proposed seam

1. Keep a CPU inference core with no USXF or lease dependency: verified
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
