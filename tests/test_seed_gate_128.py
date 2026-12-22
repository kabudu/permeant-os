"""Opt-in 128-ID release gate. Requires a pinned MLX snapshot and offline bundle.

Use PERMEANT_GATE_128=1 and the MLX variables from test_seed_recover.py.
For first-token timing only, apply seed_gate_128_timing.patch in a disposable
checkout, rebuild and set PERMEANT_CHECKED_BUILD=1. Never ship that build:
11906 is the held-out token at output index 16 for this exact fixture. It is
checked after argmax, never fed into the decoder. All 128 IDs are also hashed.
"""
from contextlib import ExitStack
import base64
import hashlib
import json
import os
from pathlib import Path
import secrets
import select
import sqlite3
import struct
import subprocess
import time

import pytest

from test_seed_recover import voters  # noqa: F401
from seed_mlx import CURSOR, OUTPUT


def line(stream, timeout=60):
    assert select.select([stream], [], [], timeout)[0], "worker timeout"
    data = stream.readline()
    assert data, "worker exited"
    return data


@pytest.mark.skipif(not os.getenv("PERMEANT_GATE_128"), reason="requires live MLX")
@pytest.mark.parametrize("cold", [False, True], ids=["warm", "process-cold"])
def test_gate(tmp_path, voters, cold):
    _, _, _, _, api, (db, _, cfg, config, _, _) = voters
    cli = Path(os.environ["EMBER_TEST_BIN_DIR"])/"permeant-cli"
    key = tmp_path/"replay.key"
    key.write_bytes(secrets.token_bytes(32))
    key.chmod(0o600)
    bridge = int(os.getenv("PERMEANT_BRIDGE", "32"))
    assert 1 <= bridge < 112
    cfg.update(agent="desk", continuous=True, service=True, replay_key_file=str(key),
               ember_tokens=128, runtime_tokens=112-bridge,
               runtime=dict(bundle=os.environ["EMBER_RUNTIME_BUNDLE"],
                            sha256=os.environ["EMBER_RUNTIME_PIN"]))
    config.write_text(json.dumps(cfg))
    archive = tmp_path/"archive.json"
    database = tmp_path/"reports.sqlite"
    archive.write_text(json.dumps(dict(cfg, database=str(database))))
    request = "sha256:"+secrets.token_hex(32)
    prefix = "/permeant/v1/desk:"+request[7:]+"/"

    def read(k):
        return api["read"](db, api["encode"](k))

    with ExitStack() as stack:
        def worker(*args):
            proc = stack.enter_context(subprocess.Popen(
                args, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                stderr=subprocess.PIPE, bufsize=0))
            stack.callback(proc.terminate)
            return proc

        def boot():
            begin = time.monotonic()
            target = worker(cli, "seed-recover", "--config", config, "--watch")
            assert b"standby ready" in line(target.stderr)
            return target, time.monotonic()-begin

        if not cold:
            target, boot_s = boot()
        sinks = [worker(cli, "seed-archive", "--config", archive) for _ in range(2)]
        source = worker(cfg["mlx_python"], "-B", cfg["mlx_script"], "publish", cfg["snapshot"])
        raw = bytearray()
        while len(raw) < 1936*4:
            assert select.select([source.stdout], [], [], 60)[0]
            chunk = source.stdout.read(1936*4-len(raw))
            assert chunk, "MLX source stopped"
            raw.extend(chunk)
        assert hashlib.sha256(raw).hexdigest() == CURSOR
        ids = struct.unpack("<1936I", raw)
        job = dict(session="checkpoint", prompt=ids[:1920], epoch=1, request=request,
                   workflow=dict(tool="archive_tokens", previous=None, updates={"step": "1"}))
        pub = worker(cli, "seed-publish", "--config", config, "--job", "-",
                     "--state-dir", tmp_path/"cuts")
        pub.stdin.write((json.dumps(job)+"\n"+"".join(f"{x}\n" for x in ids[1920:])).encode())
        for n in range(1, 17):
            event = json.loads(line(pub.stderr))
            assert event["event"] == "published" and event["tokens"] == n
        rev, policy = read(prefix+"source")
        assert rev == event["revision"] and policy["published_tokens"] == 16
        assert policy["ember_tokens"] == bridge and policy["runtime_tokens"] == 112-bridge
        assert pub.poll() is None and source.poll() is None
        start = time.monotonic()
        source.kill()
        pub.kill()
        source.wait(timeout=5)
        pub.wait(timeout=5)
        if cold:
            target, boot_s = boot()
        fence = prefix+"fences/"+rev
        while not (token := read(fence)[0]):
            if target.poll() is not None:
                pytest.fail(f"standby exited before fencing: {target.stderr.read()!r}")
            assert time.monotonic()-start < 45
            time.sleep(.02)
        fence_s = time.monotonic()-start
        timing = {}
        if os.getenv("PERMEANT_CHECKED_BUILD"):
            for name, label in [("checked_first", "checked_s"), ("bridge_done", "bridge_s"),
                                ("handoff_done", "mlx_s")]:
                while True:
                    event = json.loads(line(target.stderr))
                    if event["event"] == name:
                        timing[label] = time.monotonic()-start
                        break
        receipt = json.loads(line(target.stdout))
        receipt_s = time.monotonic()-start
        while not (ack := read("/permeant/effects/desk/"+request)[1]):
            assert time.monotonic()-start < 60
            time.sleep(.02)
        elapsed = time.monotonic()-start
        result_rev, result = read(prefix+"results/"+request)
        assert ack["revision"] == result_rev and result == receipt
        assert receipt["policy"] == policy and receipt["fence_revision"] == token
        assert receipt["epoch"] == 2 and receipt["cursor"] == 2048
        assert hashlib.sha256(struct.pack("<128I", *receipt["tokens"])).hexdigest() == OUTPUT
        assert tuple(receipt["tokens"][:16]) == ids[1920:]
        assert read("/permeant/protection/desk")[1] == dict(phase="armed", request=request)
        assert read("/permeant/outbox/desk")[0] is None
        saved, = db.post("kv/range", {"key": api["encode"](prefix+"backup")})["kvs"]
        raw = base64.b64decode(saved["value"], validate=True)
        backup = api["bridge"]["unpack_backup"](raw)
        assert saved["mod_revision"] == rev and "key" not in backup
        assert backup["records"][1]["pin"] == policy["head"]
        backup_bytes = len(raw)
        stale = db.txn([api["compare"](api["encode"](prefix+"source"), rev),
                        api["compare"](api["encode"](fence))],
                       [api["put"](api["encode"](prefix+"stale"), True)])
        assert not stale["succeeded"] and read(prefix+"stale")[0] is None
        with sqlite3.connect(database) as sql:
            assert sql.execute("SELECT jobs FROM totals").fetchall() == [(1,)]
            payload, = sql.execute("SELECT payload FROM reports").fetchall()
            assert json.loads(payload[0])["receipt"] == receipt
        assert all(s.poll() is None for s in sinks)
        print(json.dumps(dict(cold=cold, boot_s=boot_s, fence_s=fence_s,
                              ember_tokens=bridge, backup_bytes=backup_bytes,
                              base64_bytes=len(saved["value"]),
                              receipt_s=receipt_s, confirmed_s=elapsed, matched=128, **timing)),
              flush=True)
        misses = []
        if backup_bytes >= 32*1024:
            misses.append("backup >=32 KiB")
        if not cold:
            if elapsed >= 10:
                misses.append("warm acknowledgement >=10s")
            if "checked_s" in timing and timing["checked_s"] >= 5:
                misses.append("warm first valid token >=5s")
        assert not misses, misses
