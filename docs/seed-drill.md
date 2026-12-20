# Resume an interrupted reservation

A reservation succeeds, but its acknowledgement never reaches the agent.
Starting over could reserve the item twice. In this local experiment the
replacement checks the reservation ledger and sends one confirmation.
Two replacements try; only one gets permission to write.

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

**Experimental, not yet a passing GPU drill.** This command incurs AWS charges.
It needs the same local MLX fixture, AWS credentials and a committed checkout.
It creates one g4dn.xlarge, then terminates it. The prior PKC1 transfer results
are not evidence that a seed alone can complete this test.

```sh
PERMEANT_STATE_DIR="$PWD/.permeant-e2e/aws-seed" \
  bash scripts/aws-real-runtime-e2e.sh seed-recovery
```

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
4. The intended next steps are to load an empty vLLM engine, generate the
   remaining 112 tokens, check the full output digest and recheck the receipt
   in the activation transaction before confirming once. No KV is uploaded.
   The timer starts before fencing, after service startup, and includes cold
   dependency checks, model loading and generation. It excludes provisioning,
   model downloads, publication and source termination.

This isolates recovery from the Mac, not from an attacker controlling the T4
host. The anchor, ledger and objects share that host. The authority is durable
across process restart, not host failure or rollback of the entire disk. The
fixture source lease is not a production credential. There is no automatic
rollback or unfenced retry. The local two-contender test is separate.

### Recorded attempt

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
