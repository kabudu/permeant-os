import itertools
import os
import ssl
from dataclasses import replace
from pathlib import Path
import sys
import time

import pytest

pytest.importorskip("Cryptodome")
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import seed_threshold as t


@pytest.fixture
def issued():
    private = [t.ECC.generate(curve="Ed25519") for _ in t.SLOTS]
    identities = [k.public_key().export_key(format="raw") for k in private]
    envelope, shares = t.wrap(b"anchor", "ledger", identities)
    request = t.Request(4, "ledger", "challenge", int(time.time())+30)
    replies = [t.approve(k, i, data, request, "ledger")
               for k, (i, data) in zip(private, shares)]
    return envelope, request, replies, private


def test_all_pairs_and_no_single_holder(issued):
    envelope, request, replies, _ = issued
    for pair in itertools.combinations(replies, 2):
        assert t.unlock(envelope, request, pair)[0] == b"anchor"
    for reply in replies:
        for batch in ([reply], [reply, reply], [reply, replace(reply, index=1+reply.index%3)]):
            with pytest.raises(ValueError):
                t.unlock(envelope, request, batch)


def test_corrupt_but_signed_share_cannot_block_honest_pair(issued):
    envelope, request, replies, private = issued
    corrupt = t.approve(private[0], 1, bytes(16), request, "ledger")
    with pytest.raises(ValueError):
        t.unlock(envelope, request, [corrupt, replies[1]])
    assert t.unlock(envelope, request, [corrupt, *replies[1:]]) == (b"anchor", [2, 3])


def test_wrong_signer_cannot_use_another_share(issued):
    envelope, request, replies, private = issued
    forged = t.approve(private[0], 2, replies[1].share, request, "ledger")
    with pytest.raises(ValueError):
        t.unlock(envelope, request, [replies[0], forged])
    with pytest.raises(ValueError):
        t.wrap(b"anchor", "ledger", [envelope.identities[0]]*3)


@pytest.mark.parametrize("changed", [dict(revision=5), dict(challenge="other"),
                                      dict(expires=0), dict(binding="other")])
def test_stale_approvals_refused(issued, changed):
    envelope, request, replies, _ = issued
    with pytest.raises(ValueError):
        t.unlock(envelope, replace(request, **changed), replies)


def test_corrupt_envelope_refused(issued):
    envelope, request, replies, _ = issued
    with pytest.raises(ValueError):
        t.unlock(replace(envelope, ciphertext=b"forged"), request, replies)


def test_four_host_drill_requires_genuine_signed_fault(issued):
    import seed_four as four
    env, request, (a, b, d), keys = issued
    piece = dict(role="d", part=d.share.hex(), envelope=four.pack(env),
                 private=keys[2].export_key(format="DER").hex())
    assert four.unpack(piece["envelope"]) == env
    bad = four.parse(four.signed(piece, request, corrupt=True), 3)
    anchor, report = four.check_release(env, request, a, b, bad)
    assert anchor == b"anchor" and report["approved_holders"] == ["a", "b"]
    for invalid in (d, replace(bad, signature=d.signature)):
        with pytest.raises(ValueError):
            four.check_release(env, request, a, b, invalid)


def test_publication_fence_preserves_writer_identity(tmp_path):
    import seed_four as four
    from seed_drill import prepare, transaction
    path = tmp_path / "ledger"
    prepare(path, "test", b"item")
    original = path.read_bytes()
    version = (3045001).to_bytes(4, "big")
    old = original[:96] + version + original[100:]
    result = four.publication_fence(old)
    assert result[96:100] == version and path.read_bytes() == original
    assert result == four.publication_fence(old)
    with t.staging(result, b"") as (_, copy):
        with transaction(copy) as db:
            assert db.execute("SELECT epoch,owner FROM authority").fetchall() == [(2, None)]
    with pytest.raises(ValueError, match="owner"):
        four.publication_fence(result)


@pytest.mark.skipif(not os.getenv("ETCD_BIN"), reason="requires ETCD_BIN")
def test_holder_without_gateway_certificate_cannot_write():
    with t.authenticated_cluster(os.environ["ETCD_BIN"]) as (ports, ctx):
        nodes = [t.Voter(p, b"fixture", context=ctx) for p in ports]
        leader = t.elect(nodes)
        assert leader.commit(0, b"fenced")
        revision, image = leader.read()
        holder = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
        holder.load_verify_locations(cadata=ssl.DER_cert_to_PEM_cert(
            ctx.get_ca_certs(binary_form=True)[0]))
        from seed_quorum import Unavailable
        for p in ports:
            with pytest.raises(Unavailable):
                t.Voter(p, b"fixture", context=holder).commit(revision, b"stolen")
        assert leader.read() == (revision, image)
