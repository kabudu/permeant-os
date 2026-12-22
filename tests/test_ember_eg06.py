"""EG06 evaluation boundaries; no MLX dependency."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ember_eg06 as eg


def test_challenge_is_held_apart():
    held = {s for phrases in eg.CHALLENGE.values() for s in phrases}
    assert len(held) == 30
    assert held.isdisjoint(dict(eg.examples()))
    assert held.isdisjoint(dict(eg.previous.examples()))
    cases = eg.fixtures()
    assert cases[:960] == eg.previous.fixtures()
    assert len(cases) == 1200


def test_challenge_boundaries():
    for i, (group, kind, prompt, expected) in enumerate(eg.fixtures()[960:]):
        pivot = i//30 + 1
        lines = [s.split(": ") for s in prompt.splitlines()[:-1]]
        assert len(lines) == 10
        assert lines[pivot][1] in eg.CHALLENGE[group]
        if group in ("complete", "pending"):
            cursor = int(kind.split(":")[1])
            assert cursor == (pivot if group == "pending" else pivot+1)
            assert expected == "Resume " + " then ".join(a for a, _ in lines[cursor:]) + "."
        else:
            assert kind == "ambiguous" and expected == "Wait for evidence."
