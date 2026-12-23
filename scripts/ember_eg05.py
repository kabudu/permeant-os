"""EG05: learned status interpretation and ordered copying. Offline only."""
import argparse
import hashlib
import json
import random
import re
import time
from pathlib import Path

from ember_eg04 import ACTIONS, ADAPTERS, KINDS, PHRASES, WAIT, datasets, make
from seed_mlx import verify

SEED = 5021
LIMIT = 48
NEW = (("successfully closed", "resolved", "has concluded"),
       ("not yet begun", "awaiting execution", "scheduled"),
       ("under investigation", "confirmation absent", "outcome contested"))


def examples():
    extra = (("completed", "executed", "successful", "closed", "ended", "passed", "processed"),
             ("awaiting", "unstarted", "scheduled later", "yet to start", "not begun", "deferred"),
             ("unknown", "ambivalent", "unverified", "not validated", "in doubt", "lost", ""))
    pools = [a+b for a, b in zip(PHRASES, extra)]
    rows = [(s, i) for i, pool in enumerate(pools) for s in pool]
    rows.extend((a+" and "+b, 2) for i in (0, 1) for a in pools[i] for b in pools[1-i])
    return rows


def fixtures():
    cases = datasets()[1]
    rng = random.Random(SEED)
    for n in (5, 6, 8, 12):
        for _ in range(6):
            plan = rng.sample(ACTIONS, n)
            for name, phrases in (("long", PHRASES), ("novel", NEW)):
                for kind in KINDS:
                    cases.append([name, kind, *make(plan, kind, phrases, rng)])
    return cases


def encode(text, vocab):
    ids = []
    for word in text.split():
        rest = " " + word
        while rest:
            n = len(rest)
            while n and rest[:n] not in vocab:
                n -= 1
            if not n:
                raise ValueError("unsupported input")
            ids.append(vocab[rest[:n]])
            rest = rest[n:]
    if len(ids) >= LIMIT:
        raise ValueError("status too long")
    return ids + [0]


def train(snapshot, directory, *, corpus=examples, evaluation=fixtures, repeats=8):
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
    base, _ = load(str(snapshot))
    source = json.loads((snapshot/"vocab.json").read_text())
    pieces = sorted((s for s in source if re.fullmatch("Ġ?[a-z]+", s)), key=source.get)[:4094]
    pieces = [">", "Ġ"] + pieces
    vocab = {s.replace("Ġ", " "): i for i, s in enumerate(pieces)}
    table = base.model.embed_tokens.weight[mx.array([source[s] for s in pieces])]
    mx.eval(table)

    class Student(nn.Module):
        def __init__(self):
            super().__init__()
            self.body = base.model
            self.body.layers = self.body.layers[:3]
            self.body.embed_tokens.weight = table
            self.body.norm = nn.RMSNorm(896, eps=1e-6)
            self.body.freeze()
            for layer in self.body.layers:
                for name in ADAPTERS:
                    proj = getattr(layer.self_attn, name)
                    setattr(layer.self_attn, name, LoRALinear.from_base(proj, r=32, scale=2.0))
            self.head = nn.Linear(896, 3, bias=False)

        def __call__(self, x, pos):
            return self.head(self.body(x)[mx.arange(len(x)), pos].astype(mx.float32))

    model = Student()
    del base
    optimizer = optim.AdamW(learning_rate=0.00035, weight_decay=0.01)

    def loss(net, x, pos, y):
        return nn.losses.cross_entropy(net(x, pos), y).mean()

    def batch(strings):
        tokens = [encode(s, vocab) for s in strings]
        width = max(map(len, tokens))
        return (mx.array([t+[0]*(width-len(t)) for t in tokens]),
                mx.array([len(t)-1 for t in tokens]))

    grad = nn.value_and_grad(model, loss)
    rows = corpus()
    rng = random.Random(SEED)
    model.train()
    for epoch in range(12):
        pool = [row for row in rows if row[1] == 2]
        sample = [row for row in rows if row[1] != 2]*repeats + rng.sample(pool, 160)
        sample.extend(row for row in rows if row[1] == 2 and " and " not in row[0])
        rng.shuffle(sample)
        for i in range(0, len(sample), 32):
            texts, labels = zip(*sample[i:i+32])
            value, grads = grad(model, *batch(texts), mx.array(labels))
            optimizer.update(model, grads)
            mx.eval(model.parameters(), optimizer.state, value)
        print(epoch, value.item(), flush=True)
    model.eval()
    for layer in model.body.layers:
        for name in ADAPTERS:
            setattr(layer.self_attn, name, getattr(layer.self_attn, name).fuse())
    model.set_dtype(mx.bfloat16)
    params = {k.replace("body.", "model."): v for k, v in tree_flatten(model.parameters())}
    path = directory/"student.safetensors"
    mx.save_safetensors(str(path), params, metadata={"pieces": json.dumps(list(vocab))})
    report = dict(seconds=time.monotonic()-start, peak_bytes=mx.get_peak_memory(),
                  parameters=sum(t.size for t in params.values()), seed=SEED,
                  sha256=hashlib.sha256(path.read_bytes()).hexdigest(), size=path.stat().st_size)
    print(report, flush=True)
    cases = evaluation()
    texts = sorted({line.split(": ")[1] for _, _, p, _ in cases for line in p.splitlines()[:-1]})
    predictions = {}
    for i in range(0, len(texts), 32):
        chunk = texts[i:i+32]
        predictions.update(zip(chunk, model(*batch(chunk)).argmax(axis=-1).tolist()))
    for row in cases:
        lines = [line.split(": ") for line in row[2].splitlines()[:-1]]
        states = [predictions[s] for _, s in lines]
        expected = row[3]
        cursor = {"open": 0, "partial": 1, "last": len(lines)-1, "done": len(lines)}.get(row[1])
        if row[1].startswith("cursor:"):
            cursor = int(row[1].split(":")[1])
        assert (cursor is None) == (expected == WAIT)
        row.extend([states, [a for a, _ in lines], cursor])
    (directory/"report.json").write_text(json.dumps(dict(report, cases=cases)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    train(args.snapshot, args.directory)
