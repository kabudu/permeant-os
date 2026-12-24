# Project Theseus Observatory

Opt-in research tool for Unix. Record what an agent chose, what was
changed, and what happened later. No daemon, model calls, filesystem
watcher, transcript scraping or network client. Building or importing
does not enable observation. Only explicitly instrumented workloads
send events. This is separate from the shipping PermeantOS CLI.

## Start with one consenting workload

From research/theseus, build with current stable Rust. Replace the path
below with a **new directory** under a trusted, existing, local private
parent, outside source control, sync and backup folders. Use one store
per agent. Keep that store across sessions, not across unrelated agents.

```sh
cargo build --release --locked --features observatory --bin theseus-observatory
obs=./target/release/theseus-observatory
store=/absolute/private/agent-01
"$obs" init "$store"
"$obs" status "$store"
```

The store starts paused. After consent, run `"$obs" enable "$store"`.
Pause with `"$obs" pause "$store"`. Read the local JSON report with
`"$obs" report "$store"`. Status and reports work while paused. Pause
rejects incoming events, not just future sessions. Avoid buffering and
later backfilling events from paused periods.

## Connect the decision boundary

Use [observatory.py](observatory.py) from this directory. Create the
client only when the workload opts in. It calls a trusted absolute binary
path synchronously. An example inside an agent that already has a choice:

```python
from observatory import Observatory

sink = Observatory(binary_path, store_path)  # once per session
scope = dict(model=1, policy=2, context=10, options=[1, 2])
revision = sink.decision(scope, selected_code)
# Only if a person actually changed the choice:
if revised_code is not None:
    revision = sink.correction(revision, revised_code, actor="human")
# Only when the result is known; keep the exact revision with the job:
sink.outcome(revision, result_code, actor="tool")
```

Keep a private codebook outside the store: for example context 10 =
review routing, 1 = targeted checks, 2 = full suite. Never send prompts,
paths, account identifiers, secrets or text disguised as codes. Use
`sink.preference(scope, code, actor="human")` for an explicit statement,
not an inference from a correction. For retries preallocate
`event_id=sink.new_id()`, save it with the event and pass it to the
method. Preserve the session pseudonym for retries across restarts.

Other runtimes: `theseus-observatory record DIR` reads one JSON object
from stdin (4096 bytes maximum, then EOF). Example shape, not live data:

```json
{"kind":"decision","id":"ca379d67bd20400692498e254618b45a","session":"f54c087ca46e446981ef803d58101ece","scope":{"model":1,"policy":2,"context":10,"options":[1,2]},"choice":1}
```

All kinds need a fresh random 32-character lowercase hex id. Session
uses the same format. Model, policy, context and options are unsigned
16-bit codes. Supply 2–32 distinct sorted options; choice must be one.
Other kinds have only these fields besides id and kind:

- correction: parent, actor, choice. Parent is the previous decision or
  correction ID. One successor only, no unchanged choice.
- outcome: parent, actor, result (success/failure/cancelled/unknown).
  One outcome per revision, including earlier choices. A missing result
  is not a failure. Chains are limited to 64 addressable revisions.
- preference: scope, actor, choice.
- gap: missed (positive 32-bit count), reported explicitly by the caller.

Actor is agent, human, policy or tool. No other fields are accepted.
Success returns seq and duplicate. Reusing an ID with different data
fails. Treat nonzero status, exceptions or timeouts as unconfirmed;
retry the observation with the same ID, never the underlying action.
Keep observation failures outside your agent's action retry loop. If
events are known lost, report the count with `sink.gap(n)`. No automatic
detection of disconnected producers or proof of who submitted a claim.

## Interpret the evidence

Sequence numbers give local order. Times are receipt times in Unix
seconds, not inferred occurrence times. The report replaces parent IDs
with sequence numbers and omits session IDs. Markers include consent,
reported gaps and clock reversals. Daily UTC windows show original
choice shares and the previous observed day's shares for exactly the
same model, policy, context and available options. Separate counts cover
corrections by actor and results by actual choice on the day received.
Declared preferences show the previous statement from that actor class
within scope. Check sample and session counts, gaps and changing workload
mix before interpreting shifts. These observations are neither independent
witnesses nor evidence of behavioural identity by themselves.

## Storage and removal

SQLite transactions with full synchronous writes, per-store exclusive
file lock and authenticated AES-256-GCM event payloads. A separate random
key indexes identifiers using HMAC-SHA256. The store directory is 0700,
files 0600. The keys live in observatory.key **in the same directory**:
copying the whole directory or accessing the same user account exposes
the data. Use local disk encryption. Sequence, row sizes, control flags
and file metadata are not private. There is no protection against full
store rollback. Reports on stdout are plaintext; avoid shared logs.
Rotate before 100,000 rows including controls. No automatic expiry.

Stop producers and pause first. To deliberately remove this store's key
and database only, run `"$obs" purge "$store" --confirm`. This leaves the
directory intact. It cannot remove past copies, backups or SSD remnants.
Use a fresh directory for a new study.

## Verification

Neon's pre-test review informed encrypted storage, bounded writer locking,
gap markers and receipt ordering. Run from this directory:

```sh
cargo test --locked --features observatory
cargo build --locked --features observatory --bin theseus-observatory
python3 -B test_observatory.py target/debug/theseus-observatory
```
