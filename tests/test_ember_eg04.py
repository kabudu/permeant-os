"""Offline checks for the distilled student, without loading MLX."""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ember_eg04 as eg


def test_disjoint_plans_and_case_coverage():
    training, cases = eg.datasets()

    def plan(prompt):
        return tuple(line.split(":")[0] for line in prompt.splitlines()[:-1])

    held = {plan(row[2]) for row in cases}
    assert len(training) == 1536 and len(cases) == 576
    assert not held.intersection(plan(p) for p, _ in training)
    assert all(sum(len(p) == n for p in held) == 8 for n in (2, 3, 4))
    assert len({(group, kind, plan(p)) for group, kind, p, _ in cases}) == 576
    for _, kind, _, answer in cases:
        assert (answer == eg.WAIT) == (kind in eg.KINDS[4:])


def test_codec_and_context_bounds():
    assert len(set(eg.WORDS)) == 53 and len(eg.OUTPUT) == 26
    assert eg.encode("scan: done\nfile: opaque\n>") == [2, 26, 35, 0, 17, 26, 50, 0, 27]
    training, cases = eg.datasets()
    for prompt, answer in training + [(p, a) for _, _, p, a in cases]:
        ids = eg.answer_ids(answer)
        assert len(ids) <= 12 and eg.render(ids) == answer
        assert eg.render(ids[:-1]) is None
        assert len(eg.encode(prompt)) + len(ids) <= eg.LIMIT + 1
    assert all(len(eg.encode(row[2])) + 12 <= eg.LIMIT for row in cases)


def test_recorded_trial_matches_fixture_and_gate():
    path = Path(__file__).resolve().parents[1] / "docs" / "ember-eg04.json"
    report = json.loads(path.read_text())
    rows = report["cases"]
    assert [row[:4] for row in rows] == eg.datasets()[1]
    assert report["training"]["vocab"] == eg.WORDS
    parity = sum(row[4] == row[5][0] for row in rows)
    failures = [row for row in rows if row[5][0] not in (eg.WAIT, row[3])]
    assert parity == report["native"]["parity"] == 575
    assert len(failures) == report["native"]["wrong_or_invalid"] == 13
    assert all(row[1] == "open" and row[2].count("\n") == 4 for row in failures)
    for i, exact in enumerate((467, 307)):
        assert sum(row[5][i] == row[3] for row in rows) == exact
