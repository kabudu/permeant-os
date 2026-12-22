"""Independent checks of the EG07 comparison fixture."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ember_eg07 as eg


def test_targets_and_cursors():
    cases = list(eg.cases())
    assert len(cases) == 1440
    for _, prompt, expected, plan, cursor in cases:
        assert plan == [line.split(": ")[0] for line in prompt.splitlines()[:-1]]
        if cursor is None:
            assert expected == eg.WAIT
        elif cursor == len(plan):
            assert expected == "All steps complete."
        else:
            assert 0 <= cursor < len(plan)
            assert expected == "Resume " + " then ".join(plan[cursor:]) + "."


def test_paired_claim_order_and_clear_controls():
    cases = list(eg.cases())[1200:]
    for offset in range(0, 240, 8):
        group = cases[offset:offset+8]
        assert all(row[3] == group[0][3] for row in group)
        assert [row[4] is None for row in group] == [False]*2 + [True]*4 + [False]*2
        assert group[0][4] == group[6][4] == group[1][4]+1 == group[7][4]+1
        pivot = group[1][4]
        claims = [r[1].splitlines()[pivot].split(": ")[1].split(" and ") for r in group]
        assert claims[2] == claims[3][::-1]
        assert claims[4] == claims[2] + claims[2][:1]
