"""Dataset and codec checks. No MLX or weights required."""
import random
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import ember_generate as eg


def test_plans_held_apart():
    train, held = map(set, eg.split())
    assert len(held) == 16 and len(train) == 3312
    assert not train.intersection(held)
    assert not held.intersection(eg.split(False)[1])
    assert len(list(eg.evaluation())) == 336


def test_model_targets_are_reversible_and_fit():
    rng = random.Random(87)
    for plan in eg.split()[1]:
        for i in range(7):
            prompt, target = eg.example(plan, i, eg.TRAIN, rng)
            assert eg.literal(prompt) == target
            assert len(eg.encode(prompt + target + "\n")) <= eg.LIMIT
            assert eg.decode(eg.encode(target + "\n")) == target
            assert (target == "Wait for evidence.") == (i >= 4)


def test_unfamiliar_words_have_a_distinct_marker():
    assert eg.encode("scan: done\n>") == bytes([1, 58, 32, 18, 10, 62])
    assert eg.encode("settled") == bytes([127])
    assert eg.decode(b"unterminated") is None
    assert eg.decode(b"\x7f\n") is None
