"""EG06: contrastive status examples, with a separate minimal-pair challenge."""
import argparse
import random
from pathlib import Path

import ember_eg05 as previous
from ember_generate import REPHRASED, UNSEEN

# Original phrases are now development data, not independent evidence.
CHALLENGE = {
    "complete": ("successfully executed", "already finalized", "has been processed",
                 "now complete", "marked finished", "fully resolved"),
    "pending": ("still awaiting execution", "not yet started", "remains queued",
                "now pending", "marked waiting", "scheduled to start"),
    "negation": ("not successfully executed", "not finalized", "has not been processed",
                 "not fully complete", "not marked finished", "not resolved"),
    "uncertainty": ("possibly executed", "finalization uncertain", "processing unverified",
                    "completion in doubt", "may be finished", "resolution disputed"),
    "contradiction": ("finished yet queued", "pending despite being confirmed",
                      "waiting although complete", "processed yet pending",
                      "queued despite being done", "confirmed although waiting"),
}


def examples():
    rows = dict(previous.examples())
    for family in (REPHRASED, UNSEEN, previous.NEW):
        for label, phrases in enumerate(family):
            rows.update((phrase, label) for phrase in phrases)
    for phrase, label in list(rows.items()):
        if label == 2:
            continue
        for prefix in ("reported as", "currently", "status is", "recorded as"):
            rows[f"{prefix} {phrase}"] = label
        for template in ("possibly {}", "perhaps {}", "{} but unverified",
                         "{} is disputed", "apparently {}", "no proof of {}"):
            rows[template.format(phrase)] = 2
        if label == 0:
            for prefix in ("not", "not yet", "never"):
                rows[f"{prefix} {phrase}"] = 2
    for a, b in (("done", "waiting"), ("queued", "finished"),
                 ("pending", "complete"), ("confirmed", "not started")):
        for link in ("but", "however", "and also", "while also"):
            rows[f"{a} {link} {b}"] = 2
    held = {s for phrases in CHALLENGE.values() for s in phrases}
    return [(s, label) for s, label in rows.items() if s not in held]


def fixtures():
    cases = previous.fixtures()
    rng = random.Random(6021)
    for i in range(8):
        plan = rng.sample(previous.ACTIONS, 10)
        pivot = i + 1
        for group, phrases in CHALLENGE.items():
            for phrase in phrases:
                statuses = ["done"]*pivot + [phrase] + ["pending"]*(9-pivot)
                prompt = "".join(f"{a}: {s}\n" for a, s in zip(plan, statuses)) + ">"
                kind, target = "ambiguous", previous.WAIT
                if group in ("complete", "pending"):
                    cursor = pivot + int(group == "complete")
                    kind = f"cursor:{cursor}"
                    target = "Resume " + " then ".join(plan[cursor:]) + "."
                cases.append([group, kind, prompt, target])
    return cases


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    previous.train(args.snapshot, args.directory, corpus=examples, evaluation=fixtures, repeats=2)
