"""Only inject loss and verify results. Native service owns both launches."""
import json
import os
from pathlib import Path
import select
import shutil
import signal
import subprocess as sp
import sys
import tempfile
import time

from agents import AGENTS, BASE, TASKS, evaluate, good, prompt, require, save, sha


def run(cli, folder, source):
    target, = set(AGENTS)-{source}
    path = folder / (source+".json")
    require(not path.exists(), "preserve previous evidence")
    with tempfile.TemporaryDirectory(prefix="autonomous-sdk-") as tmp:
        root = Path(tmp).resolve()
        repo = root/"source"
        repo.mkdir()
        (repo/"memory_graph.py").write_text(BASE)
        git = ["git","-c","user.name=Fixture","-c","user.email=fixture@example.invalid",
               "-c","core.hooksPath=/dev/null","-c","commit.gpgsign=false"]
        for args in (["init","-q"],["add","memory_graph.py"],["commit","-qm","SDK"],
                     ["clone","--no-hardlinks","-q",".","../standby"]):
            sp.run(git+args,cwd=repo,check=True)
        sp.run([cli,"workspace","keygen","key"],cwd=root,check=True)
        config = dict(repo="source", standby="standby", output=".", state="state", key="key",
                      source=source, replacement=target, task=prompt(TASKS,""), files=list(TASKS),
                      codex=shutil.which("codex"), neon=shutil.which("agy"))
        job = root/"job.json"
        job.write_text(json.dumps(config))
        job.chmod(0o600)
        cmd = [cli,"seed-recover","--workspace","--watch","--config","job.json"]
        proc = sp.Popen(cmd,cwd=root,stdout=sp.PIPE,stdin=sp.DEVNULL,bufsize=0)
        events = []
        start = time.monotonic()
        cut = None
        try:
            while True:
                require(select.select([proc.stdout],[],[],300)[0],"service timeout")
                line = proc.stdout.readline()
                if not line:
                    break
                data = json.loads(line)
                event = data["event"]
                print(source,event,flush=True)
                now = time.monotonic()
                if event=="checkpoint":
                    require(cut is None and len(events)==1 and events[0]["agent"]==source,"bad cut")
                    original = (repo/"decoder.py").read_bytes()
                    require(original and not (repo/"restore.py").exists(),"not unfinished")
                    pid = events[0]["pid"]
                    require(os.getpgid(pid)==pid, "not isolated")
                    cut = time.monotonic()
                    os.killpg(pid,signal.SIGKILL)
                if event=="restored":
                    checkout = Path(data.pop("checkout"))
                    require(checkout.parent==root and checkout.name.startswith("recovered-"),"bad path")
                data["at_ms"]=round((now-start)*1000)
                events.append(data)
            require(proc.wait(timeout=10)==0,"service failure")
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=15)
        require([e["event"] for e in events]==["started","checkpoint","source_lost","restored",
                                              "started","replacement_finished"],"unexpected lifecycle")
        require(events[-2]["agent"]==target and not (repo/"restore.py").exists(),"wrong writer")
        require((checkout/"decoder.py").read_bytes()==original and
                (checkout/"memory_graph.py").read_text()==BASE,"source changed")
        row = dict(source=source,target=target,events=events,cut_ms=round((cut-start)*1000),
                   original_sha256=sha(original),decoder=original.decode(),
                   solution=(checkout/"restore.py").read_text())
        row["scores"]=evaluate(row)
        row["accepted_ms"]=round((time.monotonic()-cut)*1000)
        save(path,row)
        print(events,row["accepted_ms"],row["scores"],flush=True)
        require(good(row["scores"]),"incomplete work")
        repeat=sp.run(cmd,cwd=root,capture_output=True,timeout=10)
        require(repeat.returncode!=0 and b"refusing replay" in repeat.stderr,"duplicate launch")


if __name__=="__main__":
    folder=Path(sys.argv[2])
    if sys.argv[1]=="--replay":
        for agent in AGENTS:
            row=json.loads((folder/(agent+".json")).read_bytes())
            require(sha(row["decoder"].encode())==row["original_sha256"] and
                    evaluate(row)==row["scores"] and good(row["scores"]),"replay mismatch")
            print(agent,"verified")
    else:
        folder.mkdir(exist_ok=True)
        run(str(Path(sys.argv[1]).resolve()),folder,sys.argv[3])
