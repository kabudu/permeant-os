"""No model downloads or hardware dependencies."""
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ember_eg05 as eg


def test_fixtures():
    cases = eg.fixtures()
    assert cases[:576] == eg.datasets()[1]
    assert len(cases) == 960
    assert {len(p.splitlines())-1 for _, _, p, _ in cases[576:]} == {5, 6, 8, 12}
    phrases = {s for s, _ in eg.examples()}
    assert not phrases.intersection(s for group in eg.NEW for s in group)
    for _, kind, prompt, expected in cases:
        plan = [line.split(":")[0] for line in prompt.splitlines()[:-1]]
        assert len(set(plan)) == len(plan)
        if kind in ("open", "partial", "last"):
            offset = {"open": 0, "partial": 1, "last": -1}[kind]
            assert expected == "Resume " + " then ".join(plan[offset:]) + "."
        else:
            assert expected == ("All steps complete." if kind == "done" else eg.WAIT)


def test_subwords_do_not_collapse():
    vocab = {w: i for i, w in enumerate([">", " ", "ab", " a", "a", "b"])}
    assert eg.encode("aab ab", vocab) == [3, 2, 3, 5, 0]
    assert eg.encode("ba", vocab) != eg.encode("ab", vocab)
    for bad in ["abc", "b"*eg.LIMIT]:
        with pytest.raises(ValueError):
            eg.encode(bad, vocab)
