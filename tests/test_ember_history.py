"""Check split isolation and history labels independently of training."""
import sys
from collections import Counter
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ember_history as h


def test_history_split():
    train = h.examples()
    assert len(train) == 1152 and len(set(h.WORDS)) == len(h.WORDS) == 59
    assert set(h.TRAIN).isdisjoint(h.TEST)
    assert all(action in h.TRAIN for (action, *_), _ in train)
    pairs = {(modifier, word) for (_, _, modifier, word), _ in train}
    held = h.histories()
    assert len(held) == 528 and held == h.histories()
    assert len({tuple(row[2]) for row in held}) == 24
    for novel, kind, plan, events, _ in held:
        assert set(plan) <= set(h.TEST)
        for _, _, epoch, report in events:
            _, modifier, word = report.split()
            if epoch == 2 and kind != "negated":
                assert (modifier, word) not in pairs
            if epoch == 2:
                assert (word in sum(h.NOVEL, [])) == novel


def test_labels_follow_two_source_prefix_contract():
    counts = Counter()
    for novel, _, plan, events, target in h.histories():
        votes = [set() for _ in plan]
        for step, witness, epoch, phrase in events:
            if epoch != 2:
                continue
            _, modifier, word = phrase.split()
            state = next(i for i in range(3) if word in h.TERMS[i] + h.NOVEL[i])
            votes[step].add((witness, 2 if modifier in h.DOUBT else state))
        possible = [cursor for cursor in range(len(plan) + 1)
                    if all(v == {(0, int(i >= cursor)), (1, int(i >= cursor))}
                           for i, v in enumerate(votes))]
        assert possible == ([] if target < 0 else [target])
        counts[novel, target < 0] += 1
    assert counts == {(n, w): 168 if w else 96 for n in (True, False) for w in (True, False)}
