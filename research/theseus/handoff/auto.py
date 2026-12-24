"""Run from research/theseus using python3 -B handoff/auto.py DIRECTORY."""
import json
from pathlib import Path
import subprocess
import sys
import textwrap

from drill import SDK, ask, encode, require, save, test
from extract import extract, failures, replace, restore, span

ISSUES = {
    "client": {
        "send_frame": "Reject non-finite JSON numbers with ValueError before writing anything. Preserve valid wire bytes.",
        "recv_frame": "Decode frames even when any TCP read is short, including the length prefix. Preserve ConnectionError on premature EOF and leave subsequent frames unread.",
    },
    "memory_graph": {
        "to_usxf_chat_state": "The chat state must be a detached snapshot: later changes to roles or turn boundaries on either side must not affect the other.",
        "serialize_metadata_header": "The serialized header token IDs must be a detached snapshot: later changes to the returned list or live token list must not affect the other.",
    },
}


def checks(code):
    result = test("sdk", code, harness="accept.py")
    require(result and "failed" not in result, "sandbox failure")
    return result


def generate(model, code, name, request, path):
    snippet = textwrap.dedent(span(code, name)[1])
    for issue in ISSUES.values():
        if name in issue and name != next(iter(issue)):
            snippet = textwrap.dedent(span(code, next(iter(issue)))[1]) + "\n" + snippet
    prompt = f"""Python SDK edit. Return the complete Python function {name} only in code.
Keep signature, existing imports and unrelated behaviour. No markdown.
Issue: {request}
Current function:
{snippet}"""
    out = subprocess.check_output([sys.executable, "-IB", "-c",
        "import sys,json; sys.path.insert(0,sys.argv[1]); from drill import ask; "
        "print(json.dumps(ask(sys.argv[2],sys.stdin.read(),{'code':{'type':'string'}})))",
        str(Path(__file__).resolve().parent), model], input=prompt.encode(), timeout=340)
    save(path, json.loads(out))


def edit(model, code, name, request, path, replay):
    if not replay:
        generate(model, code, name, request, path)
    result = json.loads(path.read_bytes())
    require(result["model"] == model and result["unloaded"], "model mismatch")
    return replace(code, name, result["reply"]["code"])


def trial(root, module, source, replay):
    issue = ISSUES[module]
    base = SDK.with_name(module+".py").read_text()
    initial = checks(base)
    require(failures(initial) == set(issue), "initial defects not reproduced")
    target = "gemma" if source == "phi" else "phi"
    folder = root / (module+"-"+source)
    if not replay:
        folder.mkdir()
    name = next(iter(issue))
    current = edit(source, base, name, issue[name], folder/"source.json", replay)
    report = checks(current)
    state = extract(base, current, issue, initial, report)
    path = folder/"delta.json"
    if not replay:
        with path.open("xb") as f:
            f.write(state)
    require(path.read_bytes() == state, "delta mismatch")
    restored = json.loads(path.read_bytes())
    work = restore(base, restored)
    (symbol, request), = restored["open"].items()
    summary = dict(initial=initial, partial=report, bytes=len(state))
    for arm in (["resume","control"] if source=="phi" else ["control","resume"]):
        try:
            candidate = edit(target, work, symbol, request if arm=="resume" else "",
                             folder/(arm+".json"), replay)
            final = checks(candidate)
            require(initial.keys() == final.keys(), "missing checks")
            summary[arm] = dict(report=final, complete=not failures(final))
            print(folder, arm, len(final)-len([1 for _, r in final.values() if r!="pass"]),
                  "/", len(final), len(state), flush=True)
        except (ValueError, SyntaxError, subprocess.SubprocessError) as exc:
            summary[arm] = dict(error=type(exc).__name__, complete=False)
            print(folder, arm, exc, flush=True)
    evidence = folder/"scores.json"
    if replay:
        require(json.loads(evidence.read_bytes()) == summary, "score mismatch")
    else:
        save(evidence, summary)
    return summary["resume"]["complete"]


if __name__ == "__main__":
    root = Path(sys.argv[1])
    replay = "--replay" in sys.argv
    if not replay:
        root.mkdir()
    passed = 0
    for module in ISSUES:
        for model in ("phi","gemma"):
            try:
                passed += trial(root, module, model, replay)
            except (ValueError, SyntaxError, subprocess.SubprocessError) as exc:
                print(module, model, exc, flush=True)
    print("completed", passed, "/ 4")
    sys.exit(passed != 4)
