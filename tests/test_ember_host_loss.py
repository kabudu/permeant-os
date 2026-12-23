"""Exercise survivor-owned fencing and restart without AWS or model weights."""
import json
import sqlite3
import sys
import time
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ember_host_loss as drill


def test_restart_recovers_only_once(tmp_path, monkeypatch):
    path = tmp_path / "gateway"
    old = dict(epoch=1, grant="source", request="task", head="pin", total_cents=2200)
    envelope = dict(cents=[1500, 225, 475], pair=dict(records=[dict(wire=[1]), dict(wire=[2])]))
    with sqlite3.connect(path) as db:
        db.execute("CREATE TABLE authority(epoch, grant_id, request, head, expires)")
        db.execute("CREATE TABLE reports(request TEXT PRIMARY KEY, total_cents INTEGER)")
        db.execute("CREATE TABLE checkpoint(envelope, delayed)")
        db.execute("INSERT INTO authority VALUES (1,'source','task','pin',?)", (time.time()+60,))
        db.execute("INSERT INTO checkpoint VALUES (?,?)", (json.dumps(envelope), json.dumps(old)))
    db.close()
    real = drill.call

    def invoke(cmd, data, *, reject=False):
        if cmd[0] != "fixture":
            return real(cmd, data, reject=reject)
        if reject:
            assert data["cents"] != envelope["cents"]
            return
        return dict(epoch=2, request="task", head="pin", total_cents=sum(data["cents"]))

    monkeypatch.setattr(drill, "call", invoke)
    assert drill.recover(path, "fixture")["outcome"] == "written"
    assert drill.recover(path, "fixture")["outcome"] == "duplicate"
    with sqlite3.connect(path) as db:
        assert db.execute("SELECT * FROM reports").fetchall() == [("task", 2200)]
        db.execute("UPDATE authority SET expires=0")
    db.close()
    with pytest.raises(RuntimeError, match="invalid authority"):
        drill.recover(path, "fixture")
