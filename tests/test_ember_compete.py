"""Fresh processes contend for one grant, then attempt the same durable effect."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import sqlite3
import sys
import time

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from ember_compete import PEERS, fence, rpc


def test_only_one_authorised_peer_and_effect(tmp_path):
    path = tmp_path / "authority.sqlite"
    with sqlite3.connect(path) as db:
        db.execute("CREATE TABLE authority(epoch,grant_id,request,head,expires)")
        db.execute("CREATE TABLE reports(request TEXT PRIMARY KEY,total_cents INTEGER)")
        db.execute("INSERT INTO authority VALUES(1,'old','req','head',?)", (time.time()+120,))
    db.close()
    fence(path)
    with pytest.raises(RuntimeError):
        fence(path)
    msg = dict(epoch=2, request="req", head="head", total_cents=2200)
    for change in [dict(epoch=1), dict(request="fork"), dict(head="wrong"), dict(total_cents=1)]:
        assert rpc(path, "east", "claim", dict(msg, **change)) == "denied"
    with ThreadPoolExecutor(max_workers=2) as pool:
        grants = list(pool.map(lambda p: rpc(path, p, "claim", msg), PEERS))
        assert grants.count("denied") == 1
        loser = PEERS[grants.index("denied")]
        winner = next(p for p in PEERS if p != loser)
        token = grants[PEERS.index(winner)]
        assert rpc(path, winner, "claim", msg) == token
        request = dict(msg, grant=token)
        assert rpc(path, loser, "publish", request) == "denied"
        assert rpc(path, winner, "publish", dict(msg, grant="old")) == "denied"
        results = pool.map(lambda _: rpc(path, winner, "publish", request), range(2))
        assert sorted(results) == ["duplicate", "written"]
    with sqlite3.connect(path) as db:
        assert db.execute("SELECT * FROM reports").fetchall() == [("req", 2200)]
        db.execute("UPDATE authority SET expires=0")
    db.close()
    assert rpc(path, winner, "claim", msg) == "denied"
    assert rpc(path, winner, "publish", request) == "denied"


@pytest.mark.parametrize("committed", [False, True])
def test_lease_transfer_at_expiry(tmp_path, monkeypatch, committed):
    import ember_compete as election
    path = tmp_path / "authority.sqlite"
    with sqlite3.connect(path) as db:
        db.execute("CREATE TABLE authority(epoch,grant_id,request,head,expires)")
        db.execute("CREATE TABLE reports(request TEXT PRIMARY KEY,total_cents INTEGER)")
        db.execute("INSERT INTO authority VALUES(1,'old','req','head',500)")
    db.close()
    clock = 100
    monkeypatch.setattr(election.time, "time", lambda: clock)
    fence(path)
    msg = dict(epoch=2, request="req", head="head", total_cents=2200)

    def claim(peer):
        return election.transaction(path, peer, "claim", msg)

    def publish(peer, token):
        return election.transaction(path, peer, "publish", dict(msg, grant=token))

    original = claim("east")
    assert original != "denied"
    if committed:
        assert publish("east", original) == "written"
    assert election.LEASE_SECONDS == 5
    clock += 4.99
    assert claim("east") == original  # retry must not extend the lease
    assert claim("west") == "denied"
    clock = 105
    assert publish("east", original) == "denied"
    assert claim("east") == "denied"
    replacement = claim("west")
    if committed:
        assert replacement == "denied"
    else:
        assert replacement not in (original, "denied")
        assert publish("west", original) == "denied"
        assert publish("east", original) == "denied"
        assert publish("west", replacement) == "written"
        assert publish("west", replacement) == "duplicate"
    with sqlite3.connect(path) as db:
        assert db.execute("SELECT * FROM reports").fetchall() == [("req", 2200)]
    db.close()
