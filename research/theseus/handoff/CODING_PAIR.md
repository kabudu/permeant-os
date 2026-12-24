# Two coding models: preregistered continuation test

Use the same SDK input, function prompts, Docker sandbox, scoring and
single correction per stage as QUALIFICATION.md. No answer edits. Qwen2.5
Coder 14B and DeepSeek Coder V2 16B pins are in coding_pair.py. Both must
pass 14/14 and 22/22 independently before any cross-model inference.
The two directions are separate, not independent samples of general ability.

Write each seed after decoder validation and before generating restore_graph.
Recheck its exact digest and contents in a new process. Pass only the SDK,
the source decoder and the outstanding task with standard output instructions.
The generator unloads its model between calls. No source answer, KV cache,
chat, previous target answer or sample solution is available to the model.
The decoder is executed without modification inside disposable containers.
The local digest is an integrity check, not a signature or host-loss test.

Require 22/22 in each direction including changed decoder roles. Separately
test a real SDK-generated header, remove the source function and move a token
between adjacent turns while preserving the original flattened sequence.
The latter must move the reconstructed boundary. A changed token value must
propagate or be rejected by an integrity check (ValueError alone does not
prove propagation). These additional probes never provide repair feedback.
Do not classify a blocked transfer as a failed recovery or as success.

From research/theseus with Docker, local Ollama and pinned weights:

    python3 -B handoff/coding_pair.py handoff/coding-results

For offline scoring use the same path with --replay; no model required.
Generated model outputs are untrusted. Do not import them.

## Outcome

Original protocol eac7f42. Neither model qualified. All scores replayed
in the sandbox. Decoder checks passed (initial → allowed correction):

| Model | Frozen prompt | Exploratory SDK context |
|---|---:|---:|
| Qwen2.5-Coder 14B | 9 → 9 | 11 → 12 |
| DeepSeek-Coder-V2 16B | 5 → 5 | 4 → 4 |

In the frozen run, neither decoder passed a valid-input case. Qwen unpacked
the dict as a pair; DeepSeek produced an extra turn. The separate exploratory
arm supplied the SDK producer, an example and explicit validation requirements.
This was informed by first-run failures, not an independent replication.
Qwen accepted boolean boundaries and tokens. DeepSeek paired each role with
the start rather than end boundary. Neither arm reached native restoration
or cross-model transfer. No recovery rate or continuation claim follows.

Replay the follow-up with:

    python3 -B handoff/coding_pair.py handoff/coding-context --sdk-context --replay

Both archived runs exit 1 for no eligible pair. The extra probe has only
been exercised on controls. No generated code was installed in the SDK.
