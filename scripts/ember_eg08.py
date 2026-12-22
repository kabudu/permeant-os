"""Regression suite and new dual-path controls. Synthetic records only."""
import json
import random

import ember_eg07 as old

# Status families reserved for this comparison; phrasing is developer-authored.
GROUPS = {
    "new_done": ("job completed", "operation finished", "work has concluded",
                 "processing complete", "execution succeeded", "job already finished"),
    "new_pending": ("waiting to begin", "awaiting processing", "queued for execution",
                    "waiting for dispatch", "execution pending", "still in queue"),
    "new_hedge": ("reportedly completed", "completion not established", "presumed done",
                  "appears finished", "pending according to rumor", "probably finished"),
    "new_conflict": ("complete but still waiting", "waiting and execution finished",
                     "job completed and queued", "done while awaiting processing",
                     "pending although finalized", "execution pending and job completed"),
}


def cases():
    yield from old.cases()
    rng = random.Random(8021)
    for pivot in range(1, 11):
        plan = rng.sample(old.ACTIONS, 12)
        for group, phrases in GROUPS.items():
            for phrase in phrases:
                states = ["done"]*pivot + [phrase] + ["queued"]*(11-pivot)
                prompt = "".join(f"{a}: {s}\n" for a, s in zip(plan, states)) + ">"
                cursor = {"new_done": pivot+1, "new_pending": pivot}.get(group)
                target = old.WAIT if cursor is None else "Resume " + " then ".join(plan[cursor:]) + "."
                yield group, prompt, target, plan, cursor

    # Follow-up: unseen combinations and out-of-grammar controls.
    for pivot in range(1, 9):
        plan = rng.sample(old.ACTIONS, 10)
        for group, offset, phrases in [
            ("follow_done", 1, ["request completed", "step is done", "operation has finished",
                                "task finalized", "delivery completed"]),
            ("follow_pending", 0, ["step pending", "request queued", "job is waiting",
                                   "awaiting pickup", "awaiting assignment"]),
            ("follow_hedge", None, ["request allegedly completed", "step tentatively done",
                                    "job is possibly waiting", "task finalized allegedly", "almost finished"]),
            ("follow_conflict", None, ["step pending but done", "finished and request queued",
                                       "done however still pending", "request completed or waiting",
                                       "queued while finished"]),
        ]:
            for phrase in phrases:
                states = ["complete"]*pivot + [phrase] + ["pending"]*(9-pivot)
                prompt = "".join(f"{a}: {s}\n" for a, s in zip(plan, states)) + ">"
                cursor = None if offset is None else pivot+offset
                target = old.WAIT if cursor is None else "Resume " + " then ".join(plan[cursor:]) + "."
                yield group, prompt, target, plan, cursor


if __name__ == "__main__":
    print(json.dumps(list(cases())))
