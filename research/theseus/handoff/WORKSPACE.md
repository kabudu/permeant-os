# Native repository checkpoint drill

25 December 2026. Codex and Antigravity Gemini Neon High. Two live directions,
one trial each. Same coding contract and acceptance controls as FRONTIER.md.
This run uses the Rust workspace CLI and its signed USXF file envelope,
not the PAS1 byte-token bridge.

| Source → target | Envelope | Restore | To tested completion |
|---|---:|---:|---:|
| Codex → Neon | 7,974 B | 172 ms | 86.599 s |
| Neon → Codex | 8,758 B | 62 ms | 19.275 s |

Each agent started from an isolated Git fixture containing the real Python SDK
memory graph module. The watcher recorded an initial generation, then the
harness stopped both the live source process group and watcher after publication
of an edit. The original directory was renamed offline. The native CLI restored
from a separate standby clone. Timing starts just before restore, excludes
detection and shutdown, and includes target invocation and evaluation in
the final column. The full task here includes the SDK text for the CLI agents.
These are tiny local clones, not latency estimates for arbitrary repositories.

Both directions preserved decoder bytes and passed 14 decoder and 22 full
checks. Role and turn-boundary interventions changed the result; removing
the decoder broke it. Neon propagated the changed token. Codex raised
ValueError because it checked hashes of the reconstructed tokens. Neither
agent needed a retry. The watcher knows file names but no Python semantics.
Agent selection, interruption and restart are harness actions. The separate
CLI integration test covers a syntactically incomplete edit, not a claim
that either live agent was interrupted mid-function.

From research/theseus, with the pinned Docker evaluator image:

    python3 -B handoff/workspace_run.py --replay handoff/workspace-results

Replay verifies saved code, not the live publication or timing. To repeat
live with authenticated CLIs and an Ember-enabled binary, use a fresh output
directory and run both directions (may incur agent charges):

    python3 -B handoff/workspace_run.py ../../target/debug/permeant-cli fresh codex neon
    python3 -B handoff/workspace_run.py ../../target/debug/permeant-cli fresh neon codex

Generated code is evidence only. Do not import on the host.
