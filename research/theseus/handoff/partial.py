"""Resume even before a verified edit. Never promote failed code."""
import ast
import difflib
import inspect
import json
from pathlib import Path
import socket
import struct
import subprocess
import sys
import textwrap

if sys.flags.isolated:
    sys.path.insert(0, str(Path(__file__).resolve().parent))

from auto import ISSUES, checks
from drill import SDK, encode, require, save, sha
from extract import failures, replace, span


def pack(base, work, issue, initial, report):
    require(initial.keys() == report.keys() and all(
        initial[k][0] == report[k][0] for k in initial), "changed tests")
    pending = failures(report)
    require(pending and pending <= failures(initial), "unexpected status")
    safe = base
    for name in sorted(failures(initial) - pending):
        safe = replace(safe, name, textwrap.dedent(span(work, name)[1]))
    if safe != base:
        require(checks(safe) == report, "dependent edits")
    changes = [[i,j, safe[a:b]] for op,i,j,a,b in
               difflib.SequenceMatcher(None,base,safe,autojunk=False).get_opcodes()
               if op != "equal"]
    return encode(dict(base=sha(base.encode()), changes=changes,
                       open={name:issue[name] for name in sorted(pending)}))


def unpack(base, data):
    state = json.loads(data)
    require(sha(base.encode()) == state["base"], "wrong checkout")
    end = len(base)
    for i, j, value in reversed(state["changes"]):
        require(0 <= i <= j <= end and isinstance(value,str), "bad delta")
        base = base[:i]+value+base[j:]
        end = i
    return base, state["open"]


def docs(snippet):
    # Local documentation for direct calls to SDK standard library imports only.
    libs = {m.__name__:m for m in (json,struct,socket)}
    found = {}
    for node in ast.walk(ast.parse(snippet)):
        if not isinstance(node, ast.Call):
            continue
        f = node.func
        if isinstance(f, ast.Attribute) and isinstance(f.value, ast.Name):
            module = libs.get(f.value.id)
            if module and not f.attr.startswith("_") and hasattr(module,f.attr):
                found[f.attr] = inspect.getdoc(getattr(module,f.attr)) or ""
    return "\n".join(found.values())[:3000]


def propose_prompt(work, name, request):
    snippet = textwrap.dedent(span(work,name)[1])
    return f"""Fix the Python issue with the smallest possible edit in {name}.
Return a JSON object with edits: a list of exact unique old substrings
copied from this function and their new replacements. No markdown.
Existing imports only. Preserve unrelated code. Do not return unchanged text.
Issue: {request}
Local library documentation:
{docs(snippet)}
Function:
{snippet}"""


def propose(model, work, name, request, path, replay):
    prompt = propose_prompt(work, name, request)
    if not replay:
        run = subprocess.check_output([sys.executable, "-IB", str(Path(__file__).resolve()),
            model], input=prompt.encode(), timeout=340)
        save(path, json.loads(run))
    evidence = json.loads(path.read_bytes())
    require(evidence["prompt_hash"] == sha(prompt.encode()) and
            evidence["model"] == model and evidence["unloaded"], "different run")
    for item in evidence["reply"]["edits"]:
        old, new = item["old"], item["new"]
        require(old and snippet.count(old)==1, "ambiguous patch")
        snippet = snippet.replace(old,new)
    return replace(work,name,snippet)


def run(root, module, source, replay):
    folder = root/(module+"-"+source)
    if not replay:
        folder.mkdir()
    original = Path(__file__).parent/"automatic"/folder.name/"source.json"
    evidence = json.loads(original.read_bytes())
    require(evidence["model"] == source and evidence["unloaded"], "wrong source")
    issue = ISSUES[module]
    base = SDK.with_name(module+".py").read_text()
    partial = replace(base,next(iter(issue)),evidence["reply"]["code"])
    initial, report = checks(base), checks(partial)
    require(failures(initial) == set(issue), "unexpected baseline")
    delta = pack(base,partial,issue,initial,report)
    path = folder/"delta.json"
    if not replay:
        with path.open("xb") as f:
            f.write(delta)
    require(path.read_bytes()==delta, "changed state")
    work, pending = unpack(base,path.read_bytes())
    target = "gemma" if source=="phi" else "phi"
    result = dict(source=report, restored=checks(work), size=len(delta), errors={})
    for name, request in pending.items():
        try:
            candidate = propose(target,work,name,request,folder/(name+".json"),replay)
            tested = checks(candidate)
            if tested.keys()==initial.keys() and failures(tested) < failures(checks(work)):
                work = candidate
            else:
                result["errors"][name] = "no progress"
        except (ValueError,SyntaxError,subprocess.SubprocessError) as exc:
            result["errors"][name] = type(exc).__name__
        print(folder,name,result["errors"].get(name,"passed"),flush=True)
    result["final"] = checks(work)
    if replay:
        require(json.loads((folder/"scores.json").read_bytes())==result,"changed results")
    else:
        save(folder/"scores.json",result)
    return not failures(result["final"])


if __name__ == "__main__":
    if sys.argv[1] in ("phi","gemma"):
        from drill import ask
        schema = dict(type="object",required=["old","new"], additionalProperties=False,
                      properties={k:dict(type="string") for k in ("old","new")})
        print(json.dumps(ask(sys.argv[1],sys.stdin.read(),
              {"edits":dict(type="array",items=schema,minItems=1,maxItems=5)})))
    else:
        root = Path(sys.argv[1])
        replay = "--replay" in sys.argv
        if not replay:
            root.mkdir()
        scores = [run(root,mod,m,replay) for mod in ISSUES for m in ("phi","gemma")]
        print(scores)
        sys.exit(not all(scores))
