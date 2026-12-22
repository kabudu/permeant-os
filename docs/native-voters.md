# Native recovery voters (experimental)

A voter records which agent may write. Run the **same Ember-enabled
permeant-cli** on three independently powered, trusted hosts. Two must
agree. No separate consensus server, Python, model, replay key or GPU is required on a voter.
One host with three processes is useful for testing, not availability.

Agent Seeds uses one fixed OpenRaft cluster. Never operate two authorities
for the same jobs or point active jobs at a new empty ledger: it has none
of their fences. There is no membership-change tool.

Upgrade all voters together during a maintenance window, keeping their
existing databases and cluster identity. Do not initialise a new cluster.
PSB1 voters reject older peers because write validation changed. Upgrade
readers before resuming publication: new readers accept legacy JSON backups,
but old readers cannot restore PSB1. The new backup stores two sealed PAS1
packets verbatim, each prefixed by a little-endian 16-bit length, after the
PSB1 magic and before the JSON metadata. The replay key stays separate.

## Provision once

Use private, durable local storage (directory mode 0700, absolute physical
paths without symlinks). Give each voter a separate database and a fixed
IP. Generate a unique cluster name, e.g. `native:` followed by 32 random
hex characters. Use identical address lists in identical order everywhere.
Voter 1 uses the first IP in each array. Change only `id` (1, 2 or 3)
and the local paths for each host.

```json
{
  "id": 1,
  "cluster": "native:replace-with-random-cluster-id",
  "peers": ["10.0.0.11:7380", "10.0.0.12:7380", "10.0.0.13:7380"],
  "endpoints": ["10.0.0.11:7379", "10.0.0.12:7379", "10.0.0.13:7379"],
  "tls": "/srv/permeant/tls",
  "database": "/srv/permeant/voter.db"
}
```

Use two independent private certificate authorities per cluster. Keep
signing keys offline. Install these PEM files under `tls`:

- `peer.ca`, `peer.crt`, `peer.key`: dedicated voter CA and that voter's
  unique peer certificate with client and server EKUs and peer IP SAN.
- `client.ca`, `server.crt`, `server.key`: service CA and that voter's
  server-only certificate with endpoint IP SAN.

Restrict the peer port to the other voters. Restrict the service port
to trusted controllers and effect workers. Issue them separate client-only
certificates (`client.ca`, `client.crt`, `client.key`). Never put these
credentials on an untrusted source. Every authenticated controller has
write authority over this cluster's entire /permeant/ namespace; there
are no per-agent ACLs. Use separate clusters for separate trust domains.
This protocol handles crashes and partitions, not malicious voters.

Start 2 and 3 first, then 1. Run once on **each new host**:

```sh
permeant-cli voter --config voter.json --init
```

This stays in the foreground. Only voter 1 proposes the initial membership.
Copy `cluster` and `endpoints` into the [recovery and archive settings](seed-recover.md)
and use each client's own TLS directory. Verify a majority with
`permeant-cli seed-archive --config archive.json --check`. No effect is
delivered by this check. For normal starts **omit --init**:

```sh
permeant-cli voter --config voter.json
```

Switch one voter at a time to the [user unit](../deploy/systemd/user/permeant-voter.service)
after the initial cluster is live. Wait for each voter to catch up before
stopping another. Never recreate or roll back a lost database under an
existing voter identity. Stop and investigate if storage is missing or the
roster changes. The unit deliberately fails closed.

## Operational limits

The service accepts only the native ledger API under `/permeant/v1/`.

For a short diagnostic run, set `PERMEANT_VOTER_DIAGNOSTICS=1` on each
voter. Unset it for timing runs. Compare term, leader, applied index and
lease ticks on the majority. An isolated leader can append proposals to
its own log without applying them. A growing log alone does not show
that a write committed. The tick counter advances only with active leases.
The client must send the matching `x-permeant-cluster` header on every
request. A timeout does not prove a write failed;
retry the same request ID and reconcile the durable receipt. Leases count
replicated 200 ms ticks, so losing a majority delays expiration. No majority
means no confirmed writes or authoritative reads.

Snapshots compact the Raft log, not historical receipts. The state is
currently serialized as a whole; snapshot reception is capped at 64 MiB.
Use bounded trials only. Long-running retention, host replacement,
independent-host network partitions and disaster recovery need qualification
before production use.

To reproduce the local process tests set `EMBER_TEST_BIN_DIR` to the
absolute release binary directory and `MLX_SNAPSHOT` to the directory
containing the pinned Qwen model.safetensors. Run
`python3 -m pytest -s tests/test_native_voter.py tests/test_seed_recover.py::test_packaged_effect_latency` with OpenSSL 3+.
Python is the fault injector and observer, not a voter dependency.
