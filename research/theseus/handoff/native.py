"""Uninterrupted, single-model control for the frozen bounded recovery drill."""
import json
from pathlib import Path
import sys
import time

from auto import ISSUES, checks
from drill import MODELS, SDK, local, require, save, sha
from loop import BUDGET, broken, development, retain, retry_prompt
from partial import propose_prompt


def resident(pin):
    return any(m["digest"] == pin for m in local("ps")["models"])


def generate(model, prompt):
    name, pin = MODELS[model]
    schema = dict(type="object", required=["old", "new"], additionalProperties=False,
                  properties={k: dict(type="string") for k in ("old", "new")})
    edits = dict(type="array", items=schema, minItems=1, maxItems=5)
    response = local("generate", dict(
        model=name, prompt=prompt, stream=False, think=False, keep_alive="5m",
        options=dict(temperature=0, seed=312, num_ctx=4096, num_predict=1100),
        format=dict(type="object", properties={"edits": edits},
                    required=["edits"], additionalProperties=False)))
    require(response["model"] == name and resident(pin), "model not resident")
    require(response.get("done_reason") == "stop", "incomplete generation")
    return dict(model=model, pin=pin, prompt_hash=sha(prompt.encode()),
                reply=json.loads(response["response"]))


def trial(root, model, module, replay):
    dest = root / (module + "-" + model)
    if not replay:
        dest.mkdir()
    work = SDK.with_name(module+".py").read_text()
    report = development(work, frozen=True)
    stages = {"base": work}
    previous, trace = {}, []
    for turn in range(BUDGET+1):
        for name, issue in sorted(ISSUES[module].items()):
            if not any(k.startswith(name+":") for k in broken(report)):
                continue
            prompt = (retry_prompt(work, name, issue, report, previous[name]) if turn
                      else propose_prompt(work, name, issue))
            path = dest / f"{name}-{turn}.json"
            if not replay:
                if trace:
                    require(resident(MODELS[model][1]), "interrupted model")
                save(path, generate(model, prompt))
            row = json.loads(path.read_bytes())
            require(row["model"] == model and row["pin"] == MODELS[model][1]
                    and row["prompt_hash"] == sha(prompt.encode()), "mismatched run")
            edits = row["reply"]["edits"]
            work, report, reason = retain(work, report, name, edits, frozen=True)
            previous[name] = dict(edits=edits, outcome=reason)
            trace.append(dict(turn=turn, name=name, outcome=reason, dev=report,
                              digest=sha(work.encode())))
            print(model, module, turn, name, reason, flush=True)
        stages[str(turn)] = work
        if not broken(report):
            break
    scores = {stage: checks(code) for stage, code in stages.items()}
    keys = scores["base"].keys()
    require(len(keys) == (11 if module=="client" else 12)
            and all(s.keys()==keys for s in scores.values()), "incomplete suite")
    summary = dict(base=sha(stages["base"].encode()), trace=trace, scores=scores)
    path = dest/"result.json"
    if replay:
        require(json.loads(path.read_bytes()) == summary, "replay mismatch")
    else:
        save(path, summary)
    totals = [sum(v=="pass" for _, v in s.values()) for s in scores.values()]
    print(model, module, totals, flush=True)
    return totals[-1] == len(keys)


def run(root, model, replay):
    name, pin = MODELS[model]
    if not replay:
        require(any(m["name"]==name and m["digest"]==pin
                    for m in local("tags")["models"]), "model changed")
        require(not any(resident(p) for _, p in MODELS.values()), "model in use")
    try:
        return [trial(root, model, module, replay) for module in ISSUES]
    finally:
        if not replay and resident(pin):
            local("generate", dict(model=name, keep_alive=0, stream=False))
            for _ in range(50):
                if not resident(pin):
                    break
                time.sleep(.1)
            require(not resident(pin), "model still loaded")


if __name__ == "__main__":
    root = Path(sys.argv[1])
    replay = "--replay" in sys.argv
    if not replay:
        root.mkdir()
    for model in MODELS:
        print(model, "completed", sum(run(root, model, replay)), "/ 2", flush=True)
