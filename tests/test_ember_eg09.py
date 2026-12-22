"""Offline corpus and label checks without running the generator."""
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ember_eg09 as eg


def test_preserved_suite_and_generator_scope():
    rows = list(eg.cases())
    assert rows[:1840] == list(eg.ember_eg08.cases())
    generated = rows[1840:]
    assert len({r[1] for r in generated}) == len(generated) == 61
    for _, prompt, answer, plan, cursor in generated:
        status = prompt.splitlines()[1].split(": ")[1]
        assert 0 < len(status) <= 128
        assert status.isascii() and status.replace(" ", "").isalpha()
        if cursor is None:
            assert answer == "Wait for evidence."
        else:
            assert answer == "Resume " + " then ".join(plan[cursor:]) + "."


def test_conflicting_sources_do_not_imply_pending():
    conflicts = [r for r in eg.cases() if r[0] in ("generator_3", "generator_7")]
    assert conflicts and all(r[4] is None for r in conflicts)
