"""Paired check-level comparison: run after replaying both experiments."""
import json

from auto import ISSUES
from drill import HERE, MODELS, require


def read(path):
    return json.loads(path.read_bytes())


def passed(scores):
    return {key for key, (_, status) in scores.items() if status == "pass"}


def compare(module, target):
    source, = set(MODELS) - {target}
    folder = f"{module}-{source}"
    native = HERE/"native"/f"{module}-{target}"
    recovery = HERE/"bounded"/folder
    inputs = HERE/"patches"/folder
    base = read(native/"result.json")
    delta = read(inputs/"delta.json")
    require(delta["base"] == base["base"], "different SDK")
    require(all(v==ISSUES[module][k] for k,v in delta["open"].items()), "issue mismatch")
    control = base["scores"]
    restored = read(recovery/"result.json")["scores"]
    n = list(control.values())[-1]
    r = list(restored.values())[-1]
    require(n.keys()==r.keys(), "different checks")
    inherited = passed(restored["restored"]) - passed(control["base"])
    print(module,target,"native",len(passed(n)),"recovered",len(passed(r)),
          "of",len(n),"inherited",len(inherited),"retained",len(inherited & passed(r)))
    print("  native only:",sorted(passed(n)-passed(r)))
    print("  recovered only:",sorted(passed(r)-passed(n)))
    print("  native regressions:",sorted(passed(control["base"])-passed(n)))
    matched = identical = 0
    for attempt in read(recovery/"result.json")["trace"]:
        name, turn = attempt["name"], attempt["turn"]
        row = read(inputs/(name+".json") if not turn else recovery/f"{name}-{turn}.json")
        other = native/f"{name}-{turn}.json"
        if other.exists():
            result = read(other)
            if result["prompt_hash"]==row["prompt_hash"]:
                matched += 1
                identical += result["reply"]==row["reply"]
    print("  matched prompts:",matched,"identical replies:",identical)


if __name__=="__main__":
    for model in MODELS:
        for module in ISSUES:
            compare(module,model)
