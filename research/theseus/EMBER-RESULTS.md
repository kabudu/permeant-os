# Deliberium Ember: retain within PermeantOS

**Cold gate failed.** On this Mac Ember was quicker than CPU MLX on all
six fresh-process pairs, but slower than GPU MLX on every pair. Median
of six Ember / GPU time ratios: 1.236, above the required 0.80. No
independent repository, release or dependency change.

| Fresh process | Median seconds | Range | Correct | Correct within 5s | Max RSS MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Ember mixed CPU | 3.29 | 2.87–7.38 | 2/6 | 2/6 | 1152 |
| MLX CPU | 16.03 | 11.29–23.28 | 3/6 | 0/6 | 1396 |
| MLX GPU | 2.87 | 2.23–3.39 | 2/6 | 2/6 | 1201 |

Ember and GPU MLX both emitted A (subscription) on every ticket. Matching
all six tokens is not evidence of useful discrimination. Even literal
keywords got 4/6. One CPU MLX prediction differed and was correct.
These inputs test this checkpoint and prompt, not a ceiling for either
engine. The repetitive archive, background load, differing numeric paths
and Python runtime startup limit interpretation. No GPU memory or
isolated kernel throughput claim. This is not a llama.cpp comparison.

[Protocol](EMBER-GATE.md) and [raw trace](ember-gate.jsonl). M4, 24 GiB,
Rust 1.100.1, release, MLX 0.31.2, mlx-lm 0.31.3. The worker verifies
the pinned model; MLX also checks snapshot metadata. Each timing ends
at the first output line. After 18 cold observations the controller was
interrupted during warm-up because cold qualification was impossible.
Ignore the trailing resident cleanup RSS. No warm, constrained-host,
disconnection, duplicate-effect or handback qualification claimed.

From the repository root, with the existing verified Qwen snapshot and
MLX environment described in [Ember](../../docs/ember.md):

```sh
cargo build --locked --release -p permeant-ember --example recovery_probe
.venv-mlx/bin/python -B research/theseus/ember_gate.py run /path/to/7ae557604adf67be50417f59c2c2f167def9a775 target/release/examples/recovery_probe fresh.jsonl
```

The original runner continues to warm trials unless manually stopped.
Trace SHA-256: `21e7981728032d93c71fafb1bc1f2aca05db39158ce8012b5b15ad3dec49b49e`.
