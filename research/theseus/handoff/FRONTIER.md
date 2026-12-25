# Live coding agent handoff

Both directions passed on 25 December 2026. Codex CLI 0.180.0-alpha.5.1
(default model, not independently pinned) and Antigravity CLI 1.6.3
(gemini-4-neon-high). Both uninterrupted controls passed: Codex in 30.489 s
and Neon in 112.947 s of CLI time. Fresh sessions generated distinct
decoder artifacts in the interruption runs. No retries or manual edits.

| Direction | Source before stop | Payload | Sealed | Codec and checks | Target CLI | Cut return to accepted |
|---|---:|---:|---:|---:|---:|---:|
| Codex → Neon | 17.755 s | 2,126 B | 9,311 B | 0.417 s | 90.055 s | 91.863 s |
| Neon → Codex | 87.518 s | 2,712 B | 11,654 B | 0.197 s | 16.189 s | 17.509 s |

Both sources exited nonzero with restore.py absent. Each replacement kept
the source decoder byte-for-byte (1,374 and 1,929 bytes respectively).
All 14 decoder checks, all 22 full checks and all four additional probes
passed in each direction. Both reproduced the altered token value, not just
a rejection. Both negative packet tests passed. Offline replay reproduced
the outputs and controls. See frontier/ for the exact generated functions,
scores, receipts and timings. No claim about population latency.

The assignment adds a validated conversation decoder and metadata restore
function to the Python SDK. Research only; generated code is not installed.
Use the isolated Docker evaluator, not an import on the host.

Protocol: 07ef8bc, SDK at 71640f2. Both CLIs must finish the whole ticket
independently, then start again as source in a fresh directory. The controller
polls for the first parsed file, terminates its own live source process group
before restore.py exists, checks for late edits, then removes the original
directory. Its in-memory capture is scored in a disposable container.
A candidate is rejected unless all 14 decoder checks pass.

The PermeantOS research adapter selects the remaining ticket by the completed
file, binds the SDK digest and stores the exact decoder and pending issue in
a signed, encrypted PAS1 packet via the unmodified usxf-core seed_codec example.
UTF-8 bytes are experimental token IDs, not language model KV or a supported
production profile. The controller passes no full native solutions, chat,
original workspace paths or private runtime state. The SDK base and edit protocol
are supplied by the controller. After rejecting a damaged packet and a stale
epoch, it opens the valid seed with a locally held trusted head, validates
the decoder again and materializes it read-only in a fresh workspace.
The target writes only restore.py. A different CLI invocation performs each
role; no CLI resume or hand-written handoff summary.

Success requires exact decoder preservation, 14/14 decoder, 22/22 integration
(including role substitution) and controls for a real SDK-generated header,
token substitution, changed boundaries and absence of the decoder. A changed
token can propagate or trigger integrity rejection. Acceptance timing starts
after source exit and temporary directory cleanup and includes source grading,
packet controls, target invocation and final tests. Not time to first token.
Same host and controller throughout; no distributed fencing, production CLI
activation, remote host failure or proof of independence from provider-side
memory. One run per direction cannot establish general reliability.

Replay from research/theseus using the local evaluator image pinned in drill.py:

    cargo build --manifest-path ../../Cargo.toml --locked -p usxf-core --example seed_codec
    python3 -B handoff/agents.py handoff/frontier ../../target/debug/examples/seed_codec --replay

Replay executes saved code in the sandbox, not live CLI requests. The wire
packet is regenerated with fresh ephemeral keys; compare restored bytes and
wire size, not the randomized wire digest. Use a new empty output directory
and omit --replay to run live (requires authenticated codex and agy CLIs).
