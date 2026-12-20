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

## Follow-up: rolling window, SSH stream and compressed probe

Run `20261220-130016`, commit `11b1f33`, tree
`ef28ee939ff5032837ab321969818daf6ef4b04a`, same profile and two PKC1 pins.
F32 ran first this time. One prewarmed g4dn.xlarge, separate workers and
leases. [Phase timings and CLI profiles](native-kv-aws-stream-2026-12-20.json).
This run did not use the subsequent PKC2 implementation.

| Seconds | BF16 before | BF16 after | F32 before | F32 after |
| --- | ---: | ---: | ---: | ---: |
| Alert → first generated token validated retrospectively | 14.642 | 8.207 | 100.155 | 11.246 |
| Alert → first durable fixture task | 27.011 | 12.414 | 118.229 | 15.501 |
| Post-fence archive download | 5.722 | 1.561 | 91.173 | 2.250 |
| Streaming | 4.904 | 2.940 | 5.036 | 3.332 |
| ACK wait within streaming | 4.504 | 2.599 | 4.395 | 2.797 |
| CLI commit | 4.475 | 4.883 | 5.042 | 5.149 |
| Commit → full probe collected | 7.822 | 0.551 | 12.981 | 0.532 |

Clock uncertainty for the new cross-host times was ±0.125 s BF16 and
±0.141 s F32. Full fidelity verification finished at 11.839 s and 14.896 s
respectively, before activation. No checkpoint was prefetched. QATQ payload
sizes were unchanged, with 384 exact chunks each. Both restored the verified
off-host archive, reused 1,904 tokens and matched 128/128 IDs against both
references. Fencing, replay rejection and all 192 cross-arm placement hashes
passed. Both arms rounded 134 values on explicit FP16 placement.

Do not attribute all elapsed savings to the code or the dtype. The network
intervals varied sharply, the F32 header took 1.378 s versus 0.182 s BF16,
and the three changes were deployed together. Commit was slower on both
arms. This is one pair per version, not a latency distribution.

Cleanup completed at 13:24:20 UTC. Independent EC2 queries confirmed
termination and absence of the test volume, ENI, key pair and security group.
