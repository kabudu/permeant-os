# Task-specific recovery qualification

Research only, not a production scheduler. Protocol 813bc48, with Phi
added as a fallback screen after Qwen failed. Local MLX Qwen3.5 4B
4-bit (mlx-lm 0.31.3) and Ollama Gemma 4 12B and Phi-4 mini. The independent
variable includes runtime and output format (Qwen plain vs Ollama JSON);
this is not a ranking of underlying architectures.

Each model must implement a validated conversation decoder (14/14) and
use its own implementation to restore an SDK AgentMemoryGraph (22/22).
One correction per stage, with named failed tests and exception types.
These are qualification cases, not unseen evaluation. Independent hash
fixtures use network-order uint32s. A substitution probe changes only
decoder output roles; a restoration that ignores them fails. A separate
reference and negative control in test_dependency.py validate the probe.
No reference code enters prompts.

| Candidate | Decoder first → final | Restore first → final |
|---|---|---|
| Qwen | 8 → 10 | not run |
| Gemma | 13 → 14 | syntax error → 19 |
| Phi | 8 → 8 | not run |

Gemma produced a 2,100-byte research checkpoint but did not qualify:
both out-of-range token cases raised OverflowError instead of ValueError;
the function iterated decoded turns without using them. No eligible pair,
so zero attempts. This gives no cross-model completion rate.

Qualification is computed from local runs and scoped by task digest and
model revision. It is not signed attestation. The task is independent
completion by the same model across calls, not continuous KV residency.
Only a qualified pair may exchange the decoder; the recovery prompt is
the same outstanding ticket with the other model's decoder substituted.
A new eligible pair would require a new experiment.

From research/theseus, with the original Docker image available:

    python3 -B handoff/test_qualify.py
    python3 -B handoff/test_dependency.py
    python3 -B handoff/qualify.py handoff/qualified --replay

Replay exits 1 for no eligible pair. Treat generated material as untrusted;
do not import or deploy it. Fresh runs require local weights, mlx-lm,
Ollama and a new output directory.
