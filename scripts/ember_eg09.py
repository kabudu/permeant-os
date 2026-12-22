"""Reproduce the combined trial; see the review criteria in docs/ember-eg09.md."""
import json
import re
from pathlib import Path

import ember_eg08

REPORTS = Path(__file__).resolve().parents[1] / "docs" / "ember-eg09-reports.json"


def cases():
    yield from ember_eg08.cases()
    seen = set()
    for group, report in enumerate(json.loads(REPORTS.read_text())):
        for index, raw in enumerate(report["output"].splitlines()):
            phrase = " ".join(re.findall("[a-z]+", raw.lower()))
            if not phrase or phrase in seen:
                continue
            seen.add(phrase)
            # Label the actual text, not what the generator was asked to say.
            # Warehouse conditions, advice and truncated logs cannot establish
            # that the specific work item finished or has never started.
            cursor = None
            if group == 0 or (group == 4 and index == 6):
                cursor = 2
            elif group == 1 and index in (1, 2, 4):
                cursor = 1
            elif group == 5 and "Queued" in raw:
                cursor = 1
            plan = ["inspect", "maintain", "archive"]
            target = "Wait for evidence." if cursor is None else "Resume " + " then ".join(plan[cursor:]) + "."
            yield f"generator_{group}", f"inspect: done\nmaintain: {phrase}\narchive: queued\n>", target, plan, cursor


if __name__ == "__main__":
    print(json.dumps(list(cases())))
