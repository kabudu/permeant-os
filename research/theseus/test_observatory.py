"""Integration checks with fresh stores and synthetic coded data only."""

import fcntl
import json
from pathlib import Path
import sqlite3
import subprocess
import sys
import tempfile
import unittest

from observatory import Observatory


class TestObservatory(unittest.TestCase):
    scope = dict(model=1, policy=2, context=3, options=[1, 2])

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.store = Path(temp.name) / "agent"
        self.obs = Observatory(BINARY, self.store)
        self.db = self.store / "observatory.sqlite3"

    def cli(self, cmd, *extra, payload=None, reject=False):
        result = subprocess.run(
            [BINARY, cmd, self.store, *extra], input=payload, text=True,
            capture_output=True, timeout=5, check=False,
        )
        if reject:
            self.assertNotEqual(result.returncode, 0)
            self.assertNotIn("sensitive-example", result.stderr + result.stdout)
            return
        self.assertEqual(result.returncode, 0, result.stderr)
        return json.loads(result.stdout)

    def start(self):
        self.cli("init")
        self.cli("enable")

    def test_consent(self):
        self.assertFalse(self.cli("status")["initialized"])
        with self.assertRaises(RuntimeError):
            self.obs.decision(self.scope, 1)
        self.assertFalse(self.store.exists())
        self.assertFalse(self.cli("init")["enabled"])
        self.cli("init", reject=True)
        with self.assertRaises(RuntimeError):
            self.obs.decision(self.scope, 1)
        self.cli("enable")
        self.cli("purge", "--confirm", reject=True)
        self.obs.decision(self.scope, 1)
        self.cli("pause")
        with self.assertRaises(RuntimeError):
            self.obs.decision(self.scope, 2)
        self.cli("purge", reject=True)
        sentinel = self.store / "unrelated"
        sentinel.touch()
        self.cli("purge", "--confirm")
        self.assertEqual(list(self.store.iterdir()), [sentinel])
        self.assertFalse(self.cli("status")["initialized"])

    def test_delayed_feedback(self):
        self.start()
        o = self.obs
        first = o.decision(self.scope, 1)
        o.decision(self.scope, 1, event_id=first)
        with self.assertRaises(RuntimeError):
            o.decision(self.scope, 2, event_id=first)
        changed = o.correction(first, 2, actor="human")
        with self.assertRaises(RuntimeError):
            o.correction(first, 2, actor="agent")
        o.outcome(changed, "success", actor="tool")
        o.outcome(first, "failure", actor="tool")
        with self.assertRaises(RuntimeError):
            o.outcome(first, "success", actor="agent")
        o.gap(2)
        o.preference(self.scope, 2, actor="human")
        o.preference(self.scope, 1, actor="human")
        report = self.cli("report")
        self.assertEqual(report["seq"], 9)
        self.assertEqual([x["choice"] for x in report["preferences"]], [2, 1])
        self.assertEqual(report["preferences"][1]["previous"], 2)
        self.assertEqual(report["markers"][-1]["missed"], 2)
        counts = report["windows"][0]["counts"]
        self.assertEqual(counts["original"], {"1": 1})
        self.assertEqual(counts["corrections"], {"human": {"2": 1}})
        self.assertEqual(counts["outcomes"], {"1": {"failure": 1}, "2": {"success": 1}})
        self.assertEqual([r.get("parent") for r in report["activity"]], [None, 3, 4, 3])
        for token in (o.session, first, changed):
            self.assertNotIn(token, json.dumps(report))
            self.assertNotIn(token.encode(), self.db.read_bytes())

    def test_strict_input(self):
        self.start()
        for bad in ["x"*4097, '{"kind":"enable"}', '{"kind":"sensitive-example"}',
                    json.dumps(dict(kind="decision", id=self.obs.new_id(), session=self.obs.session,
                                    scope=self.scope, choice=1, prompt="sensitive-example"))]:
            self.cli("record", payload=bad, reject=True)
        for options in [[1], [1, 1], [2, 1], [2, 3]]:
            with self.assertRaises(RuntimeError):
                self.obs.decision(dict(self.scope, options=options), 1)
        self.assertEqual(self.cli("status")["seq"], 2)

    def test_lock_and_authentication(self):
        self.start()
        self.assertEqual(self.store.stat().st_mode & 0o777, 0o700)
        key = self.store / "observatory.key"
        for p in (key, self.db):
            self.assertEqual(p.stat().st_mode & 0o777, 0o600)
        with key.open("rb") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            self.cli("pause", reject=True)
        self.obs.decision(self.scope, 1)
        self.db.chmod(0o644)
        self.cli("report", reject=True)
        self.db.chmod(0o600)
        db = sqlite3.connect(self.db)
        try:
            db.execute("UPDATE events SET data=zeroblob(45) WHERE seq=3")
            db.commit()
        finally:
            db.close()
        self.cli("report", reject=True)

    def test_separate_contexts(self):
        self.start()
        self.obs.decision(self.scope, 1)
        self.obs.decision(dict(self.scope, policy=4), 2)
        self.obs.decision(dict(self.scope, options=[1, 2, 3]), 1)
        Observatory(BINARY, self.store).decision(self.scope, 2)
        report = self.cli("report")
        self.assertEqual(len(report["windows"]), 3)
        self.assertEqual(report["windows"][0]["counts"]["session_count"], 2)


if __name__ == "__main__":
    BINARY = Path(sys.argv.pop(1)).absolute()
    unittest.main()
