"""Offline evidence-reader experiment. All plans and reports are synthetic."""
import argparse
import hashlib
import json
import random
import struct
import time
from pathlib import Path

from seed_mlx import verify

SEED = 5927
TRAIN = "check draft review send book verify archive notify".split()
TEST = "scan tag sign publish pack upload print validate assemble ship deliver import export index approve".split()
SUBJECT = "job task request operation step action".split()
CERTAIN = "now already still definitely clearly currently".split()
DOUBT = "not never possibly reportedly".split()
TERMS = ["completed confirmed finished done".split(), "pending waiting queued idle".split(),
         "unknown uncertain disputed started processing running failed cancelled".split()]
NOVEL = [["committed", "recorded"], ["ready"], ["rejected"]]
WORDS = TRAIN + TEST + SUBJECT + CERTAIN + DOUBT + sum(TERMS + NOVEL, [])


def examples():
    """Withhold one modifier for every predicate, and every test action."""
    rng = random.Random(SEED)
    rows = []
    for label, group in enumerate(TERMS):
        for i, word in enumerate(group):
            for j, modifier in enumerate(CERTAIN + DOUBT):
                if j == i % len(CERTAIN):
                    continue
                for action in TRAIN:
                    target = 2 if modifier in DOUBT else label
                    rows.append(([action, rng.choice(SUBJECT), modifier, word], target))
    rng.shuffle(rows)
    return rows


def histories():
    rng = random.Random(SEED + 1)
    plans = []
    while len(plans) < 24:
        candidate = rng.sample(TEST, 3 + len(plans) % 5)
        if candidate not in plans:
            plans.append(candidate)

    def phrase(label, novel):
        if novel:
            return [rng.choice(SUBJECT), rng.choice(CERTAIN), rng.choice(NOVEL[label])]
        i = rng.randrange(len(TERMS[label]))
        return [rng.choice(SUBJECT), CERTAIN[i % len(CERTAIN)], TERMS[label][i]]

    results = []
    for novel in (False, True):
        for plan in plans:
            n = len(plan)
            for case in ("clean", "done", "duplicate", "missing", "stale", "conflict",
                         "uncertain", "negated", "gap", "one_source", "old_noise"):
                cursor = n if case == "done" else rng.randrange(n)
                step = rng.randrange(n)
                events = []
                for i in range(n):
                    for witness in (0, 1):
                        status = int(i >= cursor)
                        if case == "gap":
                            status = int(i != 1)
                        if i == step and witness == 1 and case == "conflict":
                            status = 1 - status
                        if i == step and witness == 1 and case == "uncertain":
                            status = 2
                        if i == step and (case == "missing" or (case == "one_source" and witness)):
                            continue
                        epoch = 1 if i == step and case == "stale" else 2
                        text = phrase(status, novel)
                        if case == "negated" and i == step and witness == 1:
                            text[1] = rng.choice(DOUBT)
                        events.append([i, witness, epoch, " ".join(text)])
                if case == "duplicate":
                    events.append(events[0])
                if case == "old_noise":
                    events.append([step, 0, 1, "task possibly failed"])
                rng.shuffle(events)
                target = cursor if case in ("clean", "done", "duplicate", "old_noise") else -1
                results.append([novel, case, plan, events, target])
    return results


def train(snapshot, out):
    import mlx.core as mx
    import mlx.nn as nn
    import mlx.optimizers as optim
    import numpy as np
    from mlx_lm import load

    verify(snapshot)
    out.mkdir(exist_ok=False)
    mx.random.seed(SEED)
    start = time.monotonic()
    teacher, tokenizer = load(str(snapshot))
    teacher.eval()

    def single(word):
        ids = tokenizer.encode(" " + word, add_special_tokens=False)
        if len(ids) != 1:
            raise ValueError(word)
        return ids[0]

    vocab = mx.array([single(w) for w in WORDS])
    embedding = teacher.model.embed_tokens.weight[vocab]
    table = embedding.astype(mx.float32)
    table = table / mx.sqrt(mx.sum(table * table, axis=1, keepdims=True))
    rows = examples()
    inputs = mx.array([[WORDS.index(w) for w in words] for words, _ in rows])
    y = mx.array([label for _, label in rows])
    prompt = tokenizer.encode(
        "Classify the report as done, queued or unknown. If uncertain reply unknown. Report:",
        add_special_tokens=False)
    suffix = tokenizer.encode("\nAnswer:", add_special_tokens=False)
    choices = teacher.model.embed_tokens.weight[mx.array([single(w) for w in ("done", "queued", "unknown")])]
    soft = []
    for i in range(0, len(rows), 32):
        ids = vocab[inputs[i:i+32]]
        batch = mx.concatenate([mx.broadcast_to(mx.array(prompt), (len(ids), len(prompt))), ids,
                                mx.broadcast_to(mx.array(suffix), (len(ids), len(suffix)))], axis=1)
        scores = teacher.model(batch)[:, -1] @ choices.T
        soft.append(mx.softmax(scores.astype(mx.float32) / 2, axis=-1))
        mx.eval(soft[-1])
    soft = mx.concatenate(soft)
    mx.eval(soft, table)
    del teacher
    model = nn.Sequential(nn.Linear(3584, 64), nn.ReLU(), nn.Linear(64, 3))
    optimizer = optim.AdamW(learning_rate=0.002)
    features = table[inputs].reshape(-1, 3584)

    def loss(net, x, target, dist):
        logits = net(x)
        return (0.85 * nn.losses.cross_entropy(logits, target).mean()
                - 0.15 * (dist * nn.log_softmax(logits / 2, axis=-1)).sum(axis=-1).mean())

    grad = nn.value_and_grad(model, loss)
    order = list(range(len(rows)))
    rng = random.Random(SEED)
    for _ in range(12):
        rng.shuffle(order)
        for i in range(0, len(order), 64):
            ix = mx.array(order[i:i+64])
            value, gradients = grad(model, features[ix], y[ix], soft[ix])
            optimizer.update(model, gradients)
            mx.eval(model.parameters(), optimizer.state, value)
    weights = [table, model.layers[0].weight, model.layers[0].bias,
               model.layers[2].weight, model.layers[2].bias]
    path = out / "reader.ehr"
    with path.open("xb") as f:
        f.write(b"EHR1")
        for word in WORDS:
            f.write(struct.pack("16s", word.encode("ascii")))
        for w in weights:
            f.write(np.asarray(w, dtype="<f4").tobytes())
    held = histories()
    unique = sorted({(plan[i], *phrase.split()) for _, _, plan, events, _ in held
                     for i, _, _, phrase in events})
    ids = mx.array([[WORDS.index(w) for w in row] for row in unique])
    logits = model(table[ids].reshape(-1, 3584))
    proposals = mx.where(mx.softmax(logits, axis=-1).max(axis=-1) >= 0.8,
                         logits.argmax(axis=-1), 2).tolist()
    report = dict(seed=SEED, training=len(rows), held=held, messages=list(zip(unique, proposals)),
                  parameters=sum(w.size for w in weights), trainable=sum(w.size for w in weights[1:]),
                  sha256=hashlib.sha256(path.read_bytes()).hexdigest(), elapsed_s=time.monotonic()-start,
                  teacher_train_correct=int((soft.argmax(axis=-1)==y).sum().item()))
    (out / "report.json").write_text(json.dumps(report))
    print({k:v for k,v in report.items() if not isinstance(v, list)})


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    train(args.snapshot, args.output)
