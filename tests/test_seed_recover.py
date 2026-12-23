"""Opt-in: real local three-voter mTLS, PAS1, Ember and MLX, no network downloads."""
import base64
import hashlib
import json
import os
import runpy
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import secrets
import struct
import subprocess
import sys
import time

import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
from seed_ha_controller import certificates
from seed_quorum import encode, port
from seed_mlx import FILES

REQUIRED = ("EMBER_TEST_BIN_DIR", "MLX_SNAPSHOT")
pytestmark = pytest.mark.skipif(not all(os.getenv(k) for k in REQUIRED),
                                reason="requires native CLI and pinned model")


def digest(data):
    return "sha256:" + hashlib.sha256(data).hexdigest()


def pair_for(binary):
    key, signing = (list(secrets.token_bytes(32)) for _ in range(2))
    issued = int(time.time())-1
    profile = "permeant-ember/v1/qwen2.5-0.5b-instruct/bf16-f32-v1/greedy/2048/sha256:"
    boundary = dict(agent="editor", session="draft", generation=1, epoch=3,
                    issued=issued, expires=issued+300, predecessor=None,
                    profile=digest((profile+FILES["model.safetensors"]).encode()),
                    policy=digest(b"policy"), memory=digest(b"memory"),
                    witness=digest(b"witness"), objective="write", cursor=1,
                    operation="continue", request=digest(secrets.token_bytes(16)),
                    input_count=2, evaluated_count=2)
    records = []
    for ids in ([3889, 2660], [3889, 2660, 517]):
        request = dict(action="Seal", seed=dict(tokens=ids, boundary=boundary),
                       key=key, signing=signing)
        packet = json.loads(subprocess.check_output([binary], input=json.dumps(request).encode()))
        records.append(dict(pin=packet["digest"], wire=packet["wire"], expected=boundary.copy(),
                            tokens_sha256=digest(struct.pack(f"<{len(ids)}I", *ids))))
        boundary.update(generation=2, predecessor=packet["digest"])
    return dict(records=records, key=key, signer=packet["signer"], fenced_epoch=4)


@pytest.fixture
def voters(tmp_path):
    if not os.getenv("EMBER_TEST_BIN_DIR"):
        pytest.skip("set EMBER_TEST_BIN_DIR to an Ember-enabled build")
    root = tmp_path.resolve()
    cli = Path(os.environ["EMBER_TEST_BIN_DIR"]).resolve()/"permeant-cli"
    ports = [port() for _ in range(6)]
    assert len(set(ports)) == 6
    addresses = ["127.0.0.1"]*3
    certificates(root, addresses)
    endpoints = [f"127.0.0.1:{p}" for p in ports]
    cluster = "native:"+secrets.token_hex(16)
    worker = runpy.run_path(str(ROOT/"crates/cli/src/seed_archive.py"))
    settings = dict(agent="editor", cluster=cluster, tls=str(root/"0"), endpoints=endpoints[3:],
                    snapshot=os.getenv("MLX_SNAPSHOT", ""), mlx_python=os.getenv("MLX_PYTHON", "/missing"),
                    mlx_script=str(ROOT/"scripts/seed_mlx.py"), ember_tokens=1, runtime_tokens=2)
    processes = {}
    clients = [worker["Ledger"](dict(settings, peers=[["127.0.0.1", p]])) for p in ports[3:]]

    def start(i, init=False):
        path = root/f"voter{i}.json"
        path.write_text(json.dumps(dict(cluster=cluster, id=i+1, peers=endpoints[:3],
                                        endpoints=endpoints[3:], tls=str(root/str(i)),
                                        database=str(root/f"voter{i}.db"))))
        args = [cli, "voter", "--config", path]
        processes[i] = subprocess.Popen(args+(["--init"] if init else []), env={"PATH":"/missing"})

    def stop(i):
        p = processes.pop(i)
        p.kill()
        p.wait(timeout=5)

    def leader():
        deadline = time.monotonic()+20
        while time.monotonic() < deadline:
            for i, p in processes.items():
                assert p.poll() is None, (i, p.returncode)
                try:
                    clients[i].post("cluster/member/list", {})
                    return i
                except RuntimeError:
                    pass
            time.sleep(.1)
        pytest.fail("no usable majority")

    try:
        for i in (2, 1, 0):
            start(i, True)
        leader()
        config = root/"service.json"
        config.write_text(json.dumps(settings))
        node = worker["Ledger"](dict(settings, peers=[["127.0.0.1", p] for p in ports[3:]]))
        yield clients, start, stop, leader, worker, (node, list(processes.values()), settings, config, ports, root/"0")
    finally:
        for i in list(processes):
            stop(i)


@pytest.fixture
def quorum(voters):
    return voters[-1]


def refused(proc):
    assert proc.returncode and not proc.stdout, proc.stderr


def test_packaged_effect_latency(tmp_path, quorum):
    """Warm service, killed publisher, real SQLite commit and lost acknowledgement."""
    import select
    import sqlite3

    _, _, settings, config, ports, _ = quorum
    fixture = json.loads((ROOT/"tests/seed-effects-fixture.json").read_text())
    reference = fixture["reference"]
    key = tmp_path/"replay.key"
    key.write_bytes(secrets.token_bytes(32))
    key.chmod(0o600)
    settings.update(agent="desk", continuous=True, service=True, replay_key_file=str(key),
                    ember_tokens=len(reference), runtime_tokens=0)
    settings.pop("mlx_python")
    settings.pop("mlx_script")
    isolated = {"PATH": "/nonexistent"}
    config.write_text(json.dumps(settings))
    cli = Path(os.environ["EMBER_TEST_BIN_DIR"]).resolve()/"permeant-cli"
    sink = runpy.run_path(str(ROOT/"crates/cli/src/seed_archive.py"))
    auth = dict(settings, peers=[["127.0.0.1", p] for p in ports[3:]])
    ledger = sink["Ledger"](auth)
    database = tmp_path/"reports.sqlite"
    archive_config = tmp_path/"archive.json"
    archive_config.write_text(json.dumps(dict(settings, database=str(database))))
    worker = [cli, "seed-archive", "--config", archive_config]
    def dispatch(flag):
        return json.loads(subprocess.check_output([*worker, flag], env=isolated, timeout=15))
    assert dispatch("--check") == {"ready": True}
    assert not database.exists()

    class LostAck:
        post = ledger.post

        def txn(self, *_):
            raise ConnectionError("after SQLite commit")

    previous = None
    with subprocess.Popen([cli, "seed-recover", "--config", config, "--watch"],
                          env=isolated,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0) as standby:
        try:
            assert select.select([standby.stderr], [], [], 30)[0]
            assert b"standby ready" in standby.stderr.readline()
            for index in range(1, 7):
                request = digest(f"packaged-{index}".encode())
                job = dict(fixture["job"], request=request, workflow=dict(
                    tool="archive_tokens", previous=previous, updates={"step": str(index)}))
                prefix = "/permeant/v1/desk:"+request[7:]+"/"
                with subprocess.Popen([cli, "seed-publish", "--config", config, "--job", "-",
                                       "--state-dir", tmp_path/f"job-{index}"],
                                      env=isolated,
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                      stderr=subprocess.PIPE, bufsize=0) as publisher:
                    try:
                        publisher.stdin.write((json.dumps(job)+"\n"+"".join(
                            f"{token}\n" for token in reference[:8])).encode())
                        for n in range(1, 9):
                            assert select.select([publisher.stderr], [], [], 30)[0]
                            event = json.loads(publisher.stderr.readline())
                            assert event["event"] == "published" and event["tokens"] == n
                        rev, policy = sink["read"](ledger, sink["encode"](prefix+"source"))
                        assert rev == event["revision"]
                        start = time.monotonic()
                    finally:
                        publisher.kill()
                assert select.select([standby.stdout], [], [], 35)[0]
                receipt = json.loads(standby.stdout.readline())
                verified = time.monotonic()-start
                assert receipt["tokens"] == reference and receipt["policy"] == policy
                fence = receipt["fence_revision"]
                assert int(fence) > int(rev)
                assert sink["read"](ledger, sink["encode"](prefix+"fences/"+rev))[0] == fence
                # Sixth job only: the independent test sink commits but
                # its acknowledgement never reaches the native quorum.
                if index == 6:
                    with pytest.raises(ConnectionError, match="SQLite"):
                        sink["deliver"](LostAck(), "desk", database)
                workers = [subprocess.Popen([*worker, "--once"], stdout=subprocess.PIPE,
                                            env=isolated) for _ in range(2)]
                replies = [json.loads(proc.communicate(timeout=15)[0]) for proc in workers]
                elapsed = time.monotonic()-start
                assert all(proc.returncode == 0 for proc in workers)
                assert sum(r.get("inserted",False) for r in replies) == (index != 6)
                assert dispatch("--once") == {"event": "idle"}
                with sqlite3.connect(database) as db:
                    assert db.execute("SELECT count(*) FROM reports").fetchone() == (index,)
                    assert db.execute("SELECT jobs FROM totals").fetchall() == [(index,)]
                    payload, = db.execute("SELECT payload FROM reports WHERE request=?", (request,)).fetchone()
                    assert json.loads(payload)["receipt"] == receipt
                stale = dict(receipt, tokens=[0]*len(reference))
                with pytest.raises(RuntimeError):
                    sink["bridge"]["run"](dict(auth, service="desk", policy=policy,
                        publish=rev, expires=int(time.time())+60, complete=stale))
                rows = ledger.post("kv/range", {"key":sink["encode"](prefix+"results/"+request)})["kvs"]
                assert len(rows) == 1 and int(rows[0]["version"]) == 1
                assert json.loads(base64.b64decode(rows[0]["value"])) == receipt
                print(json.dumps(dict(round=index, receipt_s=verified, lost_ack=index==6,
                                      confirmed_s=elapsed, matched=len(reference))), flush=True)
                previous = request
        finally:
            standby.terminate()


@pytest.mark.skipif(not os.getenv("MLX_PYTHON"), reason="requires MLX interpreter")
def test_live_recovery(tmp_path, quorum):
    node, processes, settings, config, _, _ = quorum
    binaries = Path(os.environ["EMBER_TEST_BIN_DIR"]).resolve()
    pair = pair_for(binaries / "examples/seed_codec")
    head = pair["records"][1]
    request = head["expected"]["request"]
    policy = dict(agent="editor", head=head["pin"], signer=digest(bytes(pair["signer"])),
                  epoch=3, request=request, ember_tokens=1, runtime_tokens=2)
    prefix = b"/permeant/v1/editor/"
    def run(data=pair, check_only=False):
        args = [binaries/"permeant-cli", "seed-recover", "--config", config]
        if check_only:
            args.append("--check")
        return subprocess.run(args,
                              input=json.dumps(data).encode(), capture_output=True, timeout=90)

    refused(run())
    source = encode(prefix+b"source")
    approved = node.txn([dict(key=source, target="VERSION", result="EQUAL", version="0")],
                        [{"request_put": {"key": source, "value": encode(json.dumps(policy).encode())}}])
    assert approved["succeeded"]
    revision = approved["header"]["revision"]
    refused(run(dict(pair, fenced_epoch=99)))
    result = encode(prefix+b"results/"+request.encode())
    fence = encode(prefix+f"fences/{revision}".encode())
    preview = run(check_only=True)
    assert preview.returncode == 0 and b"No ownership" in preview.stdout, preview.stderr
    assert node.post("kv/range", {"key": source})["kvs"][0]["mod_revision"] == revision
    assert not node.post("kv/range", {"key":encode(prefix+b"owner")}).get("kvs")
    assert not node.post("kv/range", {"key": fence}).get("kvs")
    with ThreadPoolExecutor(1) as pool:
        first = pool.submit(run)
        deadline = time.monotonic()+10
        while time.monotonic() < deadline:
            owners = node.post("kv/range", {"key":encode(prefix+b"owner")}).get("kvs")
            if owners:
                break
            time.sleep(.02)
        assert owners and not first.done()
        owner = owners[0]
        assert node.txn([dict(key=owner["key"], target="MOD", result="EQUAL",
                              mod_revision=owner["mod_revision"])],
                        [{"request_delete_range": {"key": owner["key"]}}])["succeeded"]
        stale = node.post("kv/txn", {
            "compare":[{"key":fence,"target":"VERSION","result":"EQUAL","version":"0"}],
            "success":[{"request_put":{"key":result,"value":encode(b'"stale"')}}]})
        assert not stale.get("succeeded")
        recovered = run()
        displaced = first.result()
        refused(displaced)
        assert b"commit unconfirmed" in displaced.stderr
    assert recovered.returncode == 0, recovered.stderr
    receipt = json.loads(recovered.stdout)
    assert receipt["tokens"] == [11, 264, 2813]
    assert receipt["epoch"] == 4 and receipt["cursor"] == 6
    assert int(receipt["fence_revision"]) > int(owners[0]["mod_revision"])

    def check():
        return node.post("kv/range", {"key":result})["kvs"]

    before = check()
    assert len(before) == 1
    retry = run()
    assert retry.returncode == 0 and retry.stdout == recovered.stdout
    assert check() == before
    # Trusted publisher independently verifies the real greedy stream.
    settings.update(continuous=True, ember_tokens=3, runtime_tokens=0)
    for agent, stream, recovered_by in [
            ("clean", b"11\n264\n2813\n", "source_revision"),
            ("stalled", b"11\n", "fence_revision"),
            ("interrupted", b"11\n264\n", "fence_revision"),
            ("diverged", b"11\n0\n", "fence_revision")]:
        config.write_text(json.dumps(dict(settings, agent=agent)))
        job = tmp_path / "job.json"
        job.write_text(json.dumps(dict(session=agent, request=request, epoch=3,
                                       prompt=[3889, 2660, 517])))
        state = tmp_path / agent
        cmd = [binaries/"permeant-cli", "seed-publish", "--config", config,
               "--job", job, "--state-dir", state, "--recover-on-loss"]
        if agent == "stalled":
            # Leave the source pipe open but silent after one token.
            with subprocess.Popen(cmd + ["--idle-seconds", "1"], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
                child.stdin.write(stream)
                child.stdin.flush()
                try:
                    code = child.wait(timeout=30)
                finally:
                    if child.poll() is None:
                        child.kill()
                pub = subprocess.CompletedProcess(cmd, code, child.stdout.read(), child.stderr.read())
        else:
            pub = subprocess.run(cmd, input=stream, capture_output=True, timeout=90)
        assert pub.returncode == 0, pub.stderr
        receipt = json.loads(pub.stdout)
        assert recovered_by in receipt and receipt["tokens"] == [11, 264, 2813]
        assert receipt["policy"]["published_tokens"] == (1 if agent in ("diverged","stalled") else 2)
        assert len(list(state.glob("*.json"))) == receipt["policy"]["published_tokens"]
        if agent in ("clean", "interrupted"):
            approved = state / (receipt["policy"]["head"] + ".json")
            assert json.loads(run(json.loads(approved.read_text())).stdout) == receipt
            stale = next(path for path in state.glob("*.json") if path != approved)
            refused(run(json.loads(stale.read_text())))
    key = tmp_path / "replay.key"
    key.write_bytes(secrets.token_bytes(32))
    key.chmod(0o600)
    config.write_text(json.dumps(dict(settings, agent="independent", replay_key_file=str(key))))
    watch = [binaries/"permeant-cli", "seed-recover", "--config", config, "--watch"]
    state = tmp_path / "independent"
    pub = [binaries/"permeant-cli", "seed-publish", "--config", config,
           "--job", job, "--state-dir", state]

    def rows(name):
        return node.post("kv/range", {"key":encode(("/permeant/v1/independent/"+name).encode())}).get("kvs", [])

    with subprocess.Popen(watch, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as standby:
        try:
            with subprocess.Popen(pub, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as writer:
                try:
                    writer.stdin.write(b"11\n264\n")
                    writer.stdin.flush()
                    deadline = time.monotonic()+20
                    while time.monotonic() < deadline:
                        backup = rows("backup")
                        if backup and int(backup[0]["version"]) == 2:
                            break
                        time.sleep(.05)
                    assert int(backup[0]["version"]) == 2
                    bridge = runpy.run_path(str(ROOT/"crates/cli/src/recovery_ledger.py"))
                    saved = bridge["unpack_backup"](base64.b64decode(backup[0]["value"], validate=True))
                    assert "key" not in saved
                    approved = state / (saved["records"][1]["pin"]+".json")
                    refused(run(json.loads(approved.read_text())))
                    assert rows("publishing") and not rows("owner") and standby.poll() is None
                finally:
                    writer.kill()
            output, err = standby.communicate(timeout=40)
            assert standby.returncode == 0, err
        finally:
            if standby.poll() is None:
                standby.kill()
    assert json.loads(output)["tokens"] == [11, 264, 2813]
    assert subprocess.check_output(watch, timeout=10) == output
    assert int(rows("results/"+request)[0]["version"]) == 1
    config.write_text(json.dumps(dict(settings, agent="editor", continuous=False,
                                     ember_tokens=1, runtime_tokens=2)))
    for proc in processes[1:]:
        proc.kill()
        proc.wait(timeout=5)
    refused(run())


@pytest.mark.skipif(not os.getenv("EMBER_RUNTIME_BUNDLE") or not os.getenv("EMBER_RUNTIME_PIN"),
                    reason="requires operator-approved MLX bundle and independent pin")
def test_service_handoff(tmp_path, quorum):
    import select
    node, _, settings, config, _, _ = quorum
    cli = Path(os.environ["EMBER_TEST_BIN_DIR"]).resolve()/"permeant-cli"
    key = tmp_path/"replay.key"
    key.write_bytes(secrets.token_bytes(32))
    key.chmod(0o600)
    settings.update(agent="bridge", service=True, continuous=True, replay_key_file=str(key),
                    ember_tokens=3, runtime_tokens=1,
                    runtime=dict(bundle=os.environ["EMBER_RUNTIME_BUNDLE"],
                                 sha256=os.environ["EMBER_RUNTIME_PIN"]))
    config.write_text(json.dumps(settings))
    stage = tmp_path/"private"
    stage.mkdir(mode=0o700)
    started = time.monotonic()
    with subprocess.Popen([cli, "seed-recover", "--config", config, "--watch"],
                          env=dict(os.environ, TMPDIR=str(stage)),
                          stderr=subprocess.PIPE, stdout=subprocess.PIPE) as standby:
        try:
            assert select.select([standby.stderr], [], [], 65)[0]
            assert b"standby ready" in standby.stderr.readline()
            print("standby ready s", time.monotonic()-started)
            runtime, = stage.iterdir()
            initial = runtime.stat().st_ino
            for index in (1, 2):
                request = digest(f"handoff-{index}".encode())
                job = dict(session="bridge", request=request, epoch=3, prompt=[3889, 2660, 517])
                refused(subprocess.run([cli, "seed-publish", "--config", config, "--job", "-",
                                        "--state-dir", tmp_path/f"cuts-{index}"],
                                       input=json.dumps(job).encode()+b"\n11\n",
                                       capture_output=True, timeout=35))
                lost = time.monotonic()
                assert select.select([standby.stdout], [], [], 65)[0]
                receipt = json.loads(standby.stdout.readline())
                print("publisher exit observed to receipt s", time.monotonic()-lost)
                assert receipt["tokens"] == [11, 264, 2813] and receipt["cursor"] == 6
                assert receipt["policy"]["runtime_tokens"] == receipt["policy"]["ember_tokens"] == 1
                assert receipt["fence_revision"] and standby.poll() is None
                assert runtime.stat().st_ino == initial
                cycle = node.post("kv/range", {"key": encode(b"/permeant/protection/bridge")})
                assert json.loads(base64.b64decode(cycle["kvs"][0]["value"])) == dict(
                    phase="armed", request=request)
        finally:
            standby.terminate()
    assert not list(stage.iterdir())


def test_service_rearm(tmp_path, quorum):
    node, _, settings, config, ports, tls = quorum
    cluster = settings["cluster"]
    binaries = Path(os.environ["EMBER_TEST_BIN_DIR"]).resolve()
    settings.update(continuous=True, ember_tokens=3, runtime_tokens=0)
    key = tmp_path/"replay.key"
    key.write_bytes(secrets.token_bytes(32))
    key.chmod(0o600)
    watch = [binaries/"permeant-cli", "seed-recover", "--config", config, "--watch"]
    pub = [binaries/"permeant-cli", "seed-publish", "--config", config, "--job"]
    config.write_text(json.dumps(dict(settings, agent="desk", replay_key_file=str(key),
                                      service=True)))
    slot = encode(b"/permeant/services/desk")

    import sqlite3
    sink = runpy.run_path(str(ROOT/"crates/cli/src/seed_archive.py"))
    database = tmp_path/"reports.sqlite"

    def submit(index, stream):
        header = dict(session="desk", request=digest(str(index).encode()), epoch=3,
                      prompt=[3889, 2660, 517])
        prior = {1:0, 2:0, 3:1, 5:3, 7:5, 9:7}.get(index)
        header["workflow"] = dict(tool="publish_json" if index in (5, 6) else "archive_tokens",
                                  updates={str(index):"done"},
                                  previous=digest(str(prior).encode()) if prior is not None else None)
        return subprocess.run([*pub, "-", "--state-dir", tmp_path/f"job-{index}"],
                              input=json.dumps(header).encode()+b"\n"+stream,
                              capture_output=True, timeout=35)

    denied = submit(6, b"11\n264\n2813\n")
    refused(denied)
    assert b"workflow tool not enabled" in denied.stderr
    clean = submit(0, b"11\n264\n2813\n")
    assert clean.returncode == 0, clean.stderr
    assert not node.post("kv/range", {"key":slot}).get("kvs")
    ledger = sink["Ledger"](dict(settings, peers=[["127.0.0.1",p] for p in ports[3:]]))
    deliver = sink["deliver"]
    class LostAck:
        post = ledger.post

        def txn(self, *_):
            raise ConnectionError("lost after SQL commit")
    with pytest.raises(ConnectionError):
        deliver(LostAck(), "desk", database)
    assert not deliver(ledger, "desk", database)["inserted"]
    assert deliver(ledger, "desk", database) is None
    with pytest.raises(RuntimeError, match="conflicting"):
        sink["archive"](database, "desk", digest(b"0"), "different")
    refused(submit(4, b"11\n264\n2813\n"))
    refused(submit(1, b"11\n264\n"))
    refused(submit(2, b"11\n264\n2813\n"))
    # Crash after claiming a checkpoint. The fresh daemon must not act
    # until the abandoned lease expires, then reclaim without clearing fences.
    bridge = sink["bridge"]
    cycle = bridge["protection"]("desk")
    prefix = "/permeant/v1/desk:"+digest(b"1")[7:]+"/"
    def entry(name):
        return sink["read"](ledger, bridge["encode"](prefix+name))

    deadline = time.monotonic()+8
    while entry("publishing")[0]:
        assert time.monotonic() < deadline
        time.sleep(.1)
    revision, policy = entry("source")
    claim = dict(cluster=cluster, peers=ledger.peers, tls=str(tls), service="desk",
                 policy=policy, expires=int(time.time())+11, check=False, observed=revision)
    abandoned = bridge["run"](claim)["grant"]
    assert sink["read"](ledger, cycle)[0] == abandoned["revision"]
    poll = dict(claim, watch=True, policy={"agent": "desk", "request": ""})
    assert bridge["run"](poll) == {"waiting": True}
    config.write_text(json.dumps(dict(settings, agent="desk", replay_key_file=str(key),
                                      service=True, allowed_tools=["archive_tokens","publish_json"])))
    reports = tmp_path/"reports"
    reports.mkdir(mode=0o700)
    routes = sink["adapters"]({"adapters":{"archive_tokens":database,"publish_json":reports}})
    with subprocess.Popen(watch, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as daemon:
        try:
            for index in (1, 3, 5):
                if index != 1:
                    refused(submit(index, b"11\n"))
                deadline = time.monotonic()+35
                while node.post("kv/range", {"key":slot}).get("kvs"):
                    assert daemon.poll() is None and time.monotonic() < deadline
                    time.sleep(.1)
                import select
                assert select.select([daemon.stdout], [], [], 5)[0]
                saved = json.loads(daemon.stdout.readline())
                assert saved["policy"]["request"] == digest(str(index).encode())
                assert saved["tokens"] == [11,264,2813] and saved["fence_revision"]
                assert sink["read"](ledger, cycle)[1] == dict(
                    phase="pending", request=saved["policy"]["request"])
                if index == 1:
                    assert int(saved["fence_revision"]) > int(abandoned["revision"])
                    stale = dict(saved, fence_revision=abandoned["revision"])
                    with pytest.raises(RuntimeError):
                        bridge["run"](dict(claim, expires=int(time.time())+60,
                                           grant=abandoned, receipt=stale))
                    with pytest.raises(RuntimeError):
                        bridge["run"](dict(claim, expires=int(time.time())+60,
                                           publish=revision, backup={}, complete=stale))
                    assert entry("results/"+digest(b"1"))[1] == saved
                if index == 5:
                    with pytest.raises(RuntimeError, match="not enabled"):
                        deliver(ledger, "desk", database)
                    assert not list(reports.iterdir())
                    with pytest.raises(ConnectionError):
                        deliver(LostAck(), "desk", routes)
                    event = deliver(ledger, "desk", routes)
                    assert event["tool"] == "publish_json" and not event["inserted"]
                    report, = reports.iterdir()
                    data = json.loads(report.read_bytes())
                    assert data["receipt"] == saved
                    assert data["state"]["memory"] == {str(i):"done" for i in (0,1,3,5)}
                    assert deliver(ledger, "desk", routes) is None
                elif index == 1:
                    with pytest.raises(ConnectionError):
                        deliver(LostAck(), "desk", routes)
                    assert sink["read"](ledger, cycle)[1]["phase"] == "pending"
                    # Fresh worker with no in-memory authority or delivery cache.
                    worker = ROOT/"crates/cli/src/seed_archive.py"
                    archive_config = tmp_path/"archive.json"
                    archive_config.write_text(json.dumps(dict(settings, agent="desk",
                                                               database=str(database))))
                    with subprocess.Popen([sys.executable, "-u", worker, archive_config],
                                          stdout=subprocess.PIPE) as restart:
                        try:
                            assert select.select([restart.stdout], [], [], 5)[0]
                            assert not json.loads(restart.stdout.readline())["inserted"]
                        finally:
                            restart.terminate()
                else:
                    assert deliver(ledger, "desk", routes)["inserted"]
                assert sink["read"](ledger, cycle)[1] == dict(
                    phase="armed", request=saved["policy"]["request"])
                assert daemon.poll() is None
            # Two more interruptions with both services continuously live.
            # The application only sends jobs; no claims, acks or resets.
            with subprocess.Popen([sys.executable, "-u", worker, archive_config],
                                  stdout=subprocess.PIPE) as active:
                try:
                    for index in (7, 9):
                        refused(submit(index, b"11\n"))
                        assert select.select([active.stdout], [], [], 35)[0]
                        assert json.loads(active.stdout.readline())["inserted"]
                        assert select.select([daemon.stdout], [], [], 5)[0]
                        receipt = json.loads(daemon.stdout.readline())
                        assert receipt["tokens"] == [11, 264, 2813]
                        assert receipt["policy"]["request"] == digest(str(index).encode())
                        assert int(receipt["fence_revision"]) > int(saved["fence_revision"])
                        saved = receipt
                        assert sink["read"](ledger, cycle)[1] == dict(
                            phase="armed", request=receipt["policy"]["request"])
                        assert active.poll() is daemon.poll() is None
                finally:
                    active.terminate()
        finally:
            daemon.terminate()
    db = sqlite3.connect(database)
    try:
        assert db.execute("SELECT jobs FROM totals").fetchall() == [(5,)]
        assert db.execute("SELECT count(*) FROM reports").fetchone() == (5,)
        payload = db.execute("SELECT payload FROM reports WHERE request=?", (digest(b"3"),)).fetchone()
        assert json.loads(payload[0])["state"]["memory"] == {"0":"done","1":"done","3":"done"}
    finally:
        db.close()
