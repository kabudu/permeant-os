"""Fail-closed checks for the one-shot PostgreSQL partition drill."""
from pathlib import Path
import runpy

import pytest

module = runpy.run_path(str(Path(__file__).resolve().parents[1]/"scripts/seed_pg_failover.py"))
cfg = dict(run="trial", role="candidate", primary="p", candidate="b")


@pytest.mark.parametrize("fault", ["missing", "wrong", "competing", "unavailable", "ok"])
def test_promotion_requires_exact_fence_and_claim(monkeypatch, fault):
    run = module["run"]
    scope = run.__globals__
    probes = iter([True, False, False, False, False])
    calls = []
    monkeypatch.setitem(scope, "reachable", lambda _: next(probes))
    monkeypatch.setitem(scope, "candidate_ready", lambda: True)
    monkeypatch.setitem(scope, "sql", lambda query: calls.append(query) or "t")
    monkeypatch.setattr(scope["time"], "sleep", lambda _: None)

    class Ledger:
        reads = 0

        def post(self, method, data):
            self.reads += 1
            if self.reads > 2 and fault in ("missing", "wrong"):
                raise TimeoutError("still waiting for fence")
            if self.reads == 2 and fault == "missing":
                return {}
            phase = ["armed","fenced","promoting"][self.reads-1]
            value = dict(primary="p", candidate="other" if fault=="wrong" and self.reads==2 else "b", fence="local",
                         phase=phase)
            return {"kvs":[dict(value=module["packed"](value), mod_revision=str(self.reads))]}

        def txn(self, guards, writes):
            assert guards[0]["mod_revision"] == str(self.reads)
            if self.reads == 2 and fault == "unavailable":
                raise ConnectionError("no quorum")
            return {"succeeded": self.reads != 2 or fault != "competing"}

    if fault == "ok":
        run(Ledger(), cfg)
        assert sum("pg_promote" in query for query in calls) == 1
    else:
        with pytest.raises((TimeoutError, RuntimeError, ConnectionError)):
            run(Ledger(), cfg)
        assert not calls


@pytest.mark.parametrize("failure", ["reachable", "missing", "session", "none"])
def test_writer_fence(monkeypatch, failure):
    isolate = module["isolate_writer"]
    host = "10.0.0.7"
    def command(*args):
        if args[0] == "ip":
            return "" if failure == "missing" else "prohibit "+host
        if args[0] == "ss" and failure == "session":
            return "open connection"
        return ""
    monkeypatch.setitem(isolate.__globals__, "command", command)
    monkeypatch.setitem(isolate.__globals__, "reachable", lambda _: failure == "reachable")
    if failure == "none":
        isolate(host)
    else:
        with pytest.raises(RuntimeError):
            isolate(host)
