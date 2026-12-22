"""Opt-in native voter tests. No external authority or model needed."""
import pytest

from test_seed_recover import voters


def test_durable_majority(voters):
    clients, start, stop, leader, api, _ = voters
    first = leader()
    key = api["encode"]("/permeant/v1/drill/fence")
    empty = [api["compare"](key)]
    put = api["put"]
    assert clients[first].txn(empty, [put(key, "original")])["succeeded"]
    stop(first)
    second = leader()
    assert not clients[second].txn(empty, [put(key, "duplicate")])["succeeded"]
    rev, value = api["read"](clients[second], key)
    assert value == "original"
    # Force log compaction while one voter is offline.
    for i in range(330):
        reply = clients[second].txn([api["compare"](key, rev)], [put(key, i)])
        assert reply["succeeded"]
        rev = reply["header"]["revision"]
    third = 3-first-second
    stop(third)
    with pytest.raises(RuntimeError):
        clients[second].post("kv/range", {"key": key})
    with pytest.raises(RuntimeError):
        # A timed-out write may commit later. Use a distinct disposable key.
        other = api["encode"]("/permeant/v1/drill/unconfirmed")
        clients[second].txn([api["compare"](other)], [put(other, "minority")])
    start(first)
    assert api["read"](clients[leader()], key) == (rev, 329)
    # Stop every voter and reopen existing databases, never bootstrap twice.
    stop(first)
    stop(second)
    for i in range(3):
        start(i)
    current = clients[leader()]
    assert api["read"](current, key) == (rev, 329)
    assert not current.txn(empty, [put(key, "stale")])["succeeded"]


def test_wrong_cluster_refused(voters):
    clients, _, _, leader, _, _ = voters
    node = clients[leader()]
    node.cluster = "native:another-cluster"
    with pytest.raises(RuntimeError):
        node.post("cluster/member/list", {})
