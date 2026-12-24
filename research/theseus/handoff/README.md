# Finish an interrupted SDK repair

Frozen task against 08bf8c0. Reproduce the actual Python SDK's fragmented
header failure, plan the repair and implement a bounded reader. Require
all four helper checks before transfer. Kill the worker by normal exit,
verify model unloaded. New stateless worker, opposite model. Give both arms
the original goal and helper, only one the compact state. No source prompts,
KV, original implementation or test transcript as replacement inputs.
One generation per arm, no repair retries. Local process isolation only:
Ollama and this host remain up. The code artifact is external to the genome.

Require all eleven codec checks plus preserved helper and two uses.
Report control separately. No claim about identity or general engineering
ability. Treat generated code as untrusted: disposable resource-limited
containers only, never import evidence. No SDK changes or deployment.
