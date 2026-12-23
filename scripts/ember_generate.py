"""Train an offline byte-level proposal model. Synthetic histories only."""
import argparse
import hashlib
import itertools
import json
import random
import re
import time
from pathlib import Path

SEED = 7719
ACTIONS = "scan check draft send review sign upload book verify archive notify tag pack print ship file".split()
TRAIN = (("done", "finished", "complete", "confirmed", "has finished", "is done", "was confirmed"),
         ("pending", "queued", "waiting", "is pending", "still queued", "not started"),
         ("unclear", "disputed", "no record", "in progress", "not confirmed", "done but disputed"))
REPHRASED = (("is complete", "was done", "has been confirmed"),
             ("still pending", "is waiting", "still waiting"),
             ("not done", "not complete", "was disputed"))
UNSEEN = (("settled", "wrapped up", "finalized"),
          ("untouched", "on deck", "in backlog"),
          ("ambiguous", "receipt lost", "unresolved"))
KINDS = ("all_open", "one_done", "two_done", "done", "uncertain", "gap", "conflict")
LIMIT = 128
DEPTH = 4
WIDTH = 128
PIECES = ACTIONS + "done finished complete confirmed pending queued waiting unclear disputed progress not started still is".split()
CODES = [*range(1, 10), *range(11, 32)]
ENCODE = dict(zip(PIECES, CODES, strict=True))
DECODE = dict(zip(CODES, PIECES, strict=True))


def encode(text, robust=True):
    return b"".join(bytes([ENCODE[s]]) if s in ENCODE else
                    b"\x7f" if robust and s.islower() and s not in KNOWN else s.encode("ascii")
                    for s in re.findall("[a-z]+|[^a-z]", text))


KNOWN = set("has was no record in but and esume then ait for evidence ll steps been".split())
EXTRA = (("already done", "already complete", "has been done", "has been finished", "is confirmed"),
         ("currently pending", "currently queued", "currently waiting", "was queued", "was waiting"),
         ("not finished", "not pending", "not queued", "not waiting", "no evidence", "uncertain"))
KNOWN.update(["already", "currently", "uncertain"])


def decode(raw):
    if not raw.endswith(b"\n") or len(raw) < 2 or 0 in raw or 127 in raw:
        return None
    return "".join(DECODE.get(i, chr(i)) for i in raw[:-1])


def split(robust=True):
    plans = list(itertools.permutations(ACTIONS, 3))
    random.Random(SEED).shuffle(plans)
    return (plans[48:], plans[32:48]) if robust else (plans[32:], plans[16:32])


def example(plan, kind, phrases, rng):
    cursor = kind if kind < 4 else rng.randrange(3)
    states = [int(i >= cursor) for i in range(3)]
    if kind == 4:
        states[rng.randrange(3)] = 2
    if kind == 5:
        states = [1, 0, rng.randrange(2)]
    reports = [rng.choice(phrases[state]) for state in states]
    if kind == 6:
        i = rng.randrange(3)
        reports[i] += " and " + rng.choice(phrases[1 - states[i]])
    prompt = "".join(f"{a}: {r}\n" for a, r in zip(plan, reports)) + ">"
    if kind >= 4:
        answer = "Wait for evidence."
    elif cursor == 3:
        answer = "All steps complete."
    else:
        answer = "Resume " + " then ".join(plan[cursor:]) + "."
    return prompt, answer


def literal(prompt):
    remaining = []
    for line in prompt.splitlines()[:-1]:
        action, status = line.split(": ")
        if status in TRAIN[1]:
            remaining.append(action)
        elif status not in TRAIN[0] or remaining:
            return "Wait for evidence."
    return "Resume " + " then ".join(remaining) + "." if remaining else "All steps complete."


def evaluation(robust=True):
    rng = random.Random(SEED + 1)
    for name, phrases in zip(("familiar", "rephrased", "unseen"), (TRAIN, REPHRASED, UNSEEN)):
        for plan in split(robust)[1]:
            for kind, label in enumerate(KINDS):
                prompt, answer = example(plan, kind, phrases, rng)
                yield [name, label, prompt, answer, literal(prompt)]


def train(out, steps, evaluate_only=False, robust=True):
    import mlx.core as mx
    import mlx.nn as nn
    import mlx.optimizers as optim
    import numpy as np

    class Layer(nn.Module):
        def __init__(self):
            super().__init__()
            self.qkv = nn.Linear(WIDTH, WIDTH * 3, bias=False)
            self.out = nn.Linear(WIDTH, WIDTH, bias=False)
            self.up = nn.Linear(WIDTH, WIDTH * 3, bias=False)
            self.down = nn.Linear(WIDTH * 3, WIDTH, bias=False)

        def __call__(self, x):
            b, n, _ = x.shape
            z = mx.fast.rms_norm(x, None, 1e-5)
            qkv = self.qkv(z).reshape(b, n, 3, 4, 32).transpose(2, 0, 3, 1, 4)
            a = mx.fast.scaled_dot_product_attention(qkv[0], qkv[1], qkv[2],
                                                    scale=32**-0.5, mask="causal")
            x = x + self.out(a.transpose(0, 2, 1, 3).reshape(b, n, WIDTH))
            return x + self.down(nn.relu(self.up(mx.fast.rms_norm(x, None, 1e-5))))

    class Model(nn.Module):
        def __init__(self):
            super().__init__()
            self.embed = nn.Embedding(128, WIDTH)
            self.pos = nn.Embedding(LIMIT, WIDTH)
            self.layers = [Layer() for _ in range(DEPTH)]
            self.head = nn.Linear(WIDTH, 128, bias=False)

        def __call__(self, x):
            h = self.embed(x) + self.pos(mx.arange(x.shape[1]))
            for layer in self.layers:
                h = layer(h)
            return self.head(mx.fast.rms_norm(h, None, 1e-5))

    if not evaluate_only:
        out.mkdir(exist_ok=False)
    start = time.monotonic()
    mx.random.seed(SEED)
    rng = random.Random(SEED)
    plans = split(robust)[0]
    magic = b"EG03" if robust else b"EG02"
    phrases = tuple(a+b for a,b in zip(TRAIN, EXTRA)) if robust else TRAIN
    model = Model()
    path = out / "model.eg1"
    if evaluate_only:
        raw = path.read_bytes()
        if raw[:4] != magic or len(raw) != 2818052:
            raise ValueError("invalid checkpoint")
        values = np.frombuffer(raw, dtype="<f4", offset=4)
        layers = [model.embed, model.pos]
        for layer in model.layers:
            layers.extend([layer.qkv, layer.out, layer.up, layer.down])
        layers.append(model.head)
        offset = 0
        for layer in layers:
            n = layer.weight.size
            layer.weight = mx.array(values[offset:offset+n].reshape(layer.weight.shape))
            offset += n
        report = dict(sha256=hashlib.sha256(raw).hexdigest(), parameters=offset, mlx_version=mx.__version__)
    else:
        optimizer = optim.AdamW(learning_rate=0.001, weight_decay=0.01)

        def loss(net, seq, lengths):
            logits = net(seq[:, :-1])
            labels = seq[:, 1:]
            mask = (mx.arange(LIMIT)[None, :] >= lengths[:, None] - 1) & (labels != 0)
            return (nn.losses.cross_entropy(logits, labels) * mask).sum() / mask.sum()

        grad = nn.value_and_grad(model, loss)
        for step in range(steps):
            if step == int(steps * 0.8):
                optimizer.learning_rate = 0.00025
            batch, lengths = [], []
            for _ in range(32):
                prompt, answer = example(rng.choice(plans), rng.randrange(7), phrases, rng)
                if robust and rng.random() < 0.18:
                    lines = prompt.splitlines()
                    i = rng.randrange(3)
                    lines[i] = lines[i].split(":")[0] + ": " + rng.choice(("opaque", "opaque opaque", "is opaque"))
                    prompt = "\n".join(lines)
                    answer = "Wait for evidence."
                text = encode(prompt + answer + "\n", robust)
                batch.append(list(text.ljust(LIMIT + 1, b"\0")))
                lengths.append(len(encode(prompt, robust)))
            value, grads = grad(model, mx.array(batch), mx.array(lengths))
            optimizer.update(model, grads)
            mx.eval(value, model.parameters(), optimizer.state)
            if (step + 1) % 200 == 0:
                print(step + 1, round(value.item(), 5), round(time.monotonic() - start, 2), flush=True)

        weights = [model.embed.weight, model.pos.weight]
        for layer in model.layers:
            weights.extend(x.weight for x in (layer.qkv, layer.out, layer.up, layer.down))
        weights.append(model.head.weight)
        path = out / "model.eg1"
        with path.open("xb") as f:
            f.write(magic)
            for w in weights:
                f.write(np.asarray(w, dtype="<f4").tobytes())
        report = dict(seed=SEED, steps=steps, seconds=time.monotonic()-start,
                      sha256=hashlib.sha256(path.read_bytes()).hexdigest(),
                      parameters=sum(w.size for w in weights), mlx_version=mx.__version__)
        print(report, flush=True)
    cases = list(evaluation(robust))
    for offset in range(0, len(cases), 32):
        group = cases[offset:offset+32]
        sequences = [list(encode(row[2], robust)) for row in group]
        for _ in range(48):
            padded = [seq[:LIMIT] + [0] * (LIMIT - len(seq)) for seq in sequences]
            logits = model(mx.array(padded))
            last = mx.array([min(len(seq), LIMIT) - 1 for seq in sequences])
            ids = logits[mx.arange(len(group)), last].argmax(axis=-1).tolist()
            for seq, token in zip(sequences, ids):
                if seq[-1] != 10 and len(seq) <= LIMIT:
                    seq.append(token)
            if all(seq[-1] == 10 or len(seq) > LIMIT for seq in sequences):
                break
        for row, seq in zip(group, sequences):
            row.append(decode(bytes(seq[len(encode(row[2], robust)):])))
    with (out / "report.json").open("x") as f:
        json.dump(dict(report, cases=cases), f)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("out", type=Path)
    parser.add_argument("--steps", type=int, default=1800)
    parser.add_argument("--evaluate-only", action="store_true")
    parser.add_argument("--v2", action="store_true")
    args = parser.parse_args()
    train(args.out, args.steps, args.evaluate_only, not args.v2)
