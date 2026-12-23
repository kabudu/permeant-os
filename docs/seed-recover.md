# Recover an agent

Agent Seeds is included in the v0.3.0 Linux and Apple silicon binaries.
[Try the two local examples](start.md)
before provisioning voters.

## Supported workloads

- **One active job per agent.** Choose the token count in advance and always
  take the most likely next token (greedy decoding). Sampling and open-ended
  generation are outside this scope.
- **Prepared standby.** Install the [approved Qwen2.5-0.5B-Instruct weights](ember.md#run-the-offline-drill)
  separately. A seed carries neither weights nor the model cache. Use the
  Unix CLI with Ember, private credentials and a replay key shared only by
  the publisher and standby. `permeant-cli doctor` checks the build only.
- **Automatic takeover.** Start the publisher and standby watcher before
  sending work. Protection starts with the first approved checkpoint.
  Two of three [voters](native-voters.md) must agree before a replacement can
  write. Without a majority, recovery waits.
- **External effects.** Configure the archive worker for SQLite reports,
  JSON files or PostgreSQL reports. Check its acknowledgement before treating
  delivery as complete. Writes outside these tools are not protected.

## How recovery works

Use `seed-publish` to protect a live stream and `seed-recover` to finish
a **fixed-length greedy text continuation**
after losing its source. Ember generates the first tokens from two signed
PAS1 records. A local MLX worker reconstructs the cursor, reproduces the
Ember tokens and continues on the same cache in MLX mode. In CPU-only
mode Ember completes the entire remaining sequence. If the tokens or cursor
disagree, nothing is published. A service can reuse its worker across jobs.

Unlike a drill, this command can block the source and write a real result.
By default its only effect is one token receipt in the quorum. Service jobs may
also update persistent state and run the [archive tool](#durable-agent-state-and-archive-tool).
It does **not** fence arbitrary files or execute commands supplied by a model.

## Choose a command

| Goal | Command | Can write a result? |
| --- | --- | --- |
| Check signatures and continuity | `seed-verify` | No |
| Compare recovery options | `seed-plan` | No |
| Protect an active stream | `seed-publish` | Yes |
| Generate tokens privately | `ember-resume` | No |
| Check readiness | `seed-recover --check` | No |
| Automatically finish one job if publication stops | `seed-recover --watch` | Yes |
| Take ownership and finish the request | `seed-recover` | Yes |
| Validate worker configuration and voting membership | `seed-archive --check` | No |
| Deliver an approved effect and rearm | `seed-archive --once` | Yes |

Commands ending in `-drill` are tests. Use disposable infrastructure for them.

## Set up background protection once (Linux)

Start [three native voters](native-voters.md) first. Copy their cluster
name and service endpoints into every controller configuration.

Use this for **one active job per agent**. A trusted application submits
each job to a private Unix socket. The publisher starts on demand. A
separate, warm standby watches for interruptions across successive jobs.
Neither requires a recovery command when a host fails.

1. On two separate hosts, use a dedicated service account. Install the
   Ember-enabled CLI at `~/.local/bin/permeant-cli` and provision the
   [independent setup](#survive-loss-of-both-machines) below. Use a
   dedicated replay key per protected service, shared only by its publisher
   and standby. Rotate between jobs, never while a request is pending.
2. On both, put `recovery.json` in `~/.config/permeant/` with absolute
   paths, `"service": true`, `"continuous": true`, `"runtime_tokens": 0`,
   and identical total token counts. Use a unique agent name (1–63 ASCII
   letters, digits, dots, hyphens or underscores). Enable lingering for
   the dedicated account so its user services start at boot without login.
3. Copy the matching [user units](../deploy/systemd/user/) to
   `~/.config/systemd/user/` and run `systemctl --user daemon-reload`.
   On the standby enable `systemctl --user enable --now permeant-standby.service`
   and check its journal for “Ember standby ready”. On the publisher enable
   `systemctl --user enable --now permeant-publish.socket` (install the
   matching `permeant-publish@.service` too).

The trusted application connects to `$XDG_RUNTIME_DIR/permeant.sock`.
Send one compact job JSON line (below), then the verified source's stream
of decimal IDs, one per line. Never let the source supply the header.
Use a fresh request digest per job. The socket is **input only**: closing
it is not confirmation. The authenticated quorum receipt lives at
`/permeant/v1/<agent>:<64 hex digits>/results/sha256:<64 hex digits>`.
Do not submit new work until the previous receipt is confirmed.

The first approved token reserves `/permeant/services/<agent>`. Each cut
renews a two-second publication lease. If publication stalls, even due to
a slow token, the standby can take over. Both completion paths clear the
reservation in the receipt transaction. Systemd restarts the watcher on
failure; its warm model is reused between jobs. The socket worker's
private local files are temporary. The quorum retains encrypted backups
and receipts; plan retention and protect ledger access. An expired or
invalid pending seed requires operator reconciliation, not automatic
deletion. Stop intake with `systemctl --user stop permeant-publish.socket`
and drain pending work before stopping the standby.

While publication is live, a warm service standby can use a repeated
quorum revision to prepare Ember's input. It verifies the sealed pair and
rebuilds one private attention cache locally. This uses CPU and memory
even if the publisher survives. It transfers no KV data and selects no
token. A newer revision invalidates the prepared state. The standby must
still observe publication expiry and obtain the normal fenced grant.
Before using the cache it verifies the pair again and compares every
input ID. MLX replay, token selection and result submission stay after
the grant. A cold standby can recover without any prepared state.

### What happens after a restart

Upgrade the publisher, standby and archive worker together after draining
the service (no reservation or pending effect). Older pending jobs lack
the new protection record. Never delete a fence to unblock an upgrade.

Read `/permeant/protection/<agent>` for the latest request and phase.
The quorum revision, not a local file or the job's epoch, identifies
the writer. A fresh service has no record until the first approved cut.

* `publishing`: each cut advances the record with the checkpoint.
* `recovering`: the standby has fenced the publisher. If it dies, another
  standby waits for its lease to expire and claims a higher revision.
* `pending`: the receipt is durable. Only the matching effect can run.
  A restarted worker checks quorum again and retries using the same ID.
* `armed`: the receipt (or, for tools, the effect acknowledgement) made
  the service ready for the next job in the same transaction.

The trusted application still supplies each new job. A failed recovery
replays the latest published cut, not uncommitted Ember output. Keep the
quorum and idempotency records durable. No quorum means no new permission.

AWS service drill: one clean job followed by
simultaneous source and publisher loss, without restarting the standby.

### Offline MLX handoff on Apple silicon

The Linux units above default to Ember only. For an Apple silicon standby
with no MLX installation, prepare an [approved offline bundle](ember.md#provision-an-isolated-worker)
on a trusted build machine. Use `pack-small` instead of `pack` for a
smaller archive. Approval must cover the complete executable contents.
Distribute the lowercase SHA-256 separately from the archive and agent.
Preposition the pinned model, matching adapter, archive and ABI-compatible
Python interpreter. No package manager or internet access is required.

Example fields for both service configs (paths local to each host; only
the standby opens the archive):

```json
{
  "service": true, "continuous": true,
  "ember_tokens": 40, "runtime_tokens": 16,
  "mlx_python": "/opt/homebrew/bin/python3.12",
  "mlx_script": "/opt/permeant/seed_mlx.py",
  "runtime": {"bundle": "/opt/permeant/runtime.zip", "sha256": "<64 lowercase hex digits>"}
}
```

For continuous publication, `ember_tokens` is the **total output budget**.
Reserve up to `runtime_tokens` of the remaining output for MLX, leaving
at least one token for Ember. With 30 tokens published in this example,
Ember produces one and MLX produces nine. With one left, Ember finishes
alone. The quorum policy must match the split at the approved checkpoint.

Start the normal watcher before intake. It authenticates the archive,
extracts to private temporary storage, verifies the snapshot and loads MLX
once before announcing readiness. Allow space for the uncompressed files
and memory for both models. Each handoff creates a new MLX cache and
checks the bridge and cursor before committing the continuation. A mismatch or
worker failure stops completion; the supervisor must restart the watcher.
Never run untrusted workloads under the service account. A forced kill can
leave private staging files behind; clean them only after the worker exits.

## Durable agent state and archive tool

Enable the worker **before** sending workflow jobs. On a trusted Linux
host install the same Ember-enabled `permeant-cli` executable and
the [archive unit](../deploy/systemd/user/permeant-archive.service)
as above. Create `~/.config/permeant/archive.json` with the same
`agent`, `cluster` and `endpoints`, its own `tls` directory, and
`database` pointing to a private, durable SQLite file. No model or replay
key is needed. Enable `systemctl --user enable --now permeant-archive.service`.

Run `permeant-cli seed-archive --config archive.json --check` before enabling
the unit. This checks configuration and quorum membership, not sink access.
Without a flag the worker continuously delivers pending jobs. With `--once`
it emits one JSON line (`idle` or `effect_confirmed`) and exits. The
`inserted` field is false on confirmed replay. Errors go to stderr with a
nonzero status. Stop legacy workers before switching the service unit.

Add this optional field to the trusted job header:

```json
{"workflow":{"previous":null,"updates":{"project":"Orchid","step":"draft"},"tool":"archive_tokens"}}
```

For the next job set `previous` to the prior workflow request digest and
send only changed fields. Read `/permeant/state/<agent>` for the current
request, merged string memory, completion count, epoch and token cursor.
Memory is application state, not automatically injected into the prompt.
Keep secrets out of the workflow: the signed seed binds its digest but
the trusted ledger and archive store these fields in plaintext.

The receipt transaction updates state and queues the effect together.
Wait for `/permeant/effects/<agent>/<request>` **before** submitting the
next job. A pending effect blocks new publication. A missing acknowledgement
is not evidence of a failed write.

### Choose a trusted adapter

Existing configurations enable only `archive_tokens`. To support both local
tools, set `"allowed_tools": ["archive_tokens", "publish_json"]` in
**both** publisher and standby recovery configs. An empty list disables
workflow tools. In the worker's `archive.json`, replace `database` with:

```json
{"adapters":{"archive_tokens":"/srv/permeant/reports.sqlite","publish_json":"/srv/permeant/reports"}}
```

Provision the report directory first (service owner, mode 0700). Drain
pending work before restarting the services with changed settings. Select
one tool per job using `workflow.tool`. The signature binds its name; the
job cannot supply a destination, script, or command.

- `archive_tokens` stores a report and increments a counter in one SQLite
  transaction keyed by service and request.
- `publish_json` writes the receipt and merged state to
  `<agent>-<request hex>.json`. Use a private, durable POSIX filesystem
  supporting hard links and directory sync. Only consume final JSON names,
  never temporary `.pending-*` files. Publication never replaces an
  existing file. Keep it unchanged for the lifetime of the request.
- `postgres_report` stores the report and increments a per-agent job
  counter in one PostgreSQL transaction on an independent database host.

All workers and retries must use the **same durable destination** for a
given tool. Both adapters reject conflicting content and acknowledge exact
replays. A disabled or conflicting route leaves the effect pending: fix
the configuration or reconcile the original write before resuming.
This does not guarantee duplicate suppression for third-party APIs.

### PostgreSQL setup

1. Provision a dedicated database and a non-owner login called
   `permeant_worker`. As the schema owner run
   [seed_archive.sql](../deploy/postgres/seed_archive.sql) once with
   `psql -v ON_ERROR_STOP=1 -f deploy/postgres/seed_archive.sql`.
2. Use the native `seed-archive` worker. Its PostgreSQL client requires
   TLS and verifies the configured hostname against the operator CA.
3. Add `postgres_report` to both recovery configs' `allowed_tools`. Add
   `"postgres_report":"/etc/permeant/postgres.json"` inside the worker's
   `adapters`. An example private connection file:

```json
{
  "host": "db.internal",
  "dbname": "reports",
  "user": "permeant_worker",
  "sslrootcert": "/etc/permeant/ca.crt",
  "sslcert": "/etc/permeant/worker.crt",
  "sslkey": "/etc/permeant/worker.key"
}
```

Before enabling delivery, have the trusted HA operator write a JSON value
at `/permeant/sinks/<agent>/postgres_report` in the same native quorum:

```json
{"host":"db.internal","address":"192.0.2.17","port":5432,"dbname":"reports","user":"permeant_worker"}
```

Replace the example IP. Only the HA operator should be able to change
this key. Workers pin the approved IP and verify the TLS hostname; missing
approval, conflicting configuration and multi-host fallback block writes.
Drain in-flight writes and fence the old database before switching this
binding. The replacement must contain prior reports and deduplication
records. The quorum check and SQL commit are not one transaction; changing
the binding alone cannot revoke an already open database transaction.

Use a server certificate matching the host. The adapter enforces verified
TLS. Use a private `passfile` for password authentication instead of client
certificates; keep secrets out of job headers. Restrict network access to
the worker. Select `"tool":"postgres_report"` in the job workflow.

If commit confirmation is lost, the worker exits without acknowledging
the outbox. Its systemd restart retries the same service/request pair.
An existing identical payload succeeds without a second increment. A
different payload stops delivery. Keep reports and counters together and
use one durable writable primary at a time.

PermeantOS does not promote a database replica. Fence the original primary independently before selecting a new writable server. See the [fault harness](../tests/seed_postgres_fault.py) for isolated tests only.

## Protect a live stream

On a trusted Unix host **separate from the source**, build with the ember
feature. Use the recovery.json example below with these changes:
set `continuous: true`, `runtime_tokens: 0`, and `ember_tokens` to the
**total** output length (2–128). Omit `mlx_script` and `mlx_python`.
CPU recovery uses native mTLS and needs no interpreter. Optional MLX
handoff still needs matching `scripts/seed_mlx.py` from the source tree.
Use a fresh agent namespace with no source key. The publisher needs
permission to update source and the recovery keys. Give none to the source.

Supply a private job.json from the trusted operator, not the source:

```json
{
  "session": "draft-1",
  "epoch": 1,
  "request": "sha256:REPLACE_WITH_64_LOWERCASE_HEX_DIGITS",
  "prompt": [3889, 2660, 517]
}
```

Use a unique request digest and the exact prompt token IDs. Feed a
private pipe from the remote inference process: one decimal token ID per
line, no prompt echo or logging. The example uses a named pipe already
connected to that process.

```sh
umask 077
permeant-cli seed-publish --config recovery.json --job job.json --state-dir checkpoints --check
permeant-cli seed-publish --config recovery.json --job job.json --state-dir checkpoints \
  --recover-on-loss --idle-seconds 30 < source.fifo > receipt.json
```

The local check validates job bounds and model weights only. During
publication, an independent mixed-precision Ember decoder verifies every
ID. A new private directory holds immutable PAS1 pairs named by head
digest. Each pair uses the same prefill and the growing continuation.
The publisher flushes the pair before advancing the quorum-approved head
by conditional transaction. A source fence, changed revision, existing
result or active recovery owner prevents further publication.

After at least one approved token, early EOF, a malformed or divergent
token, or a silent stream triggers `seed-recover` if enabled. Otherwise
the command stops. Before the first approved token it fails closed.
Publication and quorum failures are not source-loss signals. The final
token normally commits the source receipt without a takeover. Both paths
return the full requested continuation. Progress appears on stderr.
Allow for buffered tokens between source loss and its detection.

Keep the directory private: pairs contain the replay key. For manual
retry use only the pair matching the current quorum source head, never
the newest file. A staged file may not have committed. With
`--recover-on-loss`, the publisher must survive the source.
Pairs expire ten minutes after job start.

### Survive loss of both machines

Before starting the job, provision a separate standby with the same pinned
Ember weights, its own trusted quorum credentials and the continuous config
above. Generate 32 random **raw bytes** once per job and securely install
this secret on the publisher and standby only (mode 0600). Set
`"replay_key_file": "/run/secrets/replay.key"` on both. Do not give the
key to the source or put it in the quorum.

Start the standby under a service manager before the publisher. Use private
output files on both machines and restart the standby on failure with backoff.

```sh
# Standby
umask 077
permeant-cli seed-recover --config recovery.json --watch > receipt.json

# Publisher (separate host, no --recover-on-loss)
umask 077
permeant-cli seed-publish --config recovery.json --job job.json --state-dir checkpoints \
  < source.fifo > receipt.json
```

Each approved token atomically updates the encrypted pair, approval and a
four-second publication lease. A pause longer than the lease can cause
takeover even if the source is healthy. The old publisher cannot renew an
expired lease. The standby verifies the matching pair, then claims and fences
only if publication is still inactive. Normal completion returns the existing
receipt. No human command is needed at failure time. This protects one job
after its first approved token; it requires a surviving quorum and standby,
not just a seed. Use a new namespace for the next job.

Five-host AWS result: simultaneous source and
publisher termination, 11 approved tokens and 29 regenerated, 40/40 exact.

### Four-host AWS check

Build the Linux CLI and
`cargo build --release -p permeant-ember --example stream`. Pre-stage
identical verified weights. Feed the prompt ID array to
`./stream model.safetensors 40` on the source. Save an uninterrupted
reference; repeat with the source stdout piped over pinned SSH to the
publisher above. Request abrupt source termination after the third
publication. Use one-second SSH liveness probes, one missed response.

The publisher accepted 32 tokens including buffered input. Recovery
generated eight. All 40 matched the reference. The 1,903-byte figure is
the two sealed records, not total transport. Quorum source revision 33
was fenced at 34 and the receipt committed at 35. All voters returned
version 1 before and after retry. Stale-source and duplicate conditional
writes were rejected. The measured interval ends when the automatic
command returned the receipt, not when the later independent checks ended.
One observation, preinstalled model, no GPU or runtime provisioning.

## Run it

Build with `cargo build --locked --release -p permeant-cli --features ember`.
Use a private directory, an operator-controlled configuration and a private
[replay pair](ember.md). Treat both the input and receipt as sensitive.
The example assumes the release binary is on PATH.

```sh
umask 077
permeant-cli seed-recover --config recovery.json --check < pair.json
permeant-cli seed-recover --config recovery.json < pair.json > receipt.json
```

Check the exit status before consuming the receipt. `--check` validates the
seed, approval, snapshot and MLX installation. It makes no reservation.
Recovery rechecks authority. On success the receipt includes token IDs in
generation order, the next token position (`cursor`), the fenced epoch,
the ownership revision and the approved policy. It does not include the
seed key, prompt or KV cache.

**If the connection fails:** do not assume the write failed. Retry the
same input and configuration while the seed remains valid. A matching
committed receipt is returned without running inference again. If ownership
is active, wait for the lease to expire. For an expired or superseded seed,
have the authority reconcile the result key before issuing new work. Never
clear a fence to force a retry.

## Operator setup

The MLX handoff path requires the pinned Qwen2.5-0.5B-Instruct snapshot, an
Ember F32 or mixed profile, and a local Python environment with MLX 0.31.2
and mlx-lm 0.31.3, either installed or supplied in the approved
[runtime bundle](#offline-mlx-handoff-on-apple-silicon). Use the matching repository's scripts/seed_mlx.py;
the binary checks its digest. Each stage needs 1–128 tokens. Input plus
both stages must fit 2,048 tokens. No download occurs during recovery.

Service mode prepares Ember and MLX concurrently and waits for both before
signalling readiness. After a grant, MLX independently regenerates the
bridge from the verified history while Ember runs. It receives the bridge
length, not Ember's predictions. Rust rejects a wrong length or any
disagreement before submitting the result for fenced commit. Deploy the
matching script with the new binary.

Example recovery.json (replace all paths, addresses and identifiers):

```json
{
  "agent": "editor",
  "cluster": "native:replace-with-random-cluster-id",
  "endpoints": ["10.0.0.11:7379", "10.0.0.12:7379", "10.0.0.13:7379"],
  "tls": "/private/recovery/tls",
  "snapshot": "/models/7ae557604adf67be50417f59c2c2f167def9a775",
  "mlx_python": "/opt/mlx/bin/python",
  "mlx_script": "/opt/permeant/scripts/seed_mlx.py",
  "ember_tokens": 4,
  "runtime_tokens": 16
}
```

Use the exact `native:` cluster name and three IPv4 service endpoints
from voter.json, and client.ca,
client.crt and client.key in the TLS directory. Certificates must cover
the endpoint IPs. Provision the cluster, snapshot and interpreter out of
band. Never use paths or credentials supplied by a seed.

## Write contract

For manually supplied pairs, the trusted publisher creates a JSON approval at
`/permeant/v1/<agent>/source` **before recovery**. This is not self-enrolment.
The CLI requires exactly these fields:

- `agent`, `epoch`, `request`: signed head agent, original epoch and request digest.
- `head`: independently witnessed generation-2 packet digest.
- `signer`: SHA-256 of the trusted 32-byte public key. Both pins use
  lowercase `sha256:<hex>`.
- `ember_tokens`, `runtime_tokens`: approved integer counts.

For continuous jobs, seed-publish manages this record. It adds
`published_tokens` and reduces the authorised Ember count by that amount.
Clean completion reports source_revision and the original epoch; takeover
reports fence_revision and the successor epoch.

All keys below share that agent prefix. Treat source revisions as immutable
authorisations: never republish an old revision or reuse request IDs.
Only the trusted publisher may advance source. Protect receipts and keys
with access controls and encrypted storage. Only trusted gateway processes
may use the ledger client credentials. **Do not give a source or inference
worker direct ledger write access.**

For original source revision R, the source gateway must atomically
compare `mod(source) == R`, `version(fences/R) == 0` and
`version(results/<request>) == 0` in the **same quorum transaction** that
inserts its result. A separate check followed by an external write is unsafe.
Without this integration, source fencing is not established.

Recovery compares source R and absent result and owner, then writes the
durable fence and a leased owner together. The requested lease is at most
60 seconds, limited by remaining seed lifetime. Expiry uses committed
ticks, so loss of majority delays expiry. A new claim gets a new revision even
after a crash. Completion requires matching source, fence and owner
revisions and an absent request result. It inserts the receipt and deletes
the owner atomically, then reads back the receipt. Lease expiry never removes
the source fence. Authority time and operator clocks must be trustworthy.
The fault model is loss of processes or connectivity, not a malicious
privileged ledger client.

## Reproduce the local integration test

Build the CLI above and `cargo build --locked --release -p usxf-core --example seed_codec`.
Set MLX_SNAPSHOT to the model directory and, for handoff tests, MLX_PYTHON
to the interpreter. With OpenSSL 3+ and pytest:

```sh
EMBER_TEST_BIN_DIR=target/release python3 -m pytest -q tests/test_seed_recover.py
```

To exercise the isolated worker set `EMBER_RUNTIME_BUNDLE` (absolute path)
and `EMBER_RUNTIME_PIN` as well. Run `test_service_handoff` with `-s` to
see readiness and two publisher-exit-to-receipt times. The standalone
test without a bundle still expects installed MLX.

The test uses three local mTLS voters, fresh keys and real inference.
It checks `--check` mode, refuses missing approval and a wrong epoch,
revokes a live owner, tries a stale source write, recovers on a new grant,
checks exact tokens and retry identity, then removes quorum. This is
not a cross-host availability or latency benchmark.
