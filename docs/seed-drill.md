# Resume an interrupted reservation

A reservation succeeds, but its acknowledgement never reaches the agent.
Starting over could reserve the item twice. In this local experiment the
replacement checks the reservation ledger and sends one confirmation.
Two replacements try; only one gets permission to write.

## Continuous native publication

Run a local fault injection with a **new** directory under a private parent:

```sh
cargo run --locked --bin permeant-cli -- seed-integrity-drill --state-dir ./seed-run --fault-at 17
cargo test --locked -p permeant-cli --test seed_publication
```

The source adds seven to the previous ID. The witness independently computes
the sequence by index and signs each expected cut with a separate key.
The injection changes a token, not an alert flag. On the generation 17 run,
16 signed and encrypted objects were published. The supervisor detected the
mismatch, fenced epoch 1, reloaded the inactive gateway at epoch 2 and opened
generation 16. A replacement computed the missing ID from the restored
sequence and matched all 18 IDs before activation. Operation 1 stayed
complete, operation 2 completed once, and duplicate and stale writes failed.
No model or KV cache participates in this local test.

The [Rust supervisor](../crates/orchestrator/src/seed.rs) is event driven.
Call `observe` on a trusted blocking worker for every advancing snapshot,
starting at prefill. Pass the actual IDs separately from the expected PAS1
boundary and witness signature. Here the witness field is the digest of
the expected little-endian token history. The witness must track its own
policy, session, accepted predecessor and clean history. Signing whatever
the source sends provides no independent check.

One supervisor owns one new directory and one task. Each cut costs a full
history hash and seal, one immutable object (at most 32 KiB) and a synced
head replacement on Unix. Strictly growing histories bound the stream to
at most 8,192 cuts. No background queue, pruning or rotation is implied.
The live supervisor pins the head in memory. The files are evidence, not
restart authority; the drill does not export keys. Use a fresh directory
and session on each run. Do not treat this as distributed compare-and-swap.

Only observed divergence against a valid witness can return private replay
input. Trust or storage failure stops publication and requests fencing.
A failed fence does not prove source revocation and never permits replay.
There is no automatic fallback to an older object. This is a local,
single-process trust simulation, not a host compromise detector, heartbeat
monitor or qualification of the distributed MLX/vLLM path.

## Live native witness: MLX to a prewarmed T4

This command **incurs AWS charges** for one g4dn.xlarge. Use the cached MLX
snapshot and a committed tree. Keep the runner alive through cleanup.

```sh
PERMEANT_SEED_PREWARM=native \
PERMEANT_STATE_DIR="$PWD/.permeant-e2e/aws-seed-native" \
  bash scripts/aws-real-runtime-e2e.sh seed-recovery
```

The Mac sends only little-endian IDs: 1,920 prefill, 16 outputs and one
deliberately altered output. The controller waits for two publication
acknowledgements, terminates the MLX process and forwards the final ID.
The AWS witness signs expected histories derived from independent pinned
references, not from the incoming data. The native supervisor compares
each cut, requests fencing on mismatch and waits for a durable gateway
acknowledgement before replay. The target receives the verified 1,936 IDs
over a local socket. It has no access to the vault and must report zero
cached tokens. The ledger issues write authority only after receipt checks
and an exact digest match over all 128 output IDs (16 retained, 112 new).

The witness is off the source host but shares the target host with the
gateway and a separate network-isolated inference service. The provisioning
operator is trusted. This tests observed token divergence against known
references, not arbitrary host compromise or silence. Detection starts on
receipt of the final cut, excluding SSH transit. Alert times start at the
native fence request. The first token timestamp comes from vLLM and is
validated retrospectively; full-output validation is timed separately.
Report prewarming separately. Do not infer percentiles from one run.

[Run 20261220-210538](seed-aws-20261220-210538.json) at `b3eebdc`:
228.185 s prewarm, 0.399 ms detection after receipt, 9.277 ms alert to
durable fence, 0.823 s to first generated token, 2.579 s to full validation
and 2.598 s to durable confirmation. Both generations (8,500 and 8,633
bytes) were sealed on AWS. Source ID traffic was 7,748 bytes excluding
protocol overhead, including the rejected ID. No KV moved or was reused.

## Adaptive recovery

Use the planner on a trusted controller with **estimates**, not keys or
model inputs. This example uses synthetic numbers:

```sh
cargo run --locked -p permeant-cli -- seed-plan < crates/cli/tests/seed-plan.example.json
```

Supply one candidate per path in at most 4 KiB of JSON. The controller
must establish policy, lineage, compatibility and verification independently.
The planner does not authenticate those claims or grant a lease. Set
`local_us` to the calibrated local cost through completion, `fetch_bytes`
to additional remote traffic only, and `working_bytes` to the required
working set for the budget being enforced. Include the resident base.
Filter by policy, trusted prerequisites, memory and byte limits. Add the
rounded-up transfer time at the supplied goodput and discard deadline
misses. Prefer lower predicted time, then fewer bytes. If exact cache
recovery is required, prefill alone is ineligible. A nonzero exit means
no decision. After failure invalidate the candidate and recalculate with
remaining budgets, never silently downgrade the requested guarantee.

### Paired T4 benchmark

This command incurs AWS charges for one g4dn.xlarge:

```sh
PERMEANT_SEED_PREWARM=adaptive PERMEANT_STATE_DIR="$PWD/.permeant-e2e/aws-seed-adaptive" \
  bash scripts/aws-real-runtime-e2e.sh seed-recovery
```

Publish one pinned MLX history, stop the source and start an offline
vLLM 0.23.0 process. Build a **target-native F16** reference once from
verified IDs. All paths use the same seed pins, 1,936 IDs and 112 new
greedy outputs. The final 16 IDs must be evaluated for logits. Here
"full" means all 1,920 reusable tokens, not every allocated GPU slot.

- Seed: reset the prefix cache and recompute from IDs.
- Delta: stage 1,792 resident tokens outside the timer. Inside the timer,
  verify the base, restore the last 128 reusable tokens and verify the
  complete GPU readback.
- Full: restore and verify all 1,920 reusable tokens from LP01.

The private benchmark directory contains sensitive model state. QATQ
sealing provides integrity, not encryption. Verify original vs optimised
ordered content IDs, with a 0% size allowance above the smallest encoding
tested. Offline capture, preparation and prewarm are excluded. These are
local reads, not simulated remote transfers. The benchmark's memory
budget applies to restored KV, not total process or GPU memory.

Each arm starts from a fresh copy of the frozen ledger. Time from fence
initiation through verified seed replay, placement, generation and durable
confirmation. Report vLLM's first token separately from full validation.
Require zero reused tokens for seed, exactly 1,920 for both cache paths,
the same 128-ID digest, one reservation and one confirmation per isolated
trial. Rotate a seeded order over three rounds, then use median completion
times to choose and run one additional trial. The choice is local to this
workload and machine. A failed arm invalidates the comparison.

[T4 run 20261220-212842](seed-aws-20261220-212842.json), revision `87314f9`,
three trials per path, all with 128/128 IDs and the same receipt checks:

| Path | Extra local LP01 bytes | First token median | Full validation median | Durable task median (range) |
| --- | ---: | ---: | ---: | ---: |
| Seed | 0 | 74.5 ms | 1.782 s | 1.792 s (1.784 to 1.813) |
| Delta | 1,116,563 | 221.3 ms | 1.925 s | 1.936 s (1.931 to 1.961) |
| Full | 16,710,397 | 511.3 ms | 2.221 s | 2.231 s (2.213 to 2.246) |

The seed envelopes were 8,500 and 8,633 bytes. Delta additionally needed
21 MiB resident on the GPU. Both cache arms verified 22.5 MiB of restored
prefix state. Median placement and verification took 174 ms for delta
and 465 ms for full, more than the prefill they saved. QATQ 0.9.1 repacking
reduced the initially sealed tile files by 21.9% and 1.2% respectively;
this is not a version-to-version comparison. Preparation took 0.624 and
7.832 s respectively. Prewarm took 213.271 s. The selected seed follow-up
completed in 1.799 s vs 1.792 s predicted. Requiring exact reusable cache
selected delta. No separate cold-start or production latency claim is implied.

## Native replay check

The off-host fixture uses one Rust call for both generations. Python checks
the fence and reconciles the receipt before sending private replay inputs,
checks the returned token digest and revalidates the receipt. The Rust
verifier checks both signed envelopes and their full prompt/continuation
relationship. It does not elect a writer, contact a gateway or run a model.
The single-generation local example below still uses the original codec API.

Run the off-host checks with synthetic IDs, the real codec and no GPU:

```sh
cargo build --locked -p usxf-core --example seed_codec
PERMEANT_TEST_SEED_CODEC="$PWD/target/debug/examples/seed_codec" \
  python3 -m pytest -q tests/test_seed_offhost.py
cargo test --locked -p permeant-cli --test seed_verify
```

For read-only inspection, pipe a trusted controller's compact JSON
[ReplayPair](../crates/usxf-core/src/agent_seed.rs) directly to
`permeant-cli seed-verify` on private stdin. Use the inner pair, not the
drill's action wrapper. Never log or persist this request. The controller
must supply the 32-byte decryption key and verifying key (`key`, `signer`
as byte arrays), `fenced_epoch` and exactly two ordered `records`.
Each record contains `wire` (encrypted byte array), `pin` (wire digest),
`expected` (complete Boundary) and `tokens_sha256` (digest of little-endian
u32 IDs). Digests use `sha256:` plus lowercase hex. See the
[executable example](../crates/cli/tests/seed_verify.rs) for construction.

Only wire bytes may be untrusted. Supplying keys and expectations from the
same untrusted archive proves nothing about its authority. Input is capped
at 288 KiB with 32 KiB per envelope. The command checks local Unix time and
prints only profile, generation, sizes, counts and `write_authorised: false`.
Refusal returns nonzero without replay output. This profile requires both
generations to be live, the same task and epoch, and an exact extension of
the prefill. It does not handle arbitrary graph updates or key rotation.

## Run it

On Apple Silicon with the cached Qwen2.5-0.5B-Instruct snapshot, Python 3.11+
and the MLX versions pinned in [the fixture](../scripts/seed_mlx.py):

```sh
cargo build --locked -p usxf-core --example seed_codec
.venv-mlx/bin/python -B scripts/seed_drill.py target/debug/examples/seed_codec \
  .hf-cache/hub/models--Qwen--Qwen2.5-0.5B-Instruct/snapshots/7ae557604adf67be50417f59c2c2f167def9a775
```

No AWS instance, real reservation or external tool is involved. The source
process exits before either replacement starts. Each replacement loads the
verified model locally and starts with an empty cache. It reads the 1,920
input IDs and 16 generated IDs, including the one not yet evaluated, and
generates 112 more. The combined 128 outputs must match the pinned reference.
The reservation is a scripted task alongside inference, not a tool decision
made by the model.

In a local run the encrypted seed occupied **8,564 bytes** and the separate
memory object 54 bytes. No KV bytes were transferred. Two targets produced
the expected continuation; the gateway recorded one reservation and one
confirmation. A fake receipt, the old source lease, the losing target and a
duplicate confirmation were rejected. Fence to confirmation took 6.30 s
in one run alongside tests, including both cold processes. This is not a
latency estimate. The byte counts exclude model files, the installed runtime,
the trusted journal, keys, policy, reference pins, IPC and database overhead.

## What the seed contains

The [Rust codec](../crates/usxf-core/src/agent_seed.rs) defines the experimental
PAS1 profile. The envelope is capped at 32 KiB: four magic bytes, a 12-byte
nonce, a 64-byte Ed25519 signature and AES-256-GCM ciphertext with tag.
The existing packet primitive signs ciphertext followed by nonce. The verifier
gets its signer and accepted object digest from the supervisor, not the seed.
Plaintext starts with the profile domain, then a little-endian u16 metadata
length, compact JSON in Rust Boundary field order, then little-endian u32 IDs.
Re-encoding must reproduce the plaintext exactly. The profile fixes greedy
decoding, causal attention and positions starting at zero. No write credential
is included. The JSON pipe bridge is an example for trusted local use only.

The [supervisor](../scripts/seed_drill.py) verifies the pinned token cursor,
journals intent before dispatch, rejects an unwitnessed newer observation,
and advances the epoch before recovery. The first contender to pass private
replay and the transactional ledger checks gets a new lease. A missing
reservation, replaced head, missing witness or altered memory blocks activation.
There is no automatic reissue of an uncertain request.

**Limits:** this tests one host, one generation and a trusted supervisor with
ephemeral keys. SQLite models separate roles but shares a failure domain.
The supervisor and workers are not isolated against hostile local code.
The report is not independently signed. The experiment does not yet demonstrate
off-host publication, survival of supervisor failure, autonomous compromise
detection, distributed exactly-once effects or cross-runtime seed recovery.
See the [full design and remaining experiments](agent-seeds.md).

## Off-host experiment: restart without the source

**Both cold and prewarmed T4 runs passed for a scripted task.** This command incurs AWS charges.
It needs the same local MLX fixture, AWS credentials and a committed checkout.
It creates one g4dn.xlarge, then terminates it. The prior PKC1 transfer results
are not evidence that a seed alone can complete this test.

```sh
PERMEANT_SEED_PREWARM=1 \
PERMEANT_STATE_DIR="$PWD/.permeant-e2e/aws-seed" \
  bash scripts/aws-real-runtime-e2e.sh seed-recovery
```

Before publication a loopback-only service checks the pinned model and starts
vLLM with no prompt. In prewarmed mode it stays alive, without the vault,
task ledger or a lease. It signals readiness with a one-shot Unix socket.
The worker refuses to start if it can list the private directory, and times
out after 240 seconds waiting for the pinned cursor. The supervisor probes
write rejection with a non-authorised lease before fencing, after fencing and
after activation. Neither a successful model load nor a model response can
grant write access.

Omit `PERMEANT_SEED_PREWARM` for the cold baseline. The startup-check
process then exits. Compiled GPU kernels and OS file caches may remain warm;
its engine and KV do not carry over. A failed check normally triggers cleanup.
For attended investigations only, `PERMEANT_SEED_DEBUG=1` permits bounded
startup retries on that worker. It never retries a fenced task.

1. The controller sends 7,744 bytes of pinned IDs to a trusted supervisor
   over SSH. The source model process remains alive until acknowledgement.
   This fixture batches both cursors in one upload, not continuous replication.
2. The supervisor creates the fixture reservation and publishes two signed,
   encrypted objects. Generation one holds the 1,920-token prefill. Generation
   two includes the first 16 generated IDs and the previous envelope digest.
   The SQLite transaction couples each object with its history row and head.
   Only after both commits does the supervisor sync a separate private anchor
   with the expected pins, receipt digest, signer, session and decryption key.
3. After acknowledgement the controller kills its disposable MLX child. A
   separate Linux service runs on the T4 host with loopback networking only.
   It advances the gateway epoch, rejects the stale source, checks the anchor,
   opens both generations and checks the witnessed cursor and receipt.
4. The supervisor sends only verified IDs to the prewarmed engine, or starts
   a new engine in cold mode. vLLM regenerates the remaining 112 tokens.
   The supervisor checks the full output digest and rechecks the receipt
   in the activation transaction before confirming once. No KV is uploaded.
   The timer starts immediately before fencing, after supervisor startup.
   It excludes provisioning, downloads, standby preparation, publication,
   source termination and the controller's SSH trigger. Only the cold path
   loads a new engine within the timed interval.

This isolates recovery from the Mac, not from an attacker controlling the T4
host. The anchor, ledger and objects share that host. The authority is durable
across process restart, not host failure or rollback of the entire disk. The
fixture source lease is not a production credential. There is no automatic
rollback or unfenced retry. The local two-contender test is separate.

### Passing run: MLX to vLLM without transferred KV

[Run 20261220-135527](seed-aws-20261220-135527.json) used commit `cce50fd`,
one g4dn.xlarge in us-east-1d, Qwen2.5-0.5B-Instruct and vLLM 0.23.0 in
FP16. Isolated startup passed on the first attempt. The service had the
virtual environment and CUDA compiler on its explicit search path. The
earlier failure's exact cause remains unknown.

| Measurement | Seconds |
| --- | ---: |
| Isolated startup check, outside recovery | 222.879 |
| Start of fencing to verified generations and receipt | 0.014 |
| Dependency checks and fresh engine setup | 21.937 |
| Start of fencing to first new token | 22.673 |
| Generation of all 112 new tokens | 2.385 |
| Start of fencing to durable confirmation | 24.358 |

Rows overlap. The first token was validated retrospectively. The 16 retained
outputs plus 112 regenerated IDs matched the independent 128-token MLX
reference. No KV was transferred and vLLM reported zero cached prompt tokens.
The two encrypted generations were 8,500 and 8,633 bytes, plus 54 bytes
of memory (17,187 bytes total, excluding the journal, anchor, model,
runtime, indexes and transport overhead). The test recorded one reservation,
one confirmation, and rejected stale source writes and duplicate confirmation.
This single sample does not establish a latency distribution or demonstrate
the 5 s / 10 s research targets.

Cleanup completed at 14:10:04 UTC. Independent queries confirmed instance
termination and no remaining test volume, network interface, security group
or key pair. The local SSH private key was absent.

### Prewarmed passive target

[Run 20261220-143602](seed-aws-20261220-143602.json), commit `5fe20f5`,
used the same pinned Qwen workload, runtime profile, precision and T4 type
as the [cold run](seed-aws-20261220-135527.json). Each used one instance.

| Seconds | Cold engine | Prewarmed engine |
| --- | ---: | ---: |
| Engine preparation before publication | 222.879 | 227.126 |
| Fencing to verified generations and receipt | 0.014 | 0.013 |
| Fencing to first valid new token | 22.673 | 0.841 |
| Generation of 112 new tokens | 2.385 | 2.541 |
| Fencing to durable confirmation | 24.358 | 2.570 |

The standby waited 27.599 s after preparation before receiving any IDs.
Both runs matched all 128 reference IDs and used zero transferred KV bytes
and zero cached prompt tokens. The prewarmed trial rejected passive and
stale leases and a duplicate task, with one reservation and one confirmation.
Rows overlap; first-token validity was established by checking the completed
sequence before activation. The time saved came from moving engine setup
before the fault, not faster generation. Keeping a loaded GPU available
costs memory and billed time. These are single observations on different
workers, not a latency distribution or a measure of fault detection time.

Cleanup completed at 14:50:18 UTC. Independent EC2 queries confirmed
termination and no matching volume, network interface, security group or
key pair. The temporary local SSH private key was also removed.

### Competing passive replicas

Set `PERMEANT_SEED_PREWARM=2` in the command above. This starts two
isolated vLLM services on **one** T4, staggered to limit startup contention.
Both must be ready before publication. Neither has vault access. After
fencing, the supervisor sends the verified token IDs to both workers and
checks distinct socket peer PIDs, overlapping requests and both full output
digests. It then releases two concurrent claims against the same SQLite
authority, each with its own lease candidate. This deliberately waits for
both valid outputs to exercise contention, not fastest-response failover.

[Run 20261220-145949](seed-aws-20261220-145949.json), commit `978656c`,
used the same pinned Qwen fixture as the single standby. The source was
terminated before recovery. The requests overlapped for 2.613 s and claim
attempts started about 55 µs apart.

| Measurement (seconds) | A | B |
| --- | ---: | ---: |
| Engine preparation before publication | 233.480 | 23.646 |
| Fencing to first new token, validated retrospectively | 0.83357 | 0.83363 |
| Fencing to activation decision | 2.672 | 2.664 |
| Write result | Fenced | Confirmed |

Only B was authorised. Its durable confirmation took **2.682 s** from
fencing, versus 2.570 s in the single-standby trial. The gateway rejected
the stale source, passive writes, A's retry and a duplicate confirmation.
The scripted ledger contained one reservation and one confirmation.
Both workers regenerated 112 IDs and matched the full 128-ID reference
with zero cached prompt tokens and zero KV bytes transferred. The source
uploaded 7,744 bytes of IDs once; the supervisor replayed them locally
to each engine. This single trial tests process contention, not independent
host failure, distributed consensus or arbitrary external side effects.

Cleanup completed at 15:14:14 UTC. Independent queries confirmed instance
termination and no matching volume, network interface, security group or
key pair. The temporary local private key was gone.

### Cross-host competition and fault injection

This command incurs charges for **two** g4dn.xlarge instances in one AZ.
It requires the same offline MLX fixture and a clean committed runner.

```sh
PERMEANT_STATE_DIR="$PWD/.permeant-e2e/aws-seed" \
  AWS_REGION=us-east-1 AWS_AZ=us-east-1d AWS_INSTANCE_TYPE=g4dn.xlarge \
  bash scripts/aws-real-runtime-e2e.sh seed-pair
```

Each host starts an isolated one-shot engine. A holds the vault and the
SQLite ledger. B connects to A over private TLS using an ephemeral pinned
certificate and a random link credential delivered over SSH. The GPU
processes cannot read the vault. After MLX exits, A fences the source and
verifies both generations. Only 7,744 bytes of token IDs go to each engine.
Both proofs must match before the supervisor can submit competing claims.

1. After returning its proof, B closes the connection and drops outbound
   packets to A's private recovery port. A connection attempt must time out.
   A checks for a fenced write, no owner and no confirmation before accepting
   the competing leases. B removes the rule and reconnects. A missing peer
   blocks progress; there is no single-replica fallback in this drill.
2. The supervisor kills an authority process after updating the receipt and
   owner but before transaction commit. Reopening must find neither update.
3. A fresh authority process races the two candidates in separate SQLite
   transactions. It must fence the loser, commit the winner's confirmation
   and die before acknowledging that confirmation. The surviving supervisor
   reopens the ledger, verifies the unique owner and both effect rows, then
   retries both leases and the old source. B also retries over TLS.

The supervisor measures from fencing, after prewarm, publication and link
setup. First-token bounds use each worker's local elapsed time plus the
supervisor's request interval; they require no cross-host clock sync.
The confirmation upper bound includes observing the second process exit.
Reconciliation includes reopening the ledger and checking retries. This is
a scripted task with one durable authority, not quorum failover, survival
of disk loss, or an exactly-once guarantee for external APIs.

[Run 20261220-152311](seed-aws-20261220-152311.json), commit `9cd7b31`,
used two g4dn.xlarge instances in us-east-1d, Qwen2.5-0.5B-Instruct
and vLLM 0.23.0 FP16. B won; A and the former source were fenced. Claims
started 79 µs apart on A. B's network retry returned `duplicate`. The
ledger held one reservation and one matching confirmation. Both replicas
reproduced the 128-ID MLX reference (16 retained, 112 regenerated), with
zero cached prompt tokens and zero KV bytes transferred.

| Event | Seconds from start of fencing |
| --- | ---: |
| Verified signed chain and receipt | 0.017 |
| First valid token A, bounded | 0.8163–0.8167 |
| First valid token B, bounded | 0.8354–0.8596 |
| Both complete proofs received | 2.651 |
| Uncommitted activation rolled back and checked | 3.561 |
| Task committed, upper bound | ≤3.680 |
| Durable result reconciled | 3.6805 |
| Remote retry checked | 3.6812 |

The disconnected interval lasted 0.817 s including a 0.751 s connection
timeout. Engine setup took 227.508 s on A and 226.984 s on B in parallel,
outside recovery. This is one combined-fault observation. The partition
occurred after inference and healed before the race. It does not establish
availability during a sustained outage or isolate each fault's latency cost.

Cleanup completed at 15:38:03 UTC (A) and 15:38:05 UTC (B). Independent
EC2 queries confirmed both instances terminated and zero matching volumes,
network interfaces, security groups or key pairs. Both temporary local
private keys were removed.

### Local quorum failover

Run only on a trusted development machine. This experimental harness needs
the local MLX fixture above and an etcd executable (tested with 3.7.5).
It starts three **unauthenticated loopback-only** voters and three disposable
TCP relays on random ports. Do not expose them or use real agent data.

```sh
cargo build --locked -p usxf-core --example seed_codec
.venv-mlx/bin/python -B scripts/seed_quorum.py /path/to/etcd \
  target/debug/examples/seed_codec \
  .hf-cache/hub/models--Qwen--Qwen2.5-0.5B-Instruct/snapshots/7ae557604adf67be50417f59c2c2f167def9a775
```

The supervisor stages the existing SQLite checks against a private image
read from etcd. Only a successful compare-and-swap on the revision commits
the next image. The 57,344-byte ledger image includes both encrypted objects;
it is replicated separately from the 7,744-byte replay cursor. The trusted
anchor remains with the supervisor. Staged confirmations are database rows,
not calls to an external service. A timeout is an unknown outcome, never
permission to act.

After two cold MLX replays, the harness cuts **all** peer links. It attempts
one activation per voter, waits until at least six seconds of isolation
and checks all three report no leader, then tries once more per voter.
It kills the former leader, restores links and requires a linearizable
read of the unchanged fenced revision from the surviving majority. Two
claims race through different voters. The winner confirms once. Restarting
the old leader on its original disk must not allow either stale revision
to commit. All endpoints must agree on the final ledger.

[Three local trials](seed-quorum-20261220.json) on an Apple M4, commit
`0ac83a4`, matched all 128 reference IDs on both workers with zero KV
transfer. Each recorded one owner, one reservation and one confirmation.
All 18 isolated writes timed out. An earlier pilot with only early probes
is retained separately and excluded from these ranges.

| Interval | Observed seconds |
| --- | ---: |
| Full peer isolation | 7.852–7.885 |
| Restore links to elected majority read | 0.463–1.149 |
| Majority read to committed confirmation | 0.042–0.043 |
| Fencing to confirmation, including cold MLX and isolation | 16.988–20.294 |

These observations exercise process loss on **one machine**, not host or
supervisor loss, continuous majority availability during an asymmetric
partition, or a multi-host production authority. They do not measure
first-token latency or compare directly to the prewarmed T4 runs.

### Three-host majority recovery

This command incurs AWS charges for **two g4dn.xlarge instances and one
t3.small**. It requires the local MLX fixture, AWS credentials, an available
default subnet, OpenSSL with `-copy_extensions`, and a committed runner.

```sh
PERMEANT_STATE_DIR="$PWD/.permeant-e2e/aws-seed" \
  AWS_REGION=us-east-1 AWS_AZ=us-east-1d AWS_INSTANCE_TYPE=g4dn.xlarge \
  bash scripts/aws-real-runtime-e2e.sh seed-ha
```

A and B each prewarm a T4 engine; C is a CPU-only **full voting member**,
not a data-free witness. All three store the encrypted seed chain and the
scripted ledger. Ephemeral certificates authenticate private Raft traffic
and the separate client service. The controller restricts remote ledger
access to A's private IP. A holds the independent anchor and coordinates
both claims. The isolated model processes cannot access that directory.

1. Elect C before publication. All voters must return the same published
   image before the controller kills the source. Remove A's staging database.
2. Verify C still leads. Block inbound and outbound traffic involving TCP
   port 2380 on C, including established connections. Keep management and
   client traffic available to check the minority directly.
3. Start the recovery clock when A receives the partition acknowledgement.
   A and B must elect a replacement, fence the source, verify the signed
   chain, regenerate both continuations and commit one confirmation. Submit
   competing claims through distinct voters against the same revision.
4. Probe C during the race and again after at least ten seconds. Require a
   reachable, leaderless voter with no commit decision. Never interpret a
   timeout as proof of rollback. Compare both majority reads to the confirmed
   image and reject stale and duplicate retries.
5. Terminate C, verify its cleanup, then require A and B to read back the
   exact ledger digest, commit a new audit marker, reject a stale rollback
   and agree on the result. This final check is outside task latency.

The timer excludes infrastructure setup, model warmup, publication, source
exit, TLS connection setup and firewall installation. First-token bounds
use the same local-duration method as the two-host trial. A remains a
trusted supervisor; neither its destruction nor loss of a whole availability
zone is exercised. The post-termination write is an audit, not a second
inference task or a claim of exactly-once external API delivery.

[Run 20261220-161803](seed-aws-20261220-161803.json), commit `bee7eec`,
used etcd 3.7.5, Qwen2.5-0.5B-Instruct FP16 and vLLM 0.23.0 in us-east-1d.
C was the initial leader. A became leader and won the claim. B produced
tokens first but was fenced, including on retry. The journal contained
one reservation and one matching confirmation. Both workers matched all
128 prior MLX output IDs (16 retained and 112 regenerated), with no cached
prompt tokens and zero KV bytes transferred. The cursor was 7,744 bytes;
the replicated SQLite image was 57,344 bytes, not a measure of network
traffic. Prewarm took 226.746 s on A and 224.446 s on B in parallel.

| Event | Seconds from partition acknowledgement |
| --- | ---: |
| Verified replacement leader and majority read | 0.801 |
| Fenced source and verified signed history and receipt | 0.846 |
| B first valid token, bounded | 1.5940–1.5949 |
| A first valid token, bounded | 1.6521–1.6525 |
| Durable confirmation | 3.467 |
| Late minority probe and majority verification finished | 10.830 |

Both client writes to the isolated former leader timed out. C was never
reconnected. After EC2 terminated C, the read, audit commit, stale-write
rejection and agreement checks on A and B took **0.079 s** in total.
One combined-fault trial does not establish a latency distribution.

Cleanup completed at 16:26:00 UTC for C, 16:32:49 for A and 16:33:04
for B. Independent EC2 queries confirmed all three instances terminated
and zero matching volumes, network interfaces, security groups or key
pairs. All three local SSH private keys were removed.

### Recovery after supervisor termination

Run the same three-host topology with `seed-independent` instead of
`seed-ha`. This provisions **two g4dn.xlarge instances and one t3.small**.
The supervisor is now on C, not A. C also starts as Raft leader.

```sh
PERMEANT_STATE_DIR="$PWD/.permeant-e2e/aws-seed" \
  AWS_REGION=us-east-1 AWS_AZ=us-east-1d AWS_INSTANCE_TYPE=g4dn.xlarge \
  bash scripts/aws-real-runtime-e2e.sh seed-independent
```

1. C accepts the pinned MLX cursor, seals two generations, and checks the
   same ledger at all three endpoints. C splits the anchor into a fresh
   random mask and its XOR complement. Each trusted recovery service receives
   one share over mutual TLS, checks its ledger hash and revision, and syncs
   its share before acknowledgement. The MLX source is killed after both
   acknowledgements. The controller receives pins, not shares.
2. The runner terminates C and verifies cleanup. A separate EC2 state check
   must return `terminated` before the controller starts the two recovery
   services. No pre-existing supervisor vault is allowed on either host.
3. A and B independently check the published revision and propose a source
   fence. Exactly one revision compare-and-swap must succeed. Both verify
   the resulting ledger before exchanging shares. Each reconstructs the
   anchor in memory and independently verifies and opens the signed chain.
   No reconstructed anchor file is required. Each isolated vLLM worker
   receives its own 7,744-byte token cursor and no ledger credential.
4. After matching output proofs, each service creates a private lease and
   attempts activation against its own voter endpoint. Only the winning
   service can commit the confirmation. The services check stale retries,
   ownership, effect rows and matching final ledger hashes. No lease is
   sent to the other service.

This is a two-of-two recovery fixture, not a general threshold service.
Both surviving hosts and the controller must be available. The services
are trusted and each can reconstruct the complete anchor after exchange.
Neither the credentialed services nor their exchange are protected from a
compromised host OS. The EC2 termination gate belongs to the test controller,
not an attestation protocol or independent proof of supervisor death.

[Run 20261220-170259](seed-aws-20261220-170259.json), commit `bc5b08c`,
used the same pinned Qwen fixture, vLLM 0.23.0 and etcd 3.7.5 in us-east-1d.
The controller observed source exit at 17:10:18 UTC. C's cleanup completed
at 17:11:00 UTC. A fresh EC2 query confirmed termination at 17:11:01 UTC,
before launching either recovery service. A and B had prewarmed in parallel
for 231.432 s and 230.860 s respectively, with no prompt.

| From authenticated start on A | Seconds |
| --- | ---: |
| Both services checked the fence, shares, seed and receipt | ≤0.150 |
| B first valid token | 0.9566–0.9570 |
| A first valid token | 0.9763–0.9765 |
| A committed the task confirmation | 2.8824 |
| Both services verified retries and ledger agreement | ≤2.910 |

A won the fence and activation. B's write and retry were fenced; A's
second attempt found the existing confirmation. Both final ledger hashes
matched. Each saw one reservation and one confirmation, regenerated 112
tokens, matched the full 128-token MLX reference, and reported zero cached
prompt tokens. No KV was transferred. The signed envelopes were 8,500 and
8,633 bytes, excluding the anchor shares, ledger and replication traffic.

The start signal follows SSH launch and mutual TLS. B's upper bounds
include the entire 0.285 ms start handshake. The controller measured
43.132 s from observing source exit to launching recovery (including AWS
termination, cleanup and its independent check), then 5.377 s to receive
both reports, **48.509 s overall**. Election could finish during the wait.
Do not interpret the 2.8824 s internal time as detection-to-recovery latency
or as a speedup over the previous partition trial.

Both GPU cleanup jobs completed at 17:17:55 UTC. Independent EC2 queries
confirmed all three instances terminated and zero matching volumes, network
interfaces, security groups or key pairs. All three temporary local SSH
private keys were absent.

### Local two-of-three release

Use the local MLX environment, an etcd 3.7.5 binary, OpenSSL supporting
`-copy_extensions` and the optional `pycryptodomex==3.23.0` dependency.
For example, install the dependency in an isolated target directory and
set `THRESHOLD_LIBS` to that directory:

```sh
cargo build --locked -p usxf-core --example seed_codec
PYTHONPATH="$THRESHOLD_LIBS" .venv-mlx/bin/python -B scripts/seed_threshold.py \
  /absolute/path/to/etcd target/debug/examples/seed_codec \
  .hf-cache/hub/models--Qwen--Qwen2.5-0.5B-Instruct/snapshots/7ae557604adf67be50417f59c2c2f167def9a775
```

The fixture uses [PyCryptodome's Shamir implementation](https://pycryptodome.readthedocs.io/en/v3.23.0/src/protocol/ss.html)
to split a fresh 16-byte AES-GCM wrapping key, not the model's KV cache.
The gateway retains the authenticated ciphertext and a roster of three
distinct Ed25519 public keys with per-slot share hashes. Each child process
receives one share and the expected fenced image hash. After the original
publication directory is removed, the harness kills one child and fences
the source. The two remaining holders sign the revision, fenced image hash,
challenge, expiry, slot and share hash. The gateway checks the current
ledger, distinct signatures and share commitments before opening the anchor.
It checks the signed seed chain and runs two cold MLX replays before racing
two activation transactions. Share holders do not receive write credentials.

[Local trials on an Apple M4](seed-threshold-20261220.json), commit
`6343d25`. Times start before fencing and include negative duplicate-share
checks. Publication, cluster startup and the original source are excluded.

| Offline holder | Approved pair | Anchor opened | Task confirmed | Winner |
| --- | --- | ---: | ---: | --- |
| 1 | 2 + 3 | 48.1 ms | 8.689 s | B |
| 2 | 1 + 3 | 45.8 ms | 8.367 s | B |
| 3 | 1 + 2 | 47.1 ms | 8.781 s | A |

Each trial matched all 128 reference IDs on both replays (16 retained,
112 regenerated), transferred zero KV and recorded one reservation and
one confirmation. The three voters stayed online. These are single trials
per pair, not latency guarantees or a prewarmed GPU comparison.

This is a trusted local gateway with ephemeral processes, not a distributed
key-management service. The same test account runs all processes. The
gateway creates the wrapping key, handles the shares during provisioning
and reconstruction, and has ledger access. The drill does not establish
isolation from that account, memory erasure, gateway failover or independent
authorisation of requests from an untrusted gateway. Separate tests cover
corrupt signed shares, stale releases, impersonation and unauthenticated
ledger writes. Set `ETCD_BIN` for the integration test.

### Four-host signed corruption drill

This command incurs AWS charges for **two g4dn.xlarge and two t3.small
instances**. Use the same pinned MLX fixture and prerequisites as the
three-host trial. The runner installs a hash-pinned Linux wheel on the
disposable hosts. The controller needs no threshold library.

```sh
PERMEANT_STATE_DIR="$PWD/.permeant-e2e/aws-seed" \
  AWS_REGION=us-east-1 AWS_AZ=us-east-1d AWS_INSTANCE_TYPE=g4dn.xlarge \
  bash scripts/aws-real-runtime-e2e.sh seed-threshold
```

The three voters are A, B and C. The three share holders are A, B and D.
C is the publishing supervisor and initial voting leader. D is a separate
CPU host on a different certificate trust root from the ledger, without
client or Raft credentials. A and B are trusted recovery services with
isolated T4 engines. They retain their own write leases.

1. Each holder generates its own Ed25519 identity. C accepts the identities
   over authenticated private links, binds the wrapped anchor to the expected
   fenced ledger image and sends each holder the envelope and only its own
   share. C checks all three durable storage receipts before source exit.
2. C must terminate and pass the same independent AWS gate as in the
   two-share trial before any recovery or fault process starts.
3. A and B fence the source, agree on a fresh challenge and independently
   query D. D changes one bit of its share **before signing** the response
   with its enrolled key. Both services must verify that signature, detect
   the commitment mismatch, and reject D alone, A+D and B+D. A transport
   error, invalid signature or missing fault fails this experiment.
4. Both services must open the anchor with A+B despite receiving D's
   response first, recheck the ledger, independently verify the chain and
   regenerate their continuations. They race separate claims, test retries
   and compare the final ledger hashes.

This tests a malicious share response, not compromise of a voting host,
credential theft or a Byzantine consensus protocol. This particular harness
requires D to answer so the fault can be proven. Loss of an honest holder
at the same time would leave fewer than two valid shares.

#### Uninterrupted four-host run

[Run 20261220-184407](seed-aws-20261220-184407.json) used commit `be78b9c`
on all four hosts, with debug pauses disabled. A and B prewarmed in
parallel for 224.305 s and 239.359 s. All three holders acknowledged
publication before source exit. The controller confirmed C terminated
at 18:52:33 UTC before launching the fault and recovery services. Both
reported `resumed_fence: false`. There was no restart or manual intervention.

| From the authenticated start signal on A | Seconds |
| --- | ---: |
| Both services rejected D and recovered the anchor with A+B | ≤0.381 |
| Both verified the checkpoint and receipt | ≤0.390 |
| A first valid token | 1.1853–1.1855 |
| B first valid token | 1.2145–1.2150 |
| B committed the confirmation | 3.1447–3.1452 |
| Both verified retries and ledger agreement | ≤3.174 |

A fenced the source. Only B won activation. Both services verified D's
signature and rejected D alone, A+D and B+D. A's write and retry were
fenced. B's retry returned `duplicate`. The final ledger hashes matched,
with one reservation and one confirmation. Both workers matched the
independent 128-token MLX reference (16 retained, 112 regenerated), with
zero cached prompt tokens and zero KV bytes transferred. The source
published 7,744 bytes of token IDs. The two sealed objects were 8,500
and 8,633 bytes, excluding custody and ledger traffic.

B's upper bounds include the full 0.374 ms start handshake. The controller
measured 41.986 s from observing source exit through C's termination checks,
then 13.226 s to launch the services and receive both reports: **55.212 s**
overall. The internal clock starts after launch and connection setup. This
is one observation, not a latency distribution.

The runner exited with status 0. Cleanup finished at 18:52:32 UTC for C,
18:53:30 for D and 18:59:45 for both T4 hosts. Independent EC2 queries
confirmed all four instances terminated and zero matching volumes, network
interfaces, security groups or key pairs. All four local private keys
were absent.

#### Previous four-host run with intervention

[Run 20261220-175756](seed-aws-20261220-175756.json) passed **on resume**,
not as an uninterrupted run. Commit `630dea4` published the checkpoint and
terminated C. Both workers refused release after fencing: C's SQLite
3.45.1 build and the workers' 3.55.0 build encoded the same transition
differently (secure deletion and writer version). The ledger remained at
revision 3, epoch 2, with no owner and only the original reservation.

On the same surviving instances, commit `68cebe9` retrieved the immutable
revision 2 by its pinned digest, regenerated the local fence and compared
it byte for byte with revision 3. It separately reproduced the supervisor's
expected digest using secure deletion and the original writer version on
a scratch copy. No live bytes, share commitments, pins or quorum history
were replaced. Both engines had timed out, so the retry loaded fresh empty
engines with compiled kernels available. EC2 termination was rechecked.
Commit `855ade6` subsequently made the publisher use the same explicit
encoding and tightened resume checks; those changes were tested locally.

| From resumed start on A | Seconds |
| --- | ---: |
| Both holders rejected D and released the anchor | ≤0.209 |
| Both signed generations and receipt verified | ≤0.217 |
| B first valid token | 0.9795–0.9799 |
| A first valid token | 1.0494–1.0496 |
| B confirmed the reservation | 3.0147–3.0151 |
| Both retry checks and ledger comparison | ≤3.043 |

A was ledger leader but only B won activation. Both replicas reported
a valid signature over D's invalid share and accepted only A+B. A's write
and retry were fenced; B's retry was a duplicate. Both ledger hashes
matched, with one reservation and one confirmation. Both outputs matched
all 128 MLX reference IDs, with 112 regenerated, zero cached prompt tokens
and zero KV transferred.

The controller took 8.773 s to launch the retry and collect both reports.
The **243.858 s** from source exit to final reports includes termination,
the failed attempt, diagnosis and restart. The internal timings exclude
the earlier fence and are not clean end-to-end failover measurements.

The original runner retained its failure status. The separate resume
controller exited successfully. C was verified gone at 18:06:06 UTC;
cleanup rechecked it at 18:09:40. D's cleanup completed at 18:10:18,
and A and B at 18:16:37. Independent EC2 queries confirmed four terminated
instances and zero matching volumes, interfaces, security groups or key
pairs. All four local SSH private keys were absent.

### Earlier failed attempt

Run `20261220-134228`, commit `cca3794`, us-east-1d. Both publication pins
were acknowledged and the source process was killed. The isolated process
reached vLLM initialization, which follows verification and reconciliation.
It exited with status 1 after 59.584 s of service time, without a recovery
report. That duration is **not** time to first token or task completion.
The exception was not retained. Subsequent runner versions collect the
private service journal in `target-logs/seed-recovery.log` before cleanup.
Keep this log private; do not publish raw engine diagnostics.

Cleanup was verified at 13:53:16 UTC: the instance terminated, and independent
queries found no matching volume, network interface, security group or key
pair. The local SSH private key was removed.
