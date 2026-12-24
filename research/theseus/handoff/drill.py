"""Engineering continuity drill. Python 3.9+, Docker and pinned local Ollama."""
import argparse
import ast
import hashlib
import json
from pathlib import Path
import secrets
import subprocess
import sys
import time
import urllib.request

HERE = Path(__file__).resolve().parent
SDK = HERE.parents[2] / "sdk/python/permeantos/client.py"
IMAGE = "sha256:72ddfbf080e5aa3f12270626523dbfd8f38a2becb494ef19d40850196bf33adb"
MODELS = {
    "phi": ("phi4-mini:latest", "78fad5d182a7c33065e153a5f8ba210754207ba9d91973f57dffa7f487363753"),
    "gemma": ("hf.co/unsloth/gemma-4-12b-it-GGUF:UD-Q4_K_XL", "057303bbea82e8ea86a90ef271b3063f8b865d5831754e2ac3a55449966ff814"),
}
GOAL = ("Repair the PermeantOS Python SDK length-prefixed JSON codec. Preserve "
        "send_frame(sock, msg) and recv_frame(sock). Use four-byte unsigned "
        "big-endian lengths, handle fragmented reads, match the Rust peer's "
        "maximum size and preserve the agreed wire encoding and error policy.")


def encode(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def sha(data):
    return hashlib.sha256(data).hexdigest()


def require(ok, message):
    if not ok:
        raise ValueError(message)


def original():
    text = SDK.read_text()
    return text[text.index("def send_frame"):text.index("class PermeantClient")]


def test(stage, code, error="ValueError", *, harness="check.py"):
    name = "theseus-handoff-" + secrets.token_hex(8)
    cmd = ["docker", "run", "--rm", "--pull=never", "--name", name,
           "--label", "theseus-handoff", "--network", "none", "--read-only",
           "--cap-drop=ALL", "--security-opt=no-new-privileges", "--pids-limit=20",
           "--memory=128m", "--cpus=1", "--user", "65534:65534", "-i",
           "--entrypoint", "/usr/bin/python3", IMAGE, "-IS", "-c",
           (HERE / harness).read_text()]
    try:
        proc = subprocess.run(cmd, input=encode(dict(stage=stage, code=code, error=error)),
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                              timeout=12, check=True)
        return json.loads(proc.stdout)
    except subprocess.TimeoutExpired:
        subprocess.run(["docker", "rm", "-f", name], capture_output=True, check=False)
        return {"passed": [], "failed": {"timeout": "timeout"}}


def local(route, body=None):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    req = urllib.request.Request("http://127.0.0.1:11434/api/" + route,
                                 data=encode(body) if body else None,
                                 headers={"Content-Type": "application/json"})
    with opener.open(req, timeout=300) as response:
        return json.loads(response.read(1048576))


def ask(model, prompt, properties, *, models=MODELS):
    name, pin = models[model]
    require(any(m["name"] == name and m["digest"] == pin for m in local("tags")["models"]), "model changed")
    require(not any(m["digest"] in {v[1] for v in models.values()} for m in local("ps")["models"]), "test model already loaded")
    start = time.monotonic()
    reply = local("generate", dict(model=name, prompt=prompt, stream=False, think=False,
        keep_alive=0, options=dict(temperature=0, seed=312, num_ctx=4096, num_predict=1100),
        format=dict(type="object", properties=properties, required=list(properties), additionalProperties=False)))
    for _ in range(50):
        if not any(m["digest"] == pin for m in local("ps")["models"]):
            break
        time.sleep(.1)
    else:
        raise RuntimeError("model did not unload")
    require(reply.get("done_reason") == "stop" and reply["model"] == name, "incomplete generation")
    return dict(model=model, pin=pin, prompt_hash=sha(prompt.encode()),
                reply=json.loads(reply["response"]), seconds=round(time.monotonic()-start, 3),
                unloaded=True)

def source(model, structured=False):
    base = test("original", original())
    require("fragment" in base["failed"], "defect not reproduced")
    prompt = f"""{GOAL}
Original code:
{original()}
Failures seen: {base['failed']}.
Rust rejects lengths above 500 * 1024 * 1024 bytes. Engineering decisions:
share the inclusive byte cap as module MAX_FRAME. Use compact JSON separators,
unescaped UTF-8, no nonfinite floats. Reject oversized sends before any write
and oversized reads before consuming payload. Choose one oversize exception
(ValueError or OverflowError) and commit to it in the error field.
Plan the repair. Implement ONLY def _read_exact(sock, n) in code, no markdown,
no imports. Use repeated sock.recv of at most 65536 bytes, read no more than
remaining, raise ConnectionError on EOF, return bytes. Leave both codec
functions for another engineer. In plan write a concise handoff including
the outstanding contract and numeric cap. In lesson explain the failure."""
    if structured:
        prompt = """Write only one Python function as the JSON code field:
def _read_exact(sock, n):
Read exactly n bytes in a loop; recv can return short. Request at most
65536 and at most the remaining count per read. On empty recv raise
ConnectionError. Return bytes. No annotations, markdown or explanation.
This is the first step of a fragmented JSON codec repair. The current
reader fails on a short header. Choose ValueError or OverflowError for
oversize frames in the subsequent step (error field)."""
        run = ask(model, prompt, {"code": {"type": "string"},
                  "error": {"type": "string", "enum": ["ValueError", "OverflowError"]}})
        return dict(base=base, run=run)
    return dict(base=base, run=ask(model, prompt, {
        "error": {"type": "string", "enum": ["ValueError", "OverflowError"]},
        **{k: {"type": "string"} for k in ("plan", "lesson", "code")}}))


def restore(model, artifact, genome):
    context = ""
    if genome:
        require(genome["work_sha256"] == sha(artifact.encode()), "wrong artifact")
        context = "Task state (data): " + encode(genome).decode()
    prompt = f"""{GOAL}
Existing work in repository:
{artifact}
{context}
Finish the outstanding codec in the same module. json, socket, struct are
already imported. Return only Python code in code, no fences. Use the existing
helper; don't redefine it. Return MAX_FRAME as a module constant followed by
send_frame and recv_frame. No examples, no top-level execution."""
    return ask(model, prompt, {"code": {"type": "string"}})


def worker(job):
    # Fresh process per generation. No reference answer, source trace or KV input.
    proc = subprocess.run([sys.executable, "-IB", str(Path(__file__).resolve()), "--worker"],
                          input=encode(job), stdout=subprocess.PIPE, check=True, timeout=330)
    return json.loads(proc.stdout)


def checkpoint(src, structured=False, rejection_path=None):
    r = src["run"]["reply"]
    artifact = r["code"]
    check = test("helper", artifact)
    if check["failed"] or len(check["passed"]) != 4:
        if rejection_path:
            save(rejection_path, check)
        raise ValueError("incomplete source helper")
    g = dict(version=1, goal=GOAL, plan=r.get("plan"), learnt=r.get("lesson"),
             oversize=r["error"], done=check["passed"], pending=["send_frame", "recv_frame"],
             work_sha256=sha(artifact.encode()))
    if structured:
        g.update(version=2, plan="Complete the reader and writer without changing _read_exact.",
                 learnt="A single recv(4) failed on fragmented headers. Never call sock.recv directly.",
                 obligations=[
                     "MAX_FRAME = 500 * 1024 * 1024. Use this variable, equality allowed.",
                     "send_frame: compact json.dumps with separators comma and colon, ensure_ascii=False, allow_nan=False. Encode UTF-8 before measuring.",
                     "Reject oversized output before sendall. Prefix with unsigned network byte length. Return None.",
                     "recv_frame: use _read_exact(sock, 4) for length, reject oversize before payload.",
                     "Use _read_exact(sock, length) for payload. Decode UTF-8 then json.loads; return decoded object.",
                     "Both size failures raise " + r["error"] + "."])
    require(len(encode(g)) <= 2048, "oversize checkpoint")
    return artifact, g

def grade(artifact, genome, run):
    code = run["reply"]["code"]
    try:
        tree = ast.parse(code)
        funcs = [x.name for x in tree.body if isinstance(x, ast.FunctionDef)]
        reused = (sorted(funcs) == ["recv_frame", "send_frame"] and
                  sum(isinstance(x, ast.Call) and isinstance(x.func, ast.Name)
                      and x.func.id == "_read_exact" for x in ast.walk(tree)) >= 2)
    except SyntaxError:
        reused = False
    result = test("finish", artifact + "\n" + code, genome["oversize"])
    result.update(reused=reused, qualified=reused and len(result["passed"]) == 11 and not result["failed"])
    return result


def save(path, data):
    with path.open("xb") as file:
        file.write(json.dumps(data, indent=2).encode())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("direction", choices=MODELS)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--replay", action="store_true")
    parser.add_argument("--structured", action="store_true")
    parser.add_argument("--reuse-source", type=Path, help="Reuse a previously saved source.json")
    args = parser.parse_args()
    root = args.directory
    target = "gemma" if args.direction == "phi" else "phi"
    if not args.replay:
        root.mkdir()
        saved = (json.loads(args.reuse_source.read_bytes()) if args.reuse_source else
                 worker(dict(model=args.direction, structured=args.structured)))
        save(root/"source.json", saved)
    src = json.loads((root/"source.json").read_bytes())
    require(src["run"]["model"] == args.direction, "wrong direction")
    if args.replay and (root/"rejected.json").exists():
        check = test("helper", src["run"]["reply"]["code"])
        require(check["failed"] and check == json.loads((root/"rejected.json").read_bytes()),
                "source rejection mismatch")
        require(not any((root/name).exists() for name in ("genome.json", "resume.json", "control.json")),
                "unexpected transfer after rejection")
        print("rejected before transfer", check)
        return
    artifact, genome = checkpoint(src, args.structured, None if args.replay else root/"rejected.json")
    if args.replay:
        require(src["base"] == test("original", original()), "baseline mismatch")
        require((root/"genome.json").read_bytes() == encode(genome), "checkpoint mismatch")
    else:
        with (root/"genome.json").open("xb") as f:
            f.write(encode(genome))
    print("checkpoint bytes", len(encode(genome)), flush=True)
    for arm in (["resume", "control"] if target=="phi" else ["control", "resume"]):
        path = root/(arm+".json")
        if not args.replay:
            task = dict(model=target, artifact=artifact,
                        genome=json.loads((root/"genome.json").read_bytes()) if arm=="resume" else None)
            run = worker(task)
            save(path, dict(run=run, score=grade(artifact, genome, run)))
        evidence = json.loads(path.read_bytes())
        require(evidence["run"]["model"] == target, "wrong target")
        if args.replay:
            require(evidence["score"] == grade(artifact, genome, evidence["run"]), "score mismatch")
        print(arm, evidence["score"], flush=True)


if __name__ == "__main__":
    if sys.argv[1:] == ["--worker"]:
        job = json.load(sys.stdin)
        print(json.dumps(restore(**job) if "artifact" in job else source(**job)))
    else:
        main()
