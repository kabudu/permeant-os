"""EG04: distilled proposal text, never an instruction to execute."""
import argparse
import hashlib
import json
import random
import time
from pathlib import Path

from ember_generate import ACTIONS, TRAIN, EXTRA, REPHRASED, UNSEEN, split
from seed_mlx import verify

SEED = 4021
OUTPUT = ["\n", "."] + ACTIONS + "Resume Wait All then steps complete for evidence".split()
PHRASES = tuple(a+b for a, b in zip(TRAIN, EXTRA))
WORDS = OUTPUT + [":", ">"] + sorted((set(" ".join(sum(PHRASES, ())).split()) | {"and", "unknown"}) - set(OUTPUT))
ADAPTERS = ("q_proj", "k_proj", "v_proj", "o_proj")
LIMIT = 48
WAIT = "Wait for evidence."


def encode(prompt):
    ids = []
    for line in prompt.splitlines()[:-1]:
        action, text = line.split(": ")
        ids.extend([WORDS.index(action), WORDS.index(":")])
        ids.extend(WORDS.index(w) if w in WORDS else WORDS.index("unknown") for w in text.split())
        ids.append(0)
    return ids + [WORDS.index(">")]


def answer_ids(answer):
    return [OUTPUT.index(w) for w in answer[:-1].split()] + [1, 0]


def render(ids):
    if not ids or ids[-1] != 0:
        return None
    return " ".join(OUTPUT[i] for i in ids[:-1]).replace(" .", ".")


def make(plan, kind, phrases, rng):
    n = len(plan)
    cursor = {"open": 0, "partial": 1, "last": n-1, "done": n}.get(kind, rng.randrange(n))
    states = [int(i >= cursor) for i in range(n)]
    if kind == "gap":
        states[:2] = [1, 0]
    statuses = [rng.choice(phrases[s]) for s in states]
    j = rng.randrange(n)
    if kind == "missing":
        statuses[j] = ""
    elif kind == "uncertain":
        statuses[j] = rng.choice(phrases[2])
    elif kind == "conflict":
        statuses[j] += " and " + rng.choice(phrases[1-states[j]])
    elif kind == "unknown":
        statuses[j] = rng.choice(["opaque", "opaque opaque", "is opaque"])
    prompt = "".join(f"{a}: {s}\n" for a, s in zip(plan, statuses)) + ">"
    answer = WAIT
    if kind in ("open", "partial", "last", "done"):
        answer = "All steps complete." if cursor == n else "Resume " + " then ".join(plan[cursor:]) + "."
    return prompt, answer


KINDS = ["open", "partial", "last", "done", "gap", "missing", "uncertain", "conflict"]


def datasets():
    rng = random.Random(SEED)
    held = list(split(False)[1][:8])
    for n in (2, 4):
        while sum(len(p) == n for p in held) < 8:
            plan = tuple(rng.sample(ACTIONS, n))
            if plan not in held:
                held.append(plan)
    train = []
    while len(train) < 1536:
        plan = tuple(rng.sample(ACTIONS, rng.choice([2, 3, 3, 4])))
        if plan not in held:
            kind = rng.choice(KINDS + ["unknown", "open", "partial", "last"])
            train.append(make(plan, kind, PHRASES, rng))
    test = []
    for group, phrases in zip(("familiar", "rephrased", "unseen"), (TRAIN, REPHRASED, UNSEEN)):
        for plan in held:
            for kind in KINDS:
                test.append([group, kind, *make(plan, kind, phrases, rng)])
    return train, test


def train_model(snapshot, directory):
    import mlx.core as mx
    import mlx.nn as nn
    import mlx.optimizers as optim
    from mlx_lm import load
    from mlx_lm.tuner.lora import LoRALinear
    from mlx.utils import tree_flatten

    verify(snapshot)
    directory.mkdir(exist_ok=False)
    start = time.monotonic()
    mx.random.seed(SEED)
    teacher, tokenizer = load(str(snapshot))
    teacher.eval()
    def single(w):
        ids = tokenizer.encode(w if w in ("\n", ".", ":", ">") else " "+w, add_special_tokens=False)
        if len(ids) != 1:
            raise ValueError(w)
        return ids[0]

    vocab = mx.array([single(w) for w in WORDS])
    table = teacher.model.embed_tokens.weight[vocab]
    training, test = datasets()
    seq, masks = [], []
    for prompt, answer in training:
        p, a = encode(prompt), answer_ids(answer)
        row = p+a
        assert len(row) <= LIMIT+1
        seq.append(row + [0]*(LIMIT+1-len(row)))
        masks.append([int(len(p)-1 <= j < len(row)-1) for j in range(LIMIT)])
    seq = mx.array(seq)
    masks = mx.array(masks)
    soft = []
    for i in range(0, len(training), 16):
        h = teacher.model(vocab[seq[i:i+16, :-1]])
        logits = (h @ table[:len(OUTPUT)].T).astype(mx.float32)
        soft.append(mx.softmax(logits / 2, axis=-1))
        mx.eval(soft[-1])
    soft = mx.concatenate(soft)
    mx.eval(soft, table)
    teacher_s = time.monotonic()-start
    print("teacher seconds", teacher_s, flush=True)

    class Student(nn.Module):
        def __init__(self):
            super().__init__()
            self.body = teacher.model
            self.body.layers = self.body.layers[:3]
            self.body.embed_tokens.weight = table
            self.body.norm = nn.RMSNorm(896, eps=1e-6)
            self.body.freeze()
            for layer in self.body.layers:
                for name in ADAPTERS:
                    base = getattr(layer.self_attn, name)
                    setattr(layer.self_attn, name, LoRALinear.from_base(base, r=32, scale=2.0))
            self.head = nn.Linear(896, len(OUTPUT), bias=False)

        def __call__(self, x):
            return self.head(self.body(x).astype(mx.float32))

    student = Student()
    del teacher
    student.train()
    optimizer = optim.AdamW(learning_rate=0.00035, weight_decay=0.01)

    def loss(net, rows, mask, dist):
        logits = net(rows[:, :-1])
        hard = nn.losses.cross_entropy(logits, rows[:, 1:])
        kd = -(dist * nn.log_softmax(logits / 2, axis=-1)).sum(axis=-1)
        return ((0.9*hard + 0.1*kd)*mask).sum()/mask.sum()

    grad = nn.value_and_grad(student, loss)
    order = list(range(len(training)))
    rng = random.Random(SEED)
    trainable = sum(t.size for _, t in tree_flatten(student.trainable_parameters()))
    if trainable > 1000000:
        raise ValueError("unexpected unfrozen weights")
    for epoch in range(10):
        if epoch == 8:
            optimizer.learning_rate = 0.0001
        rng.shuffle(order)
        for i in range(0, len(order), 32):
            ix = mx.array(order[i:i+32])
            value, grads = grad(student, seq[ix], masks[ix], soft[ix])
            optimizer.update(student, grads)
            mx.eval(student.parameters(), optimizer.state, value)
        print(epoch+1, value.item(), round(time.monotonic()-start, 2), flush=True)
    student.eval()
    for layer in student.body.layers:
        for name in ADAPTERS:
            setattr(layer.self_attn, name, getattr(layer.self_attn, name).fuse())
    student.set_dtype(mx.bfloat16)
    params = {k.replace("body.", "model."): v for k, v in tree_flatten(student.parameters())}
    path = directory / "student.safetensors"
    mx.save_safetensors(str(path), params)
    report = dict(seed=SEED, trainable=trainable, parameters=sum(t.size for t in params.values()),
                  seconds=time.monotonic()-start, teacher_s=teacher_s, peak_bytes=mx.get_peak_memory(),
                  sha256=hashlib.sha256(path.read_bytes()).hexdigest(), vocab=WORDS)
    print(report, flush=True)
    for i in range(0, len(test), 32):
        batch = test[i:i+32]
        prompts = [encode(row[2]) for row in batch]
        generated = [[] for _ in batch]
        for _ in range(12):
            x = [p+g for p, g in zip(prompts, generated)]
            ids = mx.array([row+[0]*(LIMIT-len(row)) for row in x])
            logits = student(ids)[mx.arange(len(batch)), mx.array([len(row)-1 for row in x])]
            for g, token in zip(generated, logits.argmax(axis=-1).tolist()):
                if not g or g[-1] != 0:
                    g.append(token)
            if all(g[-1]==0 for g in generated):
                break
        for row, g in zip(batch, generated):
            row.append(render(g))
    (directory/"report.json").write_text(json.dumps(dict(report, cases=test)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    train_model(args.snapshot, args.directory)
