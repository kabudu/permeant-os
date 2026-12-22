"""Independent checks of the dual-path benchmark fixture."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ember_eg08 as eg


def test_legacy_and_new_phrases():
    rows = list(eg.cases())
    assert rows[:1440] == list(eg.old.cases())
    assert len(rows) == 1840
    legacy = {line.split(": ")[1] for _, p, *_ in rows[:1440]
              for line in p.splitlines()[:-1]}
    phrases = {s for family in eg.GROUPS.values() for s in family}
    assert len(phrases) == 24 and phrases.isdisjoint(legacy)


def test_evidence_and_cursor_are_separate():
    for i, (group, prompt, target, plan, cursor) in enumerate(list(eg.cases())[1440:1680]):
        pivot = 1+i//24
        lines = [s.split(": ") for s in prompt.splitlines()[:-1]]
        assert [a for a, _ in lines] == plan
        assert lines[pivot][1] in eg.GROUPS[group]
        if group in ("new_conflict", "new_hedge"):
            assert cursor is None and target == eg.old.WAIT
        else:
            assert cursor == pivot + int(group == "new_done")
            assert target == "Resume " + " then ".join(plan[cursor:]) + "."


def test_followup_phrases_and_labels():
    rows = list(eg.cases())
    legacy = {line.split(": ")[1] for _, p, *_ in rows[:1680]
              for line in p.splitlines()[:-1]}
    phrases = set()
    for i, (group, prompt, target, plan, cursor) in enumerate(rows[1680:]):
        pivot = i//20+1
        phrases.add(prompt.splitlines()[pivot].split(": ")[1])
        if group in ("follow_hedge", "follow_conflict"):
            assert cursor is None and target == eg.old.WAIT
        else:
            assert cursor == pivot + int(group == "follow_done")
            assert target == "Resume " + " then ".join(plan[cursor:]) + "."
    assert len(phrases) == 20 and phrases.isdisjoint(legacy)
