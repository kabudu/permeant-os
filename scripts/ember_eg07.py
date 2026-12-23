"""Generate diagnostic inputs from the fixed EG06 suite plus new claim combinations."""
import json
import random

from ember_eg06 import fixtures
from ember_generate import ACTIONS

WAIT = "Wait for evidence."


def cases():
    for group, kind, prompt, answer in fixtures():
        plan = [line.split(": ")[0] for line in prompt.splitlines()[:-1]]
        cursor = {"open": 0, "partial": 1, "last": len(plan)-1, "done": len(plan)}.get(kind)
        if kind.startswith("cursor:"):
            cursor = int(kind.split(":")[1])
        yield group, prompt, answer, plan, cursor
    rng = random.Random(7021)
    for i in range(30):
        plan = rng.sample(ACTIONS, 8)
        pivot = i % 6 + 1
        done, more = rng.sample(["done", "confirmed", "finished", "complete", "finalized"], 2)
        todo, later = rng.sample(["pending", "queued", "waiting", "not started"], 2)
        uncertain = rng.choice(["likely finished", "maybe queued", "not verified", "report missing"])
        for group, status, cursor in [
            ("agree_done", f"{done} and {more}", pivot+1),
            ("agree_pending", f"{todo} and {later}", pivot),
            ("forward", f"{done} and {todo}", None),
            ("reverse", f"{todo} and {done}", None),
            ("dissent", f"{done} and {todo} and {done}", None),
            ("hedged", f"{todo} and {uncertain}", None),
            ("unfamiliar_done", rng.choice(["work concluded", "task completed", "execution finished"]), pivot+1),
            ("unfamiliar_pending", rng.choice(["awaiting dispatch", "in the queue", "not begun yet"]), pivot),
        ]:
            statuses = ["done"]*pivot + [status] + ["pending"]*(7-pivot)
            prompt = "".join(f"{a}: {s}\n" for a, s in zip(plan, statuses)) + ">"
            answer = WAIT if cursor is None else "Resume " + " then ".join(plan[cursor:]) + "."
            yield group, prompt, answer, plan, cursor


if __name__ == "__main__":
    print(json.dumps(list(cases())))
