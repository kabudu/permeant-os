"""Exercise the durable report sink using fresh gateway processes."""
import json
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "ember_report_drill.py"


def test_gate_survives_restart_and_concurrent_retries(tmp_path):
    path = tmp_path / "report.db"
    with sqlite3.connect(path) as db:
        db.execute("CREATE TABLE authority(epoch, grant_id, request, head, expires)")
        db.execute("CREATE TABLE reports(request TEXT PRIMARY KEY, total_cents INTEGER NOT NULL)")
        db.execute("INSERT INTO authority VALUES (2,'new','invoice','pin',?)", (time.time()+60,))
    db.close()
    record = dict(epoch=2, grant="new", request="invoice", head="pin", total_cents=2200)
    cmd = [sys.executable, "-B", str(SCRIPT), "gateway", str(path)]

    def attempt(**overrides):
        return json.loads(subprocess.check_output(cmd, timeout=5,
                          input=json.dumps(dict(record, **overrides)).encode()))

    for change in (dict(epoch=1), dict(grant="old"), dict(request="other"), dict(head="fork")):
        assert attempt(**change) == "denied"
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as first, \
         subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as second:
        for child in (first, second):
            child.stdin.write(json.dumps(record).encode())
            child.stdin.close()
        assert all(p.wait(timeout=5) == 0 for p in (first, second))
        assert sorted(json.load(p.stdout) for p in (first, second)) == ["duplicate", "written"]
    assert attempt() == "duplicate"
    with sqlite3.connect(path) as db:
        assert db.execute("SELECT * FROM reports").fetchall() == [("invoice", 2200)]
        db.execute("UPDATE authority SET expires=0")
    db.close()
    assert attempt() == "denied"
