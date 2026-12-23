"""Dataset and schema regression checks; no accelerator or model needed."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ember_distill as student


def test_frozen_plan_split_and_oracle():
    train, held = student.cases()
    assert (train, held) == student.cases()
    assert len(train) == 896 and len(held) == 336
    seen = {tuple(plan) for plan, *_ in train}
    unseen = {tuple(plan) for plan, *_ in held}
    assert len(seen) == 128 and len(unseen) == 48
    assert not seen.intersection(unseen)
    assert sum(target == 8 for *_, target in held) == 96
    for plan, cursor, status, target in train + held:
        assert len(set(plan)) == 4
        expected = 8 if status else (plan + [9])[cursor]
        assert target == expected
        ids = student.tokens(plan, cursor, status)
        assert len(ids) == 18 and min(ids) >= 0 and max(ids) < 25
        assert ids[2:6] == plan
        assert ids[10] == 13 + cursor and ids[14] == 10 + status
