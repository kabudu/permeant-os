# Native KV recovery on one AWS T4

Run `20261220-100752`, tree `01de04b4c3955c566c9c1f5ca65eaa5f599b82ba`.
One randomized pair (BF16 first), one g4dn.xlarge in us-east-1d, fresh
prewarmed vLLM 0.23.0 workers, separate gateways, staging and leases.
Release builds, QATQ 0.9.0, 32-chunk window, WSS/mTLS, SSH reuse, Zstd
off-host archives, deferred diagnostics. Both PKC1 hashes matched the
[local benchmark pins](native-kv-samples.jsonl). F32 is the same BF16
capture widened exactly, not a model running inference at higher precision.

| Metric | BF16 | Widened F32 |
| --- | ---: | ---: |
| Alert to first valid token | 14.642 s | 100.155 s |
| Alert to durable fixture task | 27.011 s | 118.229 s |
| Cross-host clock uncertainty | ±0.322 s | ±0.268 s |
| Off-host archive bytes | 17,802,248 | 20,691,914 |
| Download interval after stale-write rejection | 5.722 s | 91.173 s |
| Migration start to commit | 10.629 s | 11.093 s |
| QATQ encode (within migration) | 150 ms | 283 ms |
| ACK wait (within streaming) | 4.504 s | 4.395 s |
| Streaming total | 4.904 s | 5.036 s |
| vLLM registration callbacks (sum) | 468 ms | 506 ms |
| QATQ payload bytes | 13,363,889 | 13,320,355 |
| Commit to fidelity probe collected | 7.822 s | 12.981 s |

Times exclude installation and warm-up. The first token timestamp is
validated against both references after generation. The first completed
task is the gateway's durable write after fidelity checks and activation,
not an arbitrary agent workflow. Download is the local monotonic interval
from stale write rejection to archive download completion; it is not QATQ
streaming. The 85.45 s difference in that interval accounts for nearly
the entire 85.51 s first-token gap. From migration start to first token
the observations were 7.92 s and 8.03 s, indistinguishable within clock
uncertainty. Do not infer a general end-to-end speedup from this pair.
For a repeat, measure the off-host download independently and test smaller
fidelity receipts before activation, preserving the full checks. ACK waits
dominated streaming in both arms; further codec tuning alone cannot remove them.

Both arms verified the pinned off-host checkpoint, eight logical blocks,
128 physical slots, 384 exact QATQ chunks without pass-through, and 1,904
reused prefix tokens after resetting the baseline cache. All 128 continuation
IDs matched MLX and native vLLM. The T4 used explicit FP16 conversion;
134 values rounded per arm. All 192 layer-block readbacks were identical
between arms. Both rejected stale source writes and duplicate task execution.
This is checkpoint recovery under a controlled fault, not seed-only recovery.

[Machine-readable paired results](native-kv-aws-2026-12-20.json) include
the phase timestamps. Missing/corrupt archive probes were not exercised
in this timed pair. Cleanup verified termination and removal of the volume,
network interface, security group, key pair, local keys and listeners.
