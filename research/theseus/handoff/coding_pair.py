"""Coding-specialist qualification with isolated cross-model continuations."""
import argparse
import json
from pathlib import Path
import subprocess
import sys

from drill import ask, encode, require, save, sha, test
from qualify import BASE, LAST, eligible, function, grade, passed, solve, task_id

MODELS = {
    "qwen": ("qwen2.5-coder:14b", "9ec8897f747e246e970bc5cfdda85d22f1123dc2e3d34978a010a75968716849"),
    "deepseek": ("deepseek-coder-v2:16b", "63fb193b3a9b4322a18e8c6b250ca2e70a5ff531e962dbf95ba089b2566f2fa5"),
}
PINS = {key: pin for key, (_, pin) in MODELS.items()}


def generate(model, prompt):
    row = ask(model, prompt, {"code": {"type": "string"}}, models=MODELS)
    require(row["unloaded"], "model remains active")
    return row["reply"]["code"]


def stage(folder, model, decoder, replay):
    return solve(folder, model, decoder, replay, pins=PINS, generate=generate)


def record(path, value, replay):
    if replay:
        require(json.loads(path.read_bytes()) == value, f"changed evidence: {path}")
    else:
        save(path, value)


def probe(decoder, extension):
    decoder, name = function(decoder)
    tail, entry = function(extension)
    require(entry == "restore_graph", "wrong function")
    result = test("evidence", "\n\n".join([BASE, decoder, tail]), name,
                  harness="continuation_probe.py")
    require(set(result) == {"live_sdk_header","decoder_tokens","decoder_required","decoder_boundaries"},
            "incomplete intervention")
    return result


def native(root, model, replay):
    decoder = stage(root/(model+"-decoder"), model, None, replay)
    evidence = dict(model=PINS[model], task=task_id(), qualified=False)
    if decoder:
        # Seal at the unfinished boundary, before generating any restoration code.
        seed = encode(dict(base=sha(BASE.encode()), decoder=decoder, issue=LAST))
        path = root/(model+".seed")
        if not replay:
            with path.open("xb") as file:
                file.write(seed)
        require(path.read_bytes()==seed, "wrong seed")
        evidence.update(seed=sha(seed), size=len(seed))
        solution = stage(root/(model+"-native"), model, decoder, replay)
        if solution:
            evidence.update(qualified=True, solution=sha(solution.encode()),
                            probe=probe(decoder, solution))
    record(root/(model+".json"), evidence, replay)
    return evidence


def restore(raw, digest):
    require(sha(raw)==digest, "checkpoint mismatch")
    state = json.loads(raw)
    require(set(state)=={"base","decoder","issue"} and state["base"]==sha(BASE.encode())
            and state["issue"]==LAST, "unexpected recovery data")
    require(passed(grade(state["decoder"])), "decoder failed replay")
    return state["decoder"]


def resume(folder, target, digest, replay):
    decoder = restore(sys.stdin.buffer.read(), digest)
    solution = stage(folder, target, decoder, replay)
    result = dict(seed=digest, model=PINS[target], complete=bool(solution))
    if solution:
        result.update(solution=sha(solution.encode()), probe=probe(decoder, solution))
    record(folder/"result.json", result, replay)


def main(root, replay):
    if not replay:
        root.mkdir()
    records = {m:native(root,m,replay) for m in MODELS}
    qualified = [m for m,r in records.items() if eligible(r,m,PINS)]
    print("qualified", qualified, flush=True)
    if len(qualified)!=2:
        print("No eligible pair; no recovery attempted.")
        return False
    verified = []
    for source, target in (qualified, qualified[::-1]):
        raw = (root/(source+".seed")).read_bytes()
        dest = root/(source+"-to-"+target)
        cmd = [sys.executable, "-B", str(Path(__file__).resolve()), str(dest),
               "--resume", target, records[source]["seed"]]
        if replay:
            cmd.append("--replay")
        subprocess.run(cmd, input=raw, check=True)
        result = json.loads((dest/"result.json").read_bytes())
        # A graph that re-hashes after reconstruction can reject altered tokens.
        # The boundary intervention keeps the original hashes valid.
        controls = dict(result.get("probe", {}))
        tokens = controls.pop("decoder_tokens", None)
        verified.append(result["complete"] and passed(controls) and tokens in ("pass","ValueError"))
        print(source, "to", target, result, flush=True)
    return all(verified)


if __name__=="__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--replay", action="store_true")
    parser.add_argument("--resume", nargs=2, help=argparse.SUPPRESS)
    args = parser.parse_args()
    if args.resume:
        resume(args.folder, *args.resume, args.replay)
    else:
        sys.exit(not main(args.folder, args.replay))
