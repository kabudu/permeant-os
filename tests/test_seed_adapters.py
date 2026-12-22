"""Fast adapter contract tests without inference, network access or quorum fixtures."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import os
import runpy
import sqlite3

import pytest

sink = runpy.run_path(str(Path(__file__).resolve().parents[1]/"crates/cli/src/seed_archive.py"))
request = "sha256:" + "b"*64


@pytest.mark.parametrize("tool", ["archive_tokens", "publish_json"])
def test_atomic_replay(tmp_path, tool):
    if tool == "publish_json" and os.name != "posix":
        pytest.skip("requires POSIX filesystem")
    path = tmp_path/"reports.db" if tool == "archive_tokens" else tmp_path
    apply, destination = sink["adapters"]({"adapters": {tool: str(path)}})[tool]

    def submit(payload):
        return apply(destination, "desk", request, payload)

    with ThreadPoolExecutor(4) as pool:
        assert sum(pool.map(submit, ['{"cursor":7}'] * 12)) == 1
    with pytest.raises(RuntimeError, match="conflicting"):
        submit('{"cursor":8}')
    assert not submit('{"cursor":7}')
    if tool == "archive_tokens":
        db = sqlite3.connect(path)
        try:
            assert db.execute("SELECT jobs FROM totals").fetchall() == [(1,)]
        finally:
            db.close()
    else:
        report, = tmp_path.iterdir()
        assert report.read_text() == '{"cursor":7}'
        assert report.stat().st_mode & 0o077 == 0


@pytest.mark.skipif(os.name != "posix", reason="requires POSIX filesystem")
def test_no_redirect_or_path_injection(tmp_path):
    apply = sink["publish_json"]
    with pytest.raises(RuntimeError, match="identity"):
        apply(tmp_path, "../other", request, "report")
    other = tmp_path/"other"
    other.write_text("report")
    (tmp_path/("desk-"+request[7:]+".json")).symlink_to(other)
    with pytest.raises(OSError):
        apply(tmp_path, "desk", request, "report")
    assert other.read_text() == "report"
    public = tmp_path/"public"
    public.mkdir()
    public.chmod(0o755)
    with pytest.raises(RuntimeError, match="private"):
        sink["adapters"]({"adapters":{"publish_json": public}})


@pytest.mark.parametrize("config", [
    {"adapters": {"execute": "/bin/sh"}}, {"adapters": {}},
    {"database": ":memory:"}, {"database":"db", "adapters":{"archive_tokens":"db2"}},
])
def test_invalid_routes(config):
    with pytest.raises(RuntimeError):
        sink["adapters"](config)


def test_postgres_route_requires_verified_tls(tmp_path):
    import json
    path = tmp_path/"postgres.json"
    settings = dict(host="reports.internal", dbname="reports", user="permeant_worker",
                    sslrootcert="/private/ca.crt")
    path.write_text(json.dumps(settings))
    route = {"adapters": {"postgres_report": path}}
    apply, options = sink["adapters"](route)["postgres_report"]
    assert apply is sink["postgres_report"] and options["sslmode"] == "verify-full"
    for unsafe in ({"sslmode":"disable"}, {"password":"inline"}, {"options":"-c role=admin"}):
        path.write_text(json.dumps({**settings, **unsafe}))
        with pytest.raises(RuntimeError, match="settings"):
            sink["adapters"](route)


def test_restarted_worker_pins_only_current_authorised_sink():
    target = dict(host="reports.internal", address="192.0.2.17", port=5432,
                  dbname="reports", user="worker")
    options = {k: v for k, v in target.items() if k != "address"}
    key = sink["encode"]("/permeant/sinks/desk/postgres_report")

    class Authority:
        current = None

        def post(self, method, data):
            assert method == "kv/range" and data == {"key": key}
            if not self.current:
                return {}
            return {"kvs": [dict(key=key, mod_revision="73",
                                 value=sink["bridge"]["packed"](self.current))]}

    db = Authority()
    approve = sink["approved_postgres"]
    with pytest.raises(RuntimeError, match="missing"):
        approve(db, "desk", options, [])
    db.current = target
    for host in ("former.internal", "reports.internal,former.internal"):
        with pytest.raises(RuntimeError, match="unapproved"):
            approve(db, "desk", dict(options, host=host), [])
    guards = []
    pinned = approve(db, "desk", options, guards)
    assert pinned["hostaddr"] == target["address"]
    assert pinned["target_session_attrs"] == "read-write"
    assert guards == [sink["compare"](key, "73")]
    db.current = dict(target, address="192.0.2.18")
    assert approve(db, "desk", options, [])["hostaddr"] == "192.0.2.18"
