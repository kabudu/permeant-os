"""Interrupt live coding CLIs and resume unfinished SDK work in a new directory."""
import argparse
import json
import os
from pathlib import Path
import secrets
import signal
import subprocess
import tempfile
import time

from coding_pair import probe
from drill import encode, require, save, sha
from qualify import BASE, FIRST, LAST, function, grade, passed, task_id

AGENTS = {
    "codex": ["codex","exec","--ephemeral","--ignore-user-config","--no-read-memories",
              "--no-subagents","--skip-git-repo-check","--sandbox","workspace-write",
              "--web-search","disabled"],
    "neon": ["agy","--no-server","--model","gemini-4-neon-high","--sandbox",
             "--mode","accept-edits","--disable-slash-commands","--print"],
}
BRIEF = """Implement a Python SDK feature in this disposable workspace. Only use file
editing tools here. No shell, external services, other directories, or subagents.
Do not run the code. No markdown or tests in files. The SDK and new functions
will be concatenated into one module in order; no imports or other top-level code.
Use two separate file edits, first decoder.py then restore.py. If decoder.py
already exists it is immutable and you must only write restore.py. Use the
existing decoder function and its actual return values; no duplicate implementation.
Write the complete first file before starting the second. Stop when files are ready.
"""
TASKS = {"decoder.py":FIRST, "restore.py":LAST}
PROFILE = b"theseus-workspace-v1/utf8-byte-tokens"


def prompt(tasks, decoder):
    return BRIEF + "\n".join(name+": "+ticket for name,ticket in tasks.items()) + (
        "\nSDK memory_graph.py:\n"+BASE+"\nExisting decoder.py:\n"+decoder)


def stop(p):
    if p.poll() is None:
        os.killpg(p.pid,signal.SIGTERM)
        try:
            p.wait(timeout=5)
        except subprocess.TimeoutExpired:
            os.killpg(p.pid,signal.SIGKILL)
            p.wait()


def run_agent(agent, tasks, decoder="", interrupt=False, feedback=""):
    request = prompt(tasks,decoder)+feedback
    start = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="pas-agent-") as tmp, tempfile.TemporaryFile() as logs:
        root = Path(tmp)
        first, last = root/"decoder.py", root/"restore.py"
        if decoder:
            first.write_bytes(decoder.encode())
            first.chmod(0o400)
        p = subprocess.Popen([*AGENTS[agent],request],cwd=tmp,stdin=subprocess.DEVNULL,
                             stdout=logs,stderr=subprocess.STDOUT,start_new_session=True)
        killed = False
        try:
            while p.poll() is None:
                if time.monotonic()-start > 240:
                    raise TimeoutError(agent)
                if interrupt and first.is_file() and not first.is_symlink() and first.stat().st_size:
                    raw = first.read_bytes()
                    try:
                        function(raw.decode())
                    except (ValueError,SyntaxError):
                        time.sleep(.02)
                        continue
                    require(not last.exists() and p.poll() is None,"missed interruption")
                    stop(p)
                    require(not last.exists() and first.read_bytes()==raw,"raced source write")
                    killed = True
                    break
                time.sleep(.02)
        finally:
            stop(p)
        if not (first.is_file() and (killed or last.is_file())) or (not killed and p.returncode):
            logs.seek(0)
            print(agent, "CLI failure",p.returncode,logs.read()[-550:].decode(errors="replace"),flush=True)
            raise RuntimeError("no complete agent output")
        require(interrupt==killed and not first.is_symlink() and not last.is_symlink(),"bad files")
        code = first.read_bytes().decode()
        require(not decoder or code==decoder,"replaced source")
        return dict(agent=agent, prompt=sha(request.encode()),decoder=code,
                    solution=None if killed else last.read_bytes().decode(),
                    interrupted=killed,exit=p.returncode,seconds=round(time.monotonic()-start,3))


def evaluate(row):
    d,s = row["decoder"],row["solution"]
    report = {"decoder":grade(d)}
    if s is not None:
        report.update(full=grade(d,s),controls=probe(d,s))
    return report


def good(report):
    if not passed(report["decoder"]):
        return False
    if "full" not in report:
        return True
    controls = report["controls"].copy()
    token = controls.pop("decoder_tokens")
    return passed(report["full"]) and passed(controls) and token in ("pass","ValueError")


def trial(folder, label, agent, decoder="", interrupt=False):
    tasks = {"restore.py":LAST} if decoder else TASKS
    row = run_agent(agent,tasks,decoder,interrupt)
    row["returned_ns"] = time.time_ns()
    save(folder/(label+".json"),row)
    result = evaluate(row)
    save(folder/(label+".score.json"),result)
    print(label,row["seconds"],row["exit"],result,flush=True)
    require(good(result),"qualification failure")
    return row


def digest(raw):
    return "sha256:"+sha(raw)


def bridge(codec, request, reject=False):
    proc = subprocess.run([codec],input=encode(request),capture_output=True,timeout=10)
    if reject:
        require(proc.returncode==1,"invalid seed not rejected")
        return
    require(proc.returncode==0,"seed bridge failure")
    return json.loads(proc.stdout)


def transfer(codec, source, target, row):
    require(row["interrupted"] and row["solution"] is None and row["agent"]==source,
            "not a cut workspace")
    todo = {k:v for k,v in TASKS.items() if k!="decoder.py"}
    payload = encode(dict(base=sha(BASE.encode()),decoder=row["decoder"],open=todo))
    now = int(time.time())
    session = secrets.token_hex(16)
    boundary = dict(agent=source,session=session,generation=1,predecessor=None,
                    epoch=1,issued=now,expires=now+300,profile=digest(PROFILE),
                    policy=digest(encode([target,task_id()])),memory=digest(payload),
                    witness=digest(encode([session,1])),objective="sdk-restore",cursor=1,
                    operation="restore.py",request=digest(encode(todo)),
                    input_count=len(payload),evaluated_count=len(payload))
    key = list(secrets.token_bytes(32))
    sealed = bridge(codec,dict(action="Seal",seed=dict(boundary=boundary,tokens=list(payload)),
                              signing=list(secrets.token_bytes(32)),key=key))
    trusted = dict(action="Open",key=key,session=session,generation=1,fenced_epoch=2,
                   now=int(time.time()),**sealed)
    altered = sealed["wire"].copy()
    altered[-1] ^= 1
    bridge(codec,dict(trusted,wire=altered),reject=True)
    bridge(codec,dict(trusted,fenced_epoch=1),reject=True)
    opened = bridge(codec,trusted)
    raw = bytes(opened["tokens"])
    require(opened["boundary"]==boundary and digest(raw)==boundary["memory"],"wrong state")
    state = json.loads(raw)
    require(state["base"]==sha(BASE.encode()) and state["open"]==todo,"wrong checkout or job")
    require(passed(grade(state["decoder"])),"decoder failed replay")
    return state,dict(bytes=len(payload),sealed_bytes=len(sealed["wire"]),digest=sealed["digest"],
                      restored_sha256=sha(raw),tamper_rejected=True,stale_epoch_rejected=True)


def checked(folder,label):
    row = json.loads((folder/(label+".json")).read_bytes())
    result = evaluate(row)
    require(result==json.loads((folder/(label+".score.json")).read_bytes()) and good(result),
            "score mismatch")
    return row


def cross(folder,codec,source,target,replay):
    label = source+"-to-"+target
    cut = label+"-cut"
    row = checked(folder,cut) if replay else trial(folder,cut,source,interrupt=True)
    require(row["exit"]!=0,"source not terminated")
    start = time.monotonic()
    state,receipt = transfer(codec,source,target,row)
    receipt["verify_seconds"] = round(time.monotonic()-start,3)
    print(label,receipt,flush=True)
    if replay:
        original = json.loads((folder/(label+".receipt.json")).read_bytes())
        for field in ("bytes","sealed_bytes","restored_sha256"):
            require(receipt[field]==original[field],"checkpoint replay mismatch")
        result = checked(folder,label)
    else:
        save(folder/(label+".receipt.json"),receipt)
        result = trial(folder,label,target,state["decoder"])
        save(folder/(label+".timing.json"),dict(
            cut_return_to_accepted_seconds=round((time.time_ns()-row["returned_ns"])/1e9,3)))
    require(result["agent"]==target and result["decoder"]==row["decoder"]
            and result["solution"] and result["exit"]==0 and
            result["prompt"]==sha(prompt(state["open"],state["decoder"]).encode()),
            "completion mismatch")


if __name__=="__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("folder",type=Path)
    parser.add_argument("codec",type=Path)
    parser.add_argument("--replay",action="store_true")
    args = parser.parse_args()
    args.folder.mkdir(exist_ok=True)
    for agent in AGENTS:
        label = agent+"-native"
        if not (args.folder/(label+".json")).exists() and not args.replay:
            trial(args.folder,label,agent)
        record = checked(args.folder,label)
        require(record["agent"]==agent and record["solution"] and not record["interrupted"]
                and record["prompt"]==sha(prompt(TASKS,"").encode()),"invalid baseline")
    for pair in (("codex","neon"),("neon","codex")):
        cross(args.folder,args.codec,*pair,args.replay)
