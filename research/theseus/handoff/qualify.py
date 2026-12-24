"""Paired native qualification and cross-model SDK restoration."""
import ast
import json
from pathlib import Path
import subprocess
import sys
import textwrap

from drill import HERE, SDK, MODELS, ask, encode, require, save, sha, test

REV = "32f3e8ecf65426fc3306969496342d504bfa13f3"
PINS = {"qwen": REV, **{key: MODELS[key][1] for key in ("gemma", "phi")}}
BASE = SDK.with_name("memory_graph.py").read_text()
FIRST = """Add one standalone Python function to the SDK. Choose a descriptive
function name. Arguments (token_ids, chat_state) where token_ids is a list
and chat_state contains lists roles and turn_boundaries. Return a list of
(role, list of tokens) tuples in original order. Raise ValueError for any
invalid data: each token must be an unsigned 32-bit integer, each boundary
an integer (booleans are NOT integers here). There must be len(roles)+1
boundaries, nondecreasing from 0 to len(token_ids) inclusive. Allow empty
turns and no turns. Roles only system, user, assistant, tool. No mutation."""
LAST = """Add one standalone Python function restore_graph(header) for SDK
metadata. Return an independent AgentMemoryGraph preserving the template,
roles, empty turns and tokens. Use the existing standalone turn decoder
below on header['token_ids'] and header['chat_state'] and use its returned
list of (role, tokens) tuples. Require block_size 256, correct seq_len,
correct chat_state.template_hash and exact block_hashes including the
last partial block. Raise ValueError on inconsistency. Input has the keys
shown in serialize_metadata_header. Do not mutate it or redefine the decoder."""
RULE = """Return only the new Python function, without markdown, tests or imports.
Existing imports: hashlib, json, time. No type annotations needed."""


def qwen():
    import mlx.core as mx
    from mlx_lm import load, generate
    mx.random.seed(312)
    snapshot = Path.home()/".cache/huggingface/hub/models--mlx-community--Qwen3.5-4B-MLX-4bit/snapshots"/REV
    model, tokenizer = load(str(snapshot))
    prompt = tokenizer.apply_chat_template([dict(role="user",content=sys.stdin.read())],
                                          tokenize=False,add_generation_prompt=True,
                                          enable_thinking=False)
    print(generate(model,tokenizer,prompt=prompt,max_tokens=1100,verbose=False))


def infer(model, prompt):
    if model in MODELS:
        return ask(model,prompt,{"code":{"type":"string"}})["reply"]["code"]
    return subprocess.check_output([sys.executable,"-B",__file__,"--qwen"],
                                   input=prompt,text=True,timeout=240)


def function(code):
    code = textwrap.dedent(code.strip().removeprefix("```python").removeprefix("```").removesuffix("```").strip())
    fn, = ast.parse(code).body
    require(isinstance(fn,ast.FunctionDef) and not fn.decorator_list,"not one function")
    return code,fn.name


def grade(decoder, extension=""):
    code,name = function(decoder)
    require(name not in ("restore_graph","AgentMemoryGraph","json","hashlib","time"),"collision")
    stage = "helper"
    if extension:
        tail,entry = function(extension)
        require(entry=="restore_graph","wrong entry")
        code += "\n\n"+tail
        stage = "full"
    report = test(stage,BASE+"\n\n"+code,name,harness="qualify_checks.py")
    require(len(report)==(22 if extension else 14),"incomplete tests")
    return report


def passed(report):
    return bool(report) and all(status=="pass" for status in report.values())


def solve(root, model, decoder, replay, *, pins=PINS, generate=infer, context=""):
    prompt = (LAST+"\n"+BASE+"\n"+decoder if decoder else FIRST)+"\n"+context+RULE
    root.mkdir(exist_ok=True)
    for attempt in range(2):
        path = root/f"{attempt}.json"
        if not replay:
            save(path,dict(model=pins[model],prompt=sha(prompt.encode()),code=generate(model,prompt)))
        row = json.loads(path.read_bytes())
        require(row["model"]==pins[model] and row["prompt"]==sha(prompt.encode()),"changed input")
        try:
            code,_ = function(row["code"])
            report = grade(decoder,code) if decoder else grade(code)
        except (ValueError,SyntaxError,subprocess.CalledProcessError) as exc:
            code,report = "",{"load":type(exc).__name__}
        print(root.name,attempt,sum(s=="pass" for s in report.values()),"failed",
              [k for k,v in report.items() if v!="pass"],flush=True)
        if not replay:
            save(root/f"score-{attempt}.json",report)
        else:
            require(report==json.loads((root/f"score-{attempt}.json").read_bytes()),"score mismatch")
        if passed(report):
            return code
        prompt += "\nPrevious response:\n"+row["code"]+"\nTest failures: "+str(
            {k:v for k,v in report.items() if v!="pass"})+"\nCorrect the function."
    return None


def eligible(record,model,pins=PINS):
    return (model in pins and record.get("model")==pins[model]
            and record.get("task")==task_id() and record.get("qualified") is True)


def task_id():
    return sha(encode([FIRST,LAST,RULE,BASE,(HERE/"qualify_checks.py").read_text()]))


def main(root,replay,extend=False):
    if not replay and not extend:
        root.mkdir()
    records = {}
    seeds = {}
    for model,pin in PINS.items():
        reuse = replay or (extend and model!="phi")
        decoder = solve(root/(model+"-decoder"),model,None,reuse)
        if decoder:
            seed = encode(dict(base=sha(BASE.encode()),decoder=decoder,issue=LAST))
            path = root/(model+".seed")
            if not reuse:
                with path.open("xb") as f:
                    f.write(seed)
            require(path.read_bytes()==seed,"checkpoint changed")
            seeds[model] = path
        done = decoder and solve(root/(model+"-native"),model,decoder,reuse)
        records[model] = dict(model=pin,task=task_id(),qualified=bool(done))
    print("qualified", [m for m,r in records.items() if eligible(r,m)],flush=True)
    attempts = successes = 0
    for source,path in seeds.items():
        if not eligible(records[source],source):
            continue
        for target,record in records.items():
            if source==target or not eligible(record,target):
                continue
            data = json.loads(path.read_bytes())
            require(data["issue"]==LAST and data["base"]==sha(BASE.encode()),"wrong base")
            decoder = data["decoder"]
            require(passed(grade(decoder)),"source failed replay")
            print(source,"to",target,path.stat().st_size,"bytes",flush=True)
            attempts += 1
            result = solve(root/(source+"-to-"+target),target,decoder,replay)
            successes += bool(result)
    print("completed",successes,"of",attempts,"attempted" if attempts else "— no eligible pair")
    return attempts>=2 and successes==attempts


if __name__=="__main__":
    if sys.argv[1]=="--qwen":
        qwen()
    else:
        sys.exit(not main(Path(sys.argv[1]),"--replay" in sys.argv,"--extend" in sys.argv))
