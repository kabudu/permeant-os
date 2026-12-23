# PermeantOS documentation

[Start with two local examples](start.md): move a test job, then recover one
after a bad token. No GPU, cloud account or model download required.

## Choose a task

| I want to… | Start here |
| --- | --- |
| Move work between machines | [Supported models and runtimes](model-runtime-validation-matrix.md) · [Adapter protocol](runtime-adapter-protocol.md) |
| Understand what moves with the agent | [Memory, tools and files](agent-memory-graph.md) |
| Recover automatically | [Service setup](seed-recover.md) · [Who can write](native-voters.md) · [Ember CPU inference](ember.md) |
| Review the Agent Seeds design | [Proposal](agent-seeds.md) · [Experiments](seed-drill.md) · [Release notes](releases/v0.3.0.md) |
| Check a claim | [Migration evidence](evidence-index.md) · [Historical benchmarks](migration-snapshot.md) · [Recovery tests](seed-drill.md) |

## Installation and releases

- [README](../README.md): project status, supported paths, and quick start.
- [Deployment and testing guide](deployment-and-testing-guide.md): local daemon,
  one-command starter demo, simulated migration, benchmark collection, and
  cloud-host workflows.
- [Release artifacts](release-artifacts.md): build and validate checksummed
  binary bundles, verify archives, and install `permeant-cli`.
- [Crate and SDK publication plan](crate-and-sdk-publication-plan.md): package
  metadata, release manifest consistency, guarded Rust crate publishing, and
  deferred Python package release steps.
- [Publishing policy](publishing-policy.md): ownership, credentials, signing,
  rollback, and guarded production release enforcement.
- [Versioning policy](versioning-policy.md): schema, report, artifact, and
  lightweight release versioning rules.

## Evidence And Claims

- [Evidence index](evidence-index.md): public claim-to-proof map with commands,
  CI jobs, and known limitations.
- [Model/runtime validation matrix](model-runtime-validation-matrix.md):
  validated and planned model-family/runtime profiles.
- [AWS long-horizon proof](aws-real-runtime-long-horizon-2026-06-21.md):
  Qwen2.5 MLX-to-AWS-vLLM 128-token continuation evidence.
- [AWS QATQ exact complex proof](aws-real-runtime-qatq-exact-complex-2026-06-22.md):
  Qwen2.5 MLX-to-AWS-vLLM exact-QATQ live migration with complex Agent Memory
  Graph resume, reverse runtime import, return-home continuation, and explicit
  compression caveat.
- [AWS standalone QATQ compression proof](aws-real-runtime-qatq-standalone-compression-2026-06-22.md):
  live MLX-to-AWS-vLLM migration using the standalone QATQ crate, exact
  128-token continuation, reverse/return-home proof, and a passing QATQ <= raw,
  zstd, and lz4 live compression gate.
- [QATQ standalone compression gate](qatq-standalone-compression-gate-2026-06-22.md):
  standalone QATQ crate compression proof on the same 47 MB full-KV bundle,
  beating raw, `zstd`, and `lz4` while preserving exact bytes.
- [TinyLlama AWS proof](aws-real-runtime-tinyllama-2026-06-21.md):
  raw-transfer non-Qwen structural E2E validation.
- [llama.cpp canonical KV proof](llama-cpp-cross-runtime-canonical-kv-proof-2026-06-21.md):
  local MLX-to-llama.cpp canonical KV feed evidence.

## Runtime And Adapter Authors

- [Runtime adapter protocol](runtime-adapter-protocol.md): command-backed
  extractor/injector contract.
- [Agent framework adapters](agent-framework-adapters.md): capability manifests,
  compatibility matrix, conformance rules, and report generation.
- [PyTorch target adapter](pytorch-target-runtime-adapter.md): reference target
  runtime adapter and evidence criteria.
- [llama.cpp target adapter](llama-cpp-target-runtime-adapter.md): llama.cpp
  capability probe, state binding, and raw KV writer boundaries.
- [Target import worker](target-import-worker.md): vLLM target import worker
  contract.

## Agent Memory Graph

- [Agent Memory Graph v0](agent-memory-graph.md): schema specification for
  conversation, tools, artefacts, retrieval memory, pending work, provenance,
  and KV spans.
- [Agent Memory Graph threat model](agent-memory-graph-threat-model.md):
  graph import trust boundaries and policy checks.
- [Graph-attached KV migration plan](graph-attached-kv-migration-plan.md):
  graph/KV transaction binding acceptance criteria.
- [Machine-readable schema](schemas/agent-memory-graph-v0.schema.json): JSON
  Schema served publicly at
  `https://www.permeantos.org/schemas/agent-memory-graph-v0.schema.json`.

## Transport And Cloud Validation

- [Production transport](production-transport.md): secure transport profile,
  binary frames, fallback ladder, and replay rejection.
- [AWS real-runtime E2E runner](aws-real-runtime-e2e-runner.md): preflight,
  run, status, cleanup, GitHub evidence jobs, and cost controls.
- [AWS prewarm image](aws-prewarm-image.md): conservative bootstrap acceleration
  without always-on infrastructure.

## Benchmarks And Planning

- [Benchmark summary tooling](benchmark-summary-tooling.md): manifest summary
  reports for release notes and evidence tables.
- [Fidelity horizon suite](fidelity-horizon-suite.md): multi-horizon
  continuation comparison.
- [Context benchmark matrix](context-benchmark-matrix.md): larger-context
  planning with target context-window checks.
- [Transfer quantization comparison](transfer-quantization-comparison.md):
  raw-vs-quantized manifest comparisons.
- [Adaptive transfer codecs](adaptive-transfer-codecs.md): raw, FP8, and future
  codec planning with fallback semantics.
- [QATQ PermeantOS feedback](qatq-permeantos-feedback-2026-06-22.md):
  exact migration artifact contract, AWS exact-QATQ live migration feedback,
  standalone compression-gate feedback, and remaining live-AWS integration work
  before QATQ is folded back into the production path.

## Current Limits

- PermeantOS is pre-1.0; supported claims are bounded to validated paths.
- GitHub Release publishing, Rust crate publishing, and signed macOS assets are
  enabled only through the guarded manual `Real Release` workflow and protected
  environments. Python package publishing remains deferred.
- Check [Agent Seeds requirements](seed-recover.md#supported-workloads) before deployment.
  A successful simulation does not
  qualify a model for live migration or a service for automatic recovery.
