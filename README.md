<p align="center">
  <img src="docs/assets/permeantos-phaseweave.svg" alt="PermeantOS Phaseweave logomark" width="160" height="160" />
</p>

# PermeantOS

**Move an AI agent to another machine without starting its task over.**

PermeantOS is open-source software for moving work between compatible AI runtimes.
For example, an agent can start on a Mac, continue on a cloud GPU and bring
the updated work back to the Mac.

## Try a local move

With [v0.3.1](https://github.com/kabudu/permeant-os/releases/tag/v0.3.1) installed:

```sh
permeant-cli demo --seq-len 128
```

Or, from this checkout with Rust installed:

```sh
cargo run --locked --bin permeant-cli -- demo --seq-len 128
```

Look for `"success": true` in `.permeant-demo/starter-demo-report.json`.
This simulates a handoff on your computer. No model, GPU or cloud account required.

## What if the first machine disappears?

**Agent Seeds can finish an interrupted text job automatically.** While an agent
works, a publisher saves small, signed checkpoints off the machine. If updates
stop, a prepared standby can rebuild the working context without the original
machine or its model cache. A majority of three voters must block the old
writer and authorise the replacement before it can commit a result.

The v0.3.1 Linux and Apple silicon binaries include Ember, the CPU engine.
To enable protection, set up a separate standby with approved model weights,
private credentials and three voters. Protection starts at the first approved
checkpoint. The seed contains neither the model nor a copy of the machine.

[Try a simulated interruption](docs/start.md#interrupt-a-test-job) ·
[Set up automatic recovery](docs/seed-recover.md) ·
[Read the full proposal](docs/agent-seeds.md)

For coding tasks, the Unix CLI built from this branch can also
[save selected Git files and restore them in a new checkout](docs/workspace.md).

## What has been tested?

- **Live migration:** Qwen2.5 moved from Apple MLX to AWS vLLM and back.
  All 128 tokens checked after the outward move matched the reference.
  [Round trip](docs/aws-real-runtime-long-horizon-2026-06-21.md) · [Supported combinations](docs/model-runtime-validation-matrix.md)
- **Recovery:** Agent Seeds supports one active job per agent. Set a fixed token
  count and use greedy decoding (always choose the most likely next token).
  Only configured tools can save results. Completed local tests reproduced all 128 tokens and
  wrote one report across two consumers. [Setup and limits](docs/seed-recover.md)

## Where next?

[Getting started](docs/start.md) · [Documentation](docs/index.md) ·
[Contributing](CONTRIBUTING.md) · [Apache 2.0](LICENSE)

Keep prompts, checkpoints, keys and migration reports private.
[Report a security issue](SECURITY.md).
