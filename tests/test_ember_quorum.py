import sqlite3
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ember_quorum as drill
import ember_windows as windows
import ember_queued_fault as fault_trigger
from ember_compete import fence


class Register:
    def __init__(self, image, fault):
        self.rev, self.image, self.fault = 1, image, fault

    def read(self):
        return self.rev, self.image

    def commit(self, rev, image):
        if self.fault == "race":
            return False
        if self.rev != rev:
            return False
        self.rev += 1
        self.image = image
        if self.fault == "lost" and rev == 2:
            raise drill.Unavailable()
        return True


@pytest.mark.parametrize("fault", ["none", "race", "lost"])
def test_quorum_transfer(tmp_path, monkeypatch, fault):
    path = tmp_path / "test.db"
    monkeypatch.setattr(drill.time, "time", lambda: 100)
    with sqlite3.connect(path) as db:
        db.execute("CREATE TABLE authority(epoch,grant_id,request,head,expires)")
        db.execute("CREATE TABLE reports(request TEXT PRIMARY KEY,total_cents INTEGER)")
        db.execute("INSERT INTO authority VALUES(1,'source','req','head',500)")
    db.close()
    fence(path)
    msg = dict(epoch=2, request="req", head="head", total_cents=2200)
    delayed = dict(msg, grant=drill.transaction(path, "east", "claim", msg))
    node = Register(path.read_bytes(), fault)
    args = node, *node.read(), msg, delayed, dict(msg, epoch=1, grant="source")
    with pytest.raises(RuntimeError, match="unexpired"):
        drill.transfer(*args)
    monkeypatch.setattr(drill.time, "time", lambda: 106)
    if fault == "race":
        with pytest.raises(RuntimeError, match="rotation CAS"):
            drill.transfer(*args)
        assert node.rev == 1
        return
    if fault == "lost":
        with pytest.raises(drill.Unavailable):
            drill.transfer(*args)
    else:
        drill.transfer(*args)
    with drill.staging(node.image, b"") as (_, final):
        assert drill.snapshot(final)[1] == [("req", 2200)]
    with pytest.raises(RuntimeError, match="rotation CAS"):
        drill.transfer(*args)
    assert node.rev == 3


@pytest.mark.parametrize("failure", ["leader", "restart", "none"])
def test_queued_trigger_checks_leader_and_pid(monkeypatch, failure):
    resumed = set()

    def ssh(args, timeout, text):
        host, command = args[-2:]
        assert timeout == 2 and text
        if "SIGKILL" in command:
            assert host == "authority"
        elif host == "authority":
            return "123" if failure == "leader" else "0"
        elif "MainPID" in command:
            return "789" if failure == "restart" and host in resumed else "456"
        elif "SIGCONT" in command:
            resumed.add(host)
        else:
            return "S" if host in resumed else "T"
        return ""

    monkeypatch.setattr(fault_trigger.subprocess, "check_output", ssh)
    if failure == "none":
        assert fault_trigger.release("config")["retained_pids"] == {"east": "456", "west": "456"}
    else:
        with pytest.raises(RuntimeError):
            fault_trigger.release("config")
        if failure == "leader":
            assert not resumed


@pytest.mark.parametrize("mode", ["pregrant", "inflight", "lostack"])
def test_recovery_uses_only_durable_state(tmp_path, monkeypatch, mode):
    path = tmp_path / "checkpoint.db"
    monkeypatch.setattr(drill.time, "time", lambda: 100)
    with sqlite3.connect(path) as db:
        db.execute("CREATE TABLE authority(epoch,grant_id,request,head,expires)")
        db.execute("CREATE TABLE reports(request TEXT PRIMARY KEY,total_cents INTEGER)")
        db.execute("INSERT INTO authority VALUES(1,'source','req','head',500)")
    db.close()
    fence(path)
    msg = dict(epoch=2, request="req", head="head", total_cents=2200)
    old = dict(msg, grant="source", epoch=1)
    monkeypatch.setattr(windows, "proposal", lambda path: (msg, old))
    if mode != "pregrant":
        token = drill.transaction(path, "east", "claim", msg)
        if mode == "lostack":
            assert drill.transaction(path, "east", "publish", dict(msg, grant=token)) == "written"
    node = Register(path.read_bytes(), "none")
    node.rev = 4 if mode == "lostack" else 2
    if mode == "inflight":
        monkeypatch.setattr(drill.time, "time", lambda: 106)
    before = node.read()
    windows.recover(node, mode, *before, 0)
    assert node.rev == 4
    if mode == "lostack":
        assert node.read() == before
        assert windows.recover(node, "inflight", *before, 0) == "confirmed"
        assert node.read() == before
    with drill.staging(node.image, b"") as (_, final):
        assert drill.snapshot(final)[1] == [("req", 2200)]
