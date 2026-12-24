"""Opt-in local event sink. No environment discovery, background jobs or imports of agent state."""

import json
from pathlib import Path
import secrets
import subprocess


class Observatory:
    """One instance per agent session. Only send numeric codes, never application data."""

    def __init__(self, executable, store, *, session=None):
        self.binary = Path(executable)
        self.store = Path(store)
        if not (self.binary.is_absolute() and self.store.is_absolute()):
            raise ValueError("use absolute paths")
        self.session = session or secrets.token_hex(16)

    @staticmethod
    def new_id():
        return secrets.token_hex(16)

    def _send(self, kind, event_id, **fields):
        event_id = event_id or self.new_id()
        payload = json.dumps(dict(kind=kind, id=event_id, **fields), allow_nan=False)
        if len(payload) > 4096:
            raise ValueError("event too large")
        result = subprocess.run(
            [str(self.binary), "record", str(self.store)],
            input=payload, text=True, capture_output=True, timeout=5, check=False,
        )
        if result.returncode:
            raise RuntimeError("Observatory did not confirm the event; check status and inputs")
        return event_id

    def decision(self, scope, choice, *, event_id=None):
        return self._send("decision", event_id, session=self.session, scope=scope, choice=choice)

    def correction(self, parent, choice, *, actor, event_id=None):
        return self._send("correction", event_id, parent=parent, actor=actor, choice=choice)

    def outcome(self, parent, result, *, actor, event_id=None):
        return self._send("outcome", event_id, parent=parent, actor=actor, result=result)

    def preference(self, scope, choice, *, actor, event_id=None):
        return self._send("preference", event_id, scope=scope, choice=choice, actor=actor)

    def gap(self, missed, *, event_id=None):
        return self._send("gap", event_id, missed=missed)
