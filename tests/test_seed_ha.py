import json
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import seed_ha as ha
from seed_quorum import Unavailable, Voter


@pytest.mark.parametrize("has_leader,decision,error", [
    (1, True, "leaderless"), (0, True, "commit decision"),
    (0, False, "commit decision"), (0, "refused", "unexpected probe")])
def test_minority_must_be_reachable_but_unable_to_decide(has_leader, decision, error):
    class Node:
        def post(self, *args):
            return {"leader": has_leader}

        def commit(self, *args, **kwargs):
            if decision == "refused":
                raise Unavailable("connection refused")
            return decision

    with pytest.raises(ValueError, match=error):
        ha.minority_probe(Node(), 2, b"image")


def test_remote_voter_rejects_plaintext():
    with pytest.raises(ValueError, match="TLS"):
        Voter(2379, b"key", host="192.0.2.1")


def test_audit_refuses_changed_state(monkeypatch, tmp_path):
    monkeypatch.chdir(tmp_path)
    (tmp_path/"result.json").write_text(json.dumps(dict(ledger_sha256="wrong")))
    class Node:
        def read(self):
            return 1, b"changed"
    monkeypatch.setattr(ha, "elect", lambda _: Node())
    with pytest.raises(ValueError, match="changed"):
        ha.after_loss([])
