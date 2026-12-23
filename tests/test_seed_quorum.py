"""Run with ETCD_BIN set for the real three-member election test."""
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import sys

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import seed_quorum as quorum


@pytest.mark.parametrize("response", [{}, {"header": {}, "succeeded": "true"},
                                       {"header": {}, "succeeded": False}])
def test_only_explicit_success_grants(monkeypatch, response):
    voter = quorum.Voter(1, b"session")
    monkeypatch.setattr(voter, "post", lambda *args: response)
    if "header" not in response:
        with pytest.raises(ValueError):
            voter.commit(1, b"test")
    else:
        assert not voter.commit(1, b"test")


def test_quorum_timeout_is_not_an_authorisation(monkeypatch):
    voter = quorum.Voter(1, b"session")

    def timeout(*args):
        raise quorum.Unavailable()

    monkeypatch.setattr(voter, "post", timeout)
    with pytest.raises(quorum.Unavailable):
        voter.commit(4, b"owner")


@pytest.mark.skipif(not os.getenv("ETCD_BIN"), reason="requires ETCD_BIN")
def test_leader_loss_and_concurrent_cas(tmp_path):
    cluster = quorum.Cluster(os.environ["ETCD_BIN"], tmp_path)
    try:
        cluster.heal()
        for member in cluster.voters:
            cluster.start(member)
        leader = quorum.elect(cluster.voters)
        assert leader.commit(0, b"fenced")
        assert not leader.commit(0, b"reset")
        rev, image = leader.read()
        cluster.kill(leader)
        survivors = [v for v in cluster.voters if v != leader]
        assert quorum.elect(survivors).read() == (rev, image)
        with ThreadPoolExecutor(2) as pool:
            grants = list(pool.map(lambda i: survivors[i].commit(rev, bytes([i])), range(2)))
        assert sum(grants) == 1
        cluster.start(leader)
        quorum.elect(cluster.voters)
        assert not leader.commit(rev, b"replay")
        assert leader.read()[1] == bytes([grants.index(True)])
    finally:
        cluster.close()
