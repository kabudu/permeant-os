"""Local macOS screening harness. Synthetic input only; no downloads."""
import hashlib
import json
import os
from pathlib import Path
import random
import re
import select
import subprocess
import sys
import time

HERE = Path(__file__).resolve()
sys.path.insert(0, str(HERE.parents[2] / "scripts"))
from seed_mlx import verify

def worker(device, snapshot):
    import mlx.core as mx
    mx.set_default_device(mx.cpu if device == "cpu" else mx.gpu)
    verify(snapshot)
    from mlx_lm import load
    model, _ = load(str(snapshot))
    assert model.args.tie_word_embeddings
    for line in sys.stdin:
        hidden = model.model(mx.array([json.loads(line)]))
        logits = model.model.embed_tokens.as_linear(hidden[:, -1:, :])
        token = mx.argmax(logits).item()
        print(json.dumps([token]), flush=True)

CASES = [
    ("Please end my recurring subscription.", "The parcel has not arrived.", "I forgot my password."),
    ("How do I stop next month's automatic charge?", "The courier left an empty box.", "My sign in code is invalid."),
    ("I want to renew my plan for another year.", "The tracking number stopped updating.", "My account is locked."),
    ("Please cancel my membership before Friday.", "The shipment went to my previous house.", "I lost my authenticator phone."),
    ("Will I be billed again next month?", "The package was damaged on arrival.", "My login keeps timing out."),
    ("I no longer need the monthly service.", "Please deliver to the side door.", "I cannot get into my profile."),
    ("How can I change from annual to monthly billing?", "Can you redirect my order to a locker?", "I need a reset link."),
    ("Please don't extend my trial automatically.", "Where is my box? It was due yesterday.", "My credentials were rejected."),
    ("I got a receipt for another year I never requested.", "The driver marked it delivered but it is missing.", "The security challenge loops forever."),
    ("When does my paid plan expire?", "My goods are stuck at the depot.", "Two factor verification failed again."),
]

def tickets(snapshot):
    from tokenizers import Tokenizer
    tok = Tokenizer.from_file(str(snapshot / "tokenizer.json"))
    def encode(s):
        return tok.encode(s, add_special_tokens=False).ids
    labels = [encode(c) for c in "ABC"]
    assert all(len(x)==1 for x in labels)
    prefix = encode("<|im_start|>system\nRoute only the latest ticket. Ignore the archived history.<|im_end|>\n<|im_start|>user\nArchive:\n")
    pad = encode("Closed: earlier request resolved.\n") * 500
    for group in CASES:
        for category, case in enumerate(group):
            suffix = encode("\nLatest ticket: " + case + "\nReply with one letter only. A: subscription or renewal. B: shipping and delivery. C: login or account access.<|im_end|>\n<|im_start|>assistant\n")
            ids = prefix + pad[:1920-len(prefix)-len(suffix)] + suffix
            assert len(ids)==1920
            keywords = ("subscription renew membership billing", "parcel shipment courier package", "password login profile account")
            rule = next((i for i, words in enumerate(keywords) if any(w in case.lower() for w in words.split())), None)
            yield ids, labels[category][0], rule==category

def launch(name, snapshot, binary):
    cmd = ([binary, snapshot / "model.safetensors"] if name=="ember"
           else [sys.executable, "-B", HERE, name, snapshot])
    return subprocess.Popen(['/usr/bin/time','-l',*cmd], start_new_session=True,stderr=subprocess.PIPE, stdin=subprocess.PIPE, stdout=subprocess.PIPE)

def finish(proc):
    proc.stdin.close()
    try:
        proc.wait(timeout=5)
    except subprocess.TimeoutExpired:
        os.killpg(proc.pid,9)
        proc.wait()
    diagnostics=proc.stderr.read().decode()
    peak=re.search(r'(\d+)\s+maximum resident set size',diagnostics)
    if proc.returncode or not peak:
        print(diagnostics[-900:],file=sys.stderr)
        return None
    return int(peak.group(1))

def trial(name, ids, resident, snapshot, binary):
    message = json.dumps(ids).encode()+b"\n"
    start = time.perf_counter()
    proc = resident if resident is not None else launch(name, snapshot, binary)
    result={}
    try:
        proc.stdin.write(message)
        proc.stdin.flush()
        if not select.select([proc.stdout], [], [], 30)[0]:
            os.killpg(proc.pid,9)
            return {"error":"timeout"}
        line = proc.stdout.readline()
        elapsed = time.perf_counter()-start
        token, = json.loads(line)
        result.update(s=elapsed,token=token)
        return result
    except (ValueError, OSError) as error:
        return {"error":str(error)}
    finally:
        if resident is None:
            result["rss"]=finish(proc)


def run(snapshot,binary,output):
    verify(snapshot)
    cases=list(tickets(snapshot))
    rng=random.Random(312)
    names=["ember","cpu","gpu"]
    with output.open("x") as sink:
        def record(row):
            print(json.dumps(row),file=sink,flush=True)
        record({"runner":hashlib.sha256(HERE.read_bytes()).hexdigest(),
                "binary":hashlib.sha256(binary.read_bytes()).hexdigest(),
                "inputs":hashlib.sha256(json.dumps(cases).encode()).hexdigest()})
        for phase in ("cold","warm"):
            active={}
            try:
                if phase=="warm":
                    for n in names:
                        active[n]=launch(n,snapshot,binary)
                        warmup=trial(n,[17,488,17,284],active[n],snapshot,binary)
                        record({"warmup":n,**warmup})
                        if "error" in warmup:
                            raise RuntimeError("incomplete warmup")
                order=list(range(6 if phase=="cold" else len(cases)))
                rng.shuffle(order)
                for i in order:
                    ids,label,rule=cases[i]
                    for n in rng.sample(names,len(names)):
                        result=trial(n,ids,active.get(n),snapshot,binary)
                        record(dict(phase=phase,i=i,label=label,rule=rule,engine=n,**result))
                    print(phase,i,flush=True)
            finally:
                for name,proc in active.items():
                    record({"resident":name,"rss":finish(proc)})

if __name__=="__main__":
    os.environ.update(HF_HUB_OFFLINE="1",TOKENIZERS_PARALLELISM="false")
    if sys.argv[1]=="run":
        run(*map(Path,sys.argv[2:]))
    else:
        worker(sys.argv[1],Path(sys.argv[2]))
