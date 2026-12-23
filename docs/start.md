# Try PermeantOS

A **move** transfers work while the original machine is available.
**Recovery** uses an earlier checkpoint when that machine can no longer help.
Both examples below run locally with synthetic data. Neither protects a live job.

## Move a test job

With the [v0.3.0 binary](release-artifacts.md) on your PATH, run
`permeant-cli starter-demo --seq-len 128`. For the source commands
below, use a checkout containing Agent Seeds and a current Rust toolchain:

```sh
cargo build --locked -p permeant-cli
./target/debug/permeant-cli demo --seq-len 128
```

The CLI starts a temporary receiver on your computer, sends simulated model
state, checks it and stops the receiver. Open
`.permeant-demo/starter-demo-report.json`. Look for `"success": true` and
follow `manifest_path` for the transfer details. Use `--out-dir` to keep
separate reports. If the command fails, check directory permissions and
whether your environment allows local network connections.

For a real move, [check your model and runtimes](model-runtime-validation-matrix.md)
before [setting up adapters](runtime-adapter-protocol.md). The demo does not
install adapters or validate your model.

## Interrupt a test job

Use a new directory each time. This command needs no weights,
cloud account or running service.

```sh
./target/debug/permeant-cli seed-integrity-drill --state-dir ./seed-run --fault-at 17
```

At step 17 the test changes one token. A separate check catches it. The JSON
output should include:

| Field | Expected | Meaning |
| --- | --- | --- |
| `restored_generation` | 16 | The last good checkpoint was used. |
| `source_write_rejected` | true | The old writer could not commit. |
| `duplicate_rejected` | true | An operation could not run twice. |
| `kv_bytes` | 0 | No model cache was transferred. |

This [local drill](seed-drill.md) tests a scripted sequence, not a real model
or detection of every kind of compromise. Run `./target/debug/permeant-cli drills`
to list other tests without executing them.

## Protect a real job

Use the Linux or Apple silicon release binary and run `permeant-cli doctor --json`.
To build from source on Unix instead:

```sh
cargo build --locked --release -p permeant-cli --features ember
./target/release/permeant-cli doctor --json
```

`doctor` reports build capabilities offline. Its JSON object contains
`version`, `offline`, `ember` and `seed_service`. Look for both feature flags
set to `true`. This does **not** verify a model, credentials or connectivity.
If the command is missing, check that you ran the v0.3.0 binary.

1. Provision the approved model weights, private keys and
   [three voters](native-voters.md). Two voters must agree on who can write.
2. Follow [background service setup](seed-recover.md#set-up-background-protection-once-linux).
   Start the standby before sending work to the publisher. Protection starts
   at the first approved checkpoint. After setup, no manual command is needed
   when publication stops.
3. For jobs with external effects, configure the [archive worker](seed-recover.md#durable-agent-state-and-archive-tool).
   Check its acknowledgement, not just the token receipt. If confirmation is
   missing, reconcile that request before retrying. Do not start a fresh job
   to force a retry.

[Agent Seeds](seed-recover.md#supported-workloads) supports one active job per agent, fixed-length greedy text and
approved tools. It does not capture an arbitrary running process or protect
writes outside those tools. The seed contains neither model weights nor a
complete copy of the host. [Recovery checks](seed-drill.md) ·
[Full design](agent-seeds.md) · [Documentation](index.md)
