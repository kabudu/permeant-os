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

The tested MLX to vLLM path reconstructed context without transferring KV data.


## Recovery checks

Completed local tests matched all 128 reference IDs without sending KV state. Two consumers produced one SQLite report and the old writer was refused. Cross-host tests exercised leader changes with a delayed write. These are scoped tests, not universal guarantees. For service deployment see [Recover an agent](seed-recover.md) and [Native voters](native-voters.md).
