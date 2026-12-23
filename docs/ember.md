# Ember: resume a seed without an inference server

Ember is an optional Rust CPU decoder. It can continue a verified Agent Seed
on a host without Python, MLX, vLLM or a GPU. The host still needs a local
model file. Neither the weights nor a KV cache travel inside the seed.

For real fixed-length text continuations, see [Recover an agent](seed-recover.md).
It explains how to check readiness, take ownership and retry a request.

## Run the offline drill

Provision Qwen/Qwen2.5-0.5B-Instruct, snapshot
`7ae557604adf67be50417f59c2c2f167def9a775`. Ember requires the original
988,097,824-byte BF16 model.safetensors file with SHA-256
`fdf756fa7fcbe7404d5c60e26bff1a0c8b8aa1f72ced49e7dd0210fe288fb7fe`.
The offline commands do not fetch it. Only the handoff drill with an explicit
`--artifact-origin` can retrieve it.

```sh
cargo build --locked --release -p permeant-cli --features ember
env -i PATH=/nonexistent ./target/release/permeant-cli ember-drill --weights /path/to/model.safetensors
```

The drill constructs two signed, encrypted generations from a public token
fixture. It fences a simulated writer, reconstructs the cache from 1,936 IDs,
and checks 16 retained plus 112 generated IDs against the MLX digest before
allowing one simulated confirmation. It rejects a stale writer and a duplicate
confirmation. This is not an external witness or a live host fault.

## Use a private seed

On Apple Silicon macOS and x86-64 Linux, new checked recoveries and
`ember-drill` prefer mixed precision. Other platforms prefer F32.
Issue the seed for the target's `Precision::preferred_recovery()` and send
the checked envelope described below. Use `--f32` for the baseline or
`--mixed` to require mixed precision. INT8 always requires `--int8`.
An explicit mode never retries with another profile.

### Legacy F32 requests

A trusted controller must supply the two-generation JSON `ReplayPair` on a
private stdin pipe, including the decryption key, independent signer and pins,
expected boundaries, token hashes and fenced epoch. Never log the input.
Run `permeant-cli ember-resume --weights PATH --tokens 3` with that pipe.
Success returns three little-endian u32 IDs on stdout. Failures return a
nonzero status. No tokenization, text rendering or EOS stopping is performed.

For compatibility a bare pair without flags still requires the original
F32 `permeant_ember::profile()`. Never relabel an
existing runtime's seed. The CLI checks the pair before loading weights, at
replay and before releasing output. Rust callers can use `preflight`,
`Ember::load` and `Ember::resume`; recheck freshness before using the result.
Raw `greedy` is unauthenticated. No output grants permission to write.
The controller must independently verify fidelity and current ownership
before effects. The optional handoff drill provisions an isolated runtime
from a pinned local or HTTPS bundle, not a system-wide installation.

## Local Ember to MLX handoff

On Apple Silicon, provision the pinned snapshot plus MLX 0.31.2 and
mlx-lm 0.31.3 in a trusted environment. From the checkout:

```sh
cargo build --locked --release -p permeant-cli --features ember
./target/release/permeant-cli ember-handoff-drill \
  --snapshot /path/to/snapshots/7ae557604adf67be50417f59c2c2f167def9a775 \
  --mlx-python .venv-mlx/bin/python --mlx-script scripts/seed_mlx.py
```

Use only operator-approved executables and scripts. This public-fixture
drill starts a fresh offline MLX process after simulated fencing and seed
preflight, concurrently with mixed Ember recovery. Ember generates 32 IDs,
checks them against the fixture, drops its engine and sends 1,968 IDs over
a private pipe. No seed key, lease or KV crosses the pipe. MLX verifies the
snapshot and starting cursor, reconstructs its own cache, generates the
remaining 80 IDs and checks the full digest. The controller requires a
successful exit and exactly 320 reply bytes within 30 seconds of transfer.
It verifies the digest and expiry before simulating one confirmation.


This demonstrates process startup and cursor continuity. It does not
install a runtime, leave a persistent service running, authorise real
effects or handle arbitrary private tasks.

### Provision an isolated worker

Instead of using installed MLX packages, the operator can prepare an
offline bundle on a trusted Mac with the same architecture and Python ABI.
Inspect the full site-packages tree before packaging: this is executable
code, not model data. Keep its approved SHA-256 in a separate trusted
configuration, never alongside an untrusted seed as proof of origin.

```sh
python3.12 -I -B -S scripts/seed_mlx.py pack .venv-mlx/lib/python3.12/site-packages runtime.zip
./target/release/permeant-cli ember-handoff-drill \
  --snapshot /path/to/snapshots/7ae557604adf67be50417f59c2c2f167def9a775 \
  --mlx-python /opt/homebrew/opt/python@3.12/bin/python3.12 \
  --mlx-script scripts/seed_mlx.py --runtime-bundle runtime.zip \
  --runtime-sha256 "$APPROVED_RUNTIME_SHA256"
```

This mode requires a trusted interpreter, bootstrap script, matching local
model and prepositioned bundle. It disables installed site packages, checks
the archive bytes before extraction into a private temporary directory and
loads MLX once. The worker accepts multiple requests over its private pipe
until EOF. Frames start with little-endian u32 cursor and count. Only the
initial request includes history. Each response includes the advanced
cursor, count and token IDs. The worker enforces contiguous positions,
1–128 tokens per request and a 2,048-ID context. No lease is passed.

The controller checks two 40-ID replies before closing the session and
removing the temporary runtime. This is session persistence, not an unattended service.

## Mixed precision: BF16 weights, F32 accumulation

Use the original safetensors file, not EQ8. No offline conversion is required.

```sh
/usr/bin/time -l env -i PATH=/nonexistent ./target/release/permeant-cli ember-drill --mixed --weights model.safetensors
```

For private recovery use `ember-resume --mixed` with the same checked JSON
envelope described under INT8, issued for `Precision::Mixed.profile()`. An
F32 or EQ8 seed is not interchangeable. The separate Rust `resume_checked`
method checks the first new ID immediately; callers must still validate the
full continuation before activation. The CLI never streams unverified IDs.

Mixed mode maps a verified private snapshot (988 MB temporary space).
It widens BF16 rows on demand during single-token projections, using NEON on
little-endian Arm64, AVX2 on supported x86-64 CPUs and a portable loop
elsewhere. Mixed prefill batches up to 2,048 IDs on Apple silicon and
512 elsewhere. Larger batches trade activation space for fewer repeated
weight expansions. Prefill expands only the current projection for BLAS and parallelises
64-query causal attention tiles and activation work on a four-worker pool.
KV, activations and accumulation stay F32. Different reduction orders can
still change greedy choices on other inputs.


## Opt-in memory-mapped INT8

Build the CLI as above. Pack once on a provisioning machine. The packer
requires the pinned source, and refuses to overwrite an existing destination.
The recovery machine needs only the CLI and model.eq8, plus temporary space
for one private 496,071,685-byte snapshot per engine. The snapshot is mapped
read-only, checked against the embedded SHA-256 and released on drop. This
is deliberately not a zero-copy mapping of a mutable user file.

```sh
cargo run --locked --release -p permeant-ember --example pack -- model.safetensors model.eq8
/usr/bin/time -l env -i PATH=/nonexistent ./target/release/permeant-cli ember-drill --f32 --weights model.safetensors
/usr/bin/time -l env -i PATH=/nonexistent ./target/release/permeant-cli ember-drill --int8 --weights model.eq8
cargo run --locked --release -p permeant-ember --example compare -- model.safetensors model.eq8
EMBER_WEIGHTS="$PWD/model.safetensors" EMBER_EQ8="$PWD/model.eq8" cargo test --locked --release -p permeant-cli --features ember --test ember -- --include-ignored --test-threads=1
```

EQ8 uses symmetric signed INT8 matrix rows with F32 scales. Single-token
projections quantise activations dynamically and accumulate integer products
in i32 (Arm dot-product path or portable fallback). Batched prefill temporarily
expands one projection at a time for F32 matrix multiplication. Norms, biases,
attention and reconstructed KV remain F32.

For `ember-resume --int8 --weights model.eq8 --tokens N`, issue a seed for
`Precision::Int8.profile()`. Supply a private JSON object containing `pair`
(the usual ReplayPair) and `expected_sha256` (independent `sha256:…` pin of
the N new little-endian u32 IDs, without retained IDs). Missing or mismatched
evidence yields no tokens. This supports witnessed replay, not prediction of
unknown future tokens. Rust callers of `Ember::load_as` must independently
check the continuation themselves. No automatic profile substitution.
