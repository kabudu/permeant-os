# Native KV transport: MLX to binary vLLM handoff

Use `PERMEANT_EXTRACTOR_MODE=binary_command` with the MLX extractor and
`--transfer-codec qatq`. Use `PERMEANT_INJECTOR_MODE=binary_command` with
the vLLM injector and the loopback receiver's `--binary-recovery` option.
Set `PERMEANT_NATIVE_KV=1` on the daemon to refuse legacy transfers.
Both endpoints must support the new scheme. JSON control messages and the
old JSON fixture path remain supported; tensor values on this path are binary.
This is an exact QATQ 0.9.0 tensor transfer, not an LG01 incremental store.

The AWS runner defaults to native KV for full binary QATQ recovery. Request
`{"seq_len":1920,"tensor_format":"PKC1"}` from the pinned MLX exporter's
`/extract` endpoint before provisioning. Independently retain the SHA-256
of the **whole binary response** as `PERMEANT_EXPECTED_CHECKPOINT_SHA`.
Legacy JSON pins require `PERMEANT_NATIVE_KV=0`; never substitute one hash for
the other. The runner's historical .json checkpoint filenames hold opaque
bytes. Continue to use the existing off-host verification and fencing gates.
The target must support the source dtype and combined batched torch layout.
An FP16-only target such as the previous T4 requires an explicit
`PERMEANT_ALLOW_BF16_TO_FP16=1` for BF16 input. This is **not lossless**;
nonfinite conversions are rejected and continuation must be checked separately.

## Format and validation

- PKC1: four magic bytes followed by five little-endian u32 fields: type
  (1 BF16, 2 FP16, 3 F32), layers, tokens, KV heads, head dimension. One
  sequence, uniform dtype, layer-major K then V, each [token, head, dim].
  Words are little-endian. No quantization, trailing bytes or mixed dtypes.
- USXF scheme `qatq-native-v1`: one exact QATQ tensor per layer/block/role,
  K then V. The legacy raw_f32le_len field is unused (zero). USXF dtype,
  codec metadata and sized QATQ decoding must agree. The receiver checks
  order and zero padding, reverses the permutation and hashes the canonical
  frame against the header and configured recovery pin before injection.
  Outside pinned recovery this is a consistency check, not proof of origin.
- PKV2: magic, u32 LE metadata length, JSON descriptors with block identity,
  block size, tensor names, shapes and common dtype, then contiguous LE
  tensor buffers in descriptor order. Limits: 512 MiB checkpoint, 64 MiB
  framed block, 64 KiB metadata, 256 layers, 65,536 blocks and 131,072
  layer-block pairs. Native placement checks the written bytes against the
  staged destination tensor. PKV1 is the historical F32 injector format.

## Reproduce the local comparison

Apple M4, Rust 1.97.0, locked release build, MLX 0.31.2, mlx-lm 0.31.3,
NumPy 2.4.6. Set the model path to an existing local snapshot of
Qwen/Qwen2.5-0.5B-Instruct revision 7ae557604adf67be50417f59c2c2f167def9a775.
Use the default MLX prompt without overrides.

```sh
cargo build --locked --release -p permeant-cli
HF_HUB_OFFLINE=1 PERMEANT_MLX_MODEL_ID=.hf-cache/hub/models--Qwen--Qwen2.5-0.5B-Instruct/snapshots/7ae557604adf67be50417f59c2c2f167def9a775 \
  .venv-mlx/bin/python -B scripts/benchmark-native-kv.py target/release/permeant-cli
```

One fresh 1,920-token capture (24 layers, two KV heads, width 64) supplied
both arms. Widening only shifted BF16 words left 16 bits. The historical
AWS JSON checkpoint was not retained. F32 reproduced all three recorded
compressed byte counts, not proof of identical historical input.
One warm-up pair with token checks, then seven randomized pairs, seed 910.
Fresh CLI and daemon processes per run, loopback, 32 outstanding chunks,
one migration at a time. [Raw output](native-kv-samples.jsonl): arrays are
pair (0 warm-up), dtype, QATQ bytes, encode ms, streaming ms, CLI total ms.
Objects record input hashes, warm-up token hashes and comparator counts.

| Metric | Widened F32 | Native BF16 |
|---|---:|---:|
| Padded bytes | 50,331,648 | 25,165,824 |
| Zstd level 3 | 20,405,381 | 17,862,018 |
| LZ4 | 28,739,217 | 22,969,224 |
| QATQ bytes | 13,320,355 | 13,363,889 |
| Median encode ms | 213.12 | 112.82 |
| Median streaming ms | 448.28 | 156.42 |
| Median CLI total ms | 1,067.58 | 657.67 |

Paired total savings: median 406.42 ms, range 376.87–436.89 ms. Streaming
includes comparator work, encoding, transport and ACKs. Total includes
fixture extraction, layout, verification and the Python checking injector,
not capture, off-host recovery, GPU placement or inference. BF16 cut time
but increased compressed size 0.33%. These are single-machine measurements.

All 384 tensors per migration matched independent NumPy permutations and
padding byte-for-byte. Both warm-up restores rebuilt the MLX cache from
the actual injector buffers, reused 1,904 tokens and processed the remaining
16. Each matched 128/128 greedy IDs from independent full prefill.
F32 was narrowed only after verifying every low halfword was zero.
The test does not establish cross-runtime continuation on vLLM.

## Next experiment: one-host AWS recovery comparison (pending)

No EC2 resources were provisioned for this comparison. Start with fresh AWS
authentication. Build both release binaries from the same committed tree,
including the native adapters. Before provisioning, adapt the single-run
runner to reuse one g4dn.xlarge for both arms with one outer cleanup trap.
Do not run two independent provisioning cycles.

1. Capture PKC1 once. Derive the exact widened F32 arm as in the benchmark,
   pin both frame hashes independently, and retain the same token reference.
   Use the same 32-chunk window, transport, archive codec and vLLM revision.
2. Reset the worker, cache, gateway, leases and staging between arms. Prewarm
   each target before the alert. Both source formats must reach the same T4
   cache dtype. The current conversion guard allows BF16 to FP16 by explicit
   opt-in but rejects native F32 to FP16. Implement and test a controlled
   comparison path before launch; verify the two destination tensors agree.
3. Measure alert to first valid token and first completed fixture task.
   Check off-host restore, source fencing, replay rejection, eight blocks,
   prefix reuse and 128 continuation IDs. Record any destination rounding
   separately from exact transport. Retain timing uncertainty and failures.
4. Verify instance termination and removal of the volume, network interface,
   security group, key pair, temporary credentials and local listeners.
