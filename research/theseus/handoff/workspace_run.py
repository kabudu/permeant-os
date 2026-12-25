"""Run live coding CLIs through the native Git watcher, or replay their scores."""
import json
from pathlib import Path
import select
import subprocess as sp
import sys
import tempfile
import time

from agents import AGENTS, BASE, TASKS, evaluate, good, prompt, require, save, sha, stop


def event(watcher):
    require(select.select([watcher.stdout], [], [], 240)[0], "no checkpoint")
    return json.loads(watcher.stdout.readline())


def cross(cli, out, source, target):
    with tempfile.TemporaryDirectory(prefix="workspace-proof-") as tmp:
        root = Path(tmp)
        repo = root/"source"
        repo.mkdir()
        (repo/"memory_graph.py").write_text(BASE)
        git = ["git","-c","user.name=Fixture","-c","user.email=fixture@example.invalid",
               "-c","core.hooksPath=/dev/null","-c","commit.gpgsign=false"]
        for args in (["init","-q"],["add","memory_graph.py"],["commit","-qm","SDK"],
                     ["clone","--no-hardlinks","-q",".","../standby"]):
            sp.run(git+args,cwd=repo,check=True)
        cmd = [cli,"workspace"]
        sp.run(cmd+["keygen","key"],cwd=root,check=True)
        options = ["--state","checkpoints","--key","key"]
        task = prompt(TASKS,"")
        watcher = sp.Popen(cmd+["watch","--repo","source",*options,"--task",task,
                               "--interval-ms","80",*TASKS],cwd=root,stdout=sp.PIPE,
                           start_new_session=True)
        try:
            event(watcher)
            p = sp.Popen(AGENTS[source]+[task],cwd=repo,stdin=sp.DEVNULL,
                         stdout=sp.DEVNULL,stderr=sp.DEVNULL,start_new_session=True)
            try:
                checkpoint = event(watcher)
                require(p.poll() is None,"missed interruption")
            finally:
                stop(p)
        finally:
            stop(watcher)
        require(p.returncode and not (repo/"restore.py").exists(),"not interrupted")
        before = sha((repo/"decoder.py").read_bytes())
        repo.rename(root/"offline")
        start = time.monotonic()
        result = json.loads(sp.check_output(cmd+["restore","--repo","standby",*options,
                                                "--into","."],cwd=root))
        restored = time.monotonic()-start
        dest = Path(result["checkout"])
        data = (dest/"decoder.py").read_bytes()
        require(sha(data)==before and result["task"]==task and not (dest/"restore.py").exists(),
                "unexpected restored state")
        print(source,"cut",p.returncode,checkpoint,"restored",restored,flush=True)
        request = result["task"]+data.decode()
        sp.run(AGENTS[target]+[request],cwd=dest,stdin=sp.DEVNULL,stdout=sp.DEVNULL,
               stderr=sp.DEVNULL,check=True,timeout=240)
        require((dest/"decoder.py").read_bytes()==data and (dest/"memory_graph.py").read_text()==BASE,
                "existing work changed")
        row = dict(source=source,target=target,exit=p.returncode,checkpoint=checkpoint,
                   decoder=data.decode(),original_sha256=before,solution=(dest/"restore.py").read_text(),
                   restore_seconds=round(restored,3))
        scores = evaluate(row)
        row.update(scores=scores,accepted_seconds=round(time.monotonic()-start,3))
        save(out/(source+".json"),row)
        print(source,target,scores,flush=True)
        require(good(scores),"incomplete task")


if __name__=="__main__":
    out = Path(sys.argv[2])
    if sys.argv[1]=="--replay":
        for agent in AGENTS:
            row = json.loads((out/(agent+".json")).read_bytes())
            require(row["exit"]!=0 and sha(row["decoder"].encode())==row["original_sha256"]
                    and evaluate(row)==row["scores"] and good(row["scores"]),"failed replay")
            print(agent,"verified")
    else:
        out.mkdir(exist_ok=True)
        source,target = sys.argv[3:5]
        require(source!=target and not (out/(source+".json")).exists(),"invalid run")
        cross(str(Path(sys.argv[1]).resolve()),out,source,target)
