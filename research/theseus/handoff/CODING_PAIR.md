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
