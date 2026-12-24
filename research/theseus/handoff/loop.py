"""Bounded repair against development probes, with separate terminal scoring."""
import ast
import json
from pathlib import Path
import subprocess
import sys
import textwrap

from drill import HERE, SDK, MODELS, require, save, sha, test
from partial import checks, docs, replace, span, unpack

BUDGET = 2


def development(code, frozen=False):
    report = test("dev-v1" if frozen else "dev", code, harness="feedback.py")
    require(report and all(isinstance(v,str) for v in report.values()), "invalid probes")
    return report


def broken(report):
    return {key for key, value in report.items() if value}


def proposals(work, name, edits):
    """Enumerate up to four positions for an ambiguous model-supplied anchor."""
    snippet = textwrap.dedent(span(work,name)[1])
    options = [snippet]
    for edit in edits:
        old, new = edit["old"], edit["new"]
        next_options = []
        for option in options:
            if not old or not 1 <= option.count(old) <= 4:
                continue
            start = 0
            for _ in range(option.count(old)):
                i = option.index(old,start)
                start = i + len(old)
                prefix = option[:i].split("\n")[-1]
                variants = [new]
                if prefix and not prefix.strip() and "\n" in new:
                    variants.append(new.replace("\n","\n"+prefix))
                for value in variants:
                    next_options.append(option[:i]+value+option[start:])
        options = list(dict.fromkeys(next_options))[:8]
    original = ast.parse(snippet).body[0]
    for option in options:
        try:
            candidate = replace(work,name,option)
            fn = ast.parse(option).body[0]
            if ast.dump(fn.args)==ast.dump(original.args) and candidate != work:
                yield candidate
        except (ValueError,SyntaxError):
            continue


def retain(work, report, name, edits, frozen=False):
    reason = "No matching unique, valid changed code"
    for candidate in proposals(work,name,edits):
        try:
            new = development(candidate,frozen)
        except (ValueError,subprocess.CalledProcessError):
            reason = "Candidate failed to load or timed out"
            continue
        if new.keys()==report.keys() and broken(new)<broken(report):
            return candidate,new,"accepted"
        reason = "No strict improvement"
    return work,report,reason


def retry_prompt(work,name,issue,report,previous):
    snippet = textwrap.dedent(span(work,name)[1])
    errors = {k:v for k,v in report.items() if v and k.startswith(name+":")}
    return f"""Fix the failing Python function. Preserve its API and unrelated code.
Issue: {issue}
Failed development checks: {json.dumps(errors)}
Previous attempt and outcome: {json.dumps(previous)[:600]}
Local Python documentation:
{docs(snippet)}
Current function:
{snippet}
Return edits as exact old substrings and new replacements, not a full file.
Copy old literally including quotes. Only change code responsible for failure."""


def retry(model,work,name,issue,report,previous,path,replay):
    prompt = retry_prompt(work,name,issue,report,previous)
    if not replay:
        raw = subprocess.check_output([sys.executable,"-IB",str(HERE/"partial.py"),model],
                                      input=prompt.encode(),timeout=340)
        save(path,json.loads(raw))
    result = json.loads(path.read_bytes())
    require(result["model"]==model and result["pin"]==MODELS[model][1]
            and result["unloaded"] and result["prompt_hash"]==sha(prompt.encode()),"wrong run")
    return result["reply"]["edits"]


def trial(folder,root,replay):
    module,source = folder.name.split("-")
    model = "gemma" if source=="phi" else "phi"
    base = SDK.with_name(module+".py").read_text()
    work,pending = unpack(base,(folder/"delta.json").read_bytes())
    dest = root/folder.name
    if not replay:
        dest.mkdir()
    frozen = replay and "--frozen" in sys.argv
    report = development(work,frozen)
    exhausted = set()
    trace = []
    previous = {}
    stages = {"restored":work}
    for turn in range(BUDGET+1):
        for name,issue in pending.items():
            if name in exhausted or not any(k.startswith(name+":") for k in broken(report)):
                continue
            if turn == 0:
                saved = json.loads((folder/(name+".json")).read_bytes())
                require(saved["pin"]==MODELS[model][1],"wrong baseline")
                edits = saved["reply"]["edits"]
            else:
                edits = retry(model,work,name,issue,report,previous[name],
                              dest/f"{name}-{turn}.json",replay)
            work,report,reason = retain(work,report,name,edits,frozen)
            attempt = dict(edits=edits,outcome=reason)
            if not frozen and reason!="accepted" and attempt==previous.get(name):
                exhausted.add(name)
            previous[name] = attempt
            trace.append(dict(turn=turn,name=name,outcome=reason,dev=report,digest=sha(work.encode())))
            print(folder.name,turn,name,reason,flush=True)
        stages[str(turn)] = work
        if not broken(report):
            break
    # No held-out score influences a model call or edit selection.
    scores = {stage:checks(code) for stage,code in stages.items()}
    keys = scores["restored"].keys()
    require(len(keys)==(11 if module=="client" else 12)
            and all(s.keys()==keys for s in scores.values()), "incomplete suite")
    summary = dict(trace=trace,scores=scores)
    path = dest/"result.json"
    if replay:
        require(json.loads(path.read_bytes())==summary,"different result")
    else:
        save(path,summary)
    totals = {stage:sum(status=="pass" for _,status in score.values())
              for stage,score in scores.items()}
    print(folder.name,totals,flush=True)
    return list(totals.values())[-1]==len(keys)


if __name__=="__main__":
    root = Path(sys.argv[1])
    replay = "--replay" in sys.argv
    if not replay:
        root.mkdir()
    results = [trial(folder,root,replay) for folder in sorted((HERE/"patches").iterdir())
               if folder.is_dir()]
    print("completed",sum(results),"/ 4")
    sys.exit(sum(results)!=4)
