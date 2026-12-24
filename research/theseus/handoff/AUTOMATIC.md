# Automatic checkpoint experiment

SDK base 3677221. 964b45f froze two issue tickets with one clause per
function and independent checks before sampling. The driver starts work
on the first clause, then interrupts at a function boundary. A fresh worker
gets code from a pinned file and the original outstanding issue text. It
gets no custom recovery message, history, tests, KV or human solution.
Each worker unloads its local model. This is a Python prototype on one
host, not a signed Agent Seeds integration or a host-loss test.

**Claim tested:** all checks must pass in both directions on both tickets.
One failure refutes it. Only one deterministic sample per cell; the checks
within a task are not independent replicates.

First pass (automatic/): both senders failed nested nonfinite values;
Phi also left the chat lists shared. The gate prevented those transfers.
Gemma completed chat isolation. Phi with or without the outstanding
requirement scored 6/12, preserving the change but not finishing the header.
Thus 0/4. Controls exist only for this one eligible transfer.

Follow-up (patches/): reuse exactly those source attempts. Compare test
outcomes by symbol, discard failed functions, keep verified character edits
relative to a SHA-256-pinned SDK module and original unresolved clauses.
No model summary. The destination retrieves local standard-library docs and
generates one anchored patch per open function. This changes several factors
and is exploratory. The 340–420 bytes exclude the preinstalled base, issue
routing infrastructure, runtime, tests and model. This is not a minimality
proof. A digest is not authentication. Test mapping and issue decomposition
are supplied by the harness, not inferred from arbitrary conversations.

| Source → target | SDK module | Bytes | Literal | Offline indentation handling |
|---|---|---:|---:|---:|
| Phi → Gemma | client | 380 | 8/11 | 11/11 |
| Gemma → Phi | client | 380 | 5/11 | 5/11 |
| Phi → Gemma | memory_graph | 420 | 6/12 | 6/12 |
| Gemma → Phi | memory_graph | 340 | 6/12 | 6/12 |

The literal run was 0/4. A post-hoc parser adjustment to indent relative
blocks in saved edits (no inference) yielded one restart, not continuation:
no Phi edit survived validation. Gemma's token list patch matched multiple
sites and was rejected. Phi's unrelated hash edit did not improve results
and was discarded. Only Gemma → Phi memory_graph carried completed work:
the 340-byte checkpoint reconstituted all six previously passing cases,
but Phi failed the other six. Do not promote generated edits to production.

From research/theseus, with the local Docker image pinned in drill.py:

    python3 -B handoff/test_partial.py
    python3 -B handoff/auto.py handoff/automatic --replay
    python3 -B handoff/partial.py handoff/patches --replay
    python3 -B handoff/indent.py

Both raw experiment commands deliberately exit nonzero for incomplete
tasks. Check the printed outcomes, not just the exit status. Model pins,
seed and generation limits are in drill.py. No deployment or SDK edits.
