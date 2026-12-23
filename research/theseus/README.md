# Project Theseus | ACB-0

An isolated, unpublished Rust experiment. It cannot grant leases, call a tool
or submit work to PermeantOS. No product dependency or change to Agent Seeds.
See the [protocol](PROTOCOL.md), [roadmap](../../docs/theseus.md) and
[research paper](../../paper/theseus/theseus.md).

## Replay without inference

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
