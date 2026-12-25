# Can another coding agent finish the interrupted SDK task?

Yes for this two-file assignment, in both directions. One live local trial
per direction, run concurrently. Times are observations, not service targets.
All columns except packet size are milliseconds from killing the source group.

| Source → replacement | USXF bytes | Loss observed | Replacement spawned | Replacement exited | Verified |
|---|---:|---:|---:|---:|---:|
| Codex → Antigravity Neon | 7,974 | 107 | 151 | 94,377 | 95,258 |
| Antigravity Neon → Codex | 8,926 | 99 | 184 | 18,973 | 20,338 |

The [workspace service](../../../docs/workspace.md) started both CLIs.
The driver killed the source after the first changed checkpoint with
decoder.py present and restore.py absent. It never invoked restore or
prompted a replacement. Restoration itself took 43 and 84 ms respectively.
The original assignment specified the file order and immutability rule up
front. This tests continuation, not discovery of an unknown task, transfer
of chat history or survival of host failure.

Each replacement finished restore_graph in a fresh checkout. The decoder
matched the interrupted file byte for byte. Both passed 14 decoder checks,
22 integrated checks and four interventions: round-trip a real SDK header,
alter a decoded token, shift a turn boundary and remove the decoder.
Both changed outputs followed the interventions, and neither solution worked
without the decoder. Reusing the job directory failed before another launch.

## Reproduce

From the repository root with Python and the local Docker image pinned
in drill.py, replay the saved code in isolated containers:

```sh
python3 -B research/theseus/handoff/autonomous.py --replay research/theseus/handoff/autonomous-results
```

Replay verifies code and scores, not live timings. For fresh trials install
and authenticate both CLIs on PATH (provider charges may apply). Use a new
results directory; existing evidence is never overwritten.

```sh
cargo build --locked -p permeant-cli --features ember
python3 -B research/theseus/handoff/autonomous.py target/debug/permeant-cli fresh-results codex
python3 -B research/theseus/handoff/autonomous.py target/debug/permeant-cli fresh-results neon
```
