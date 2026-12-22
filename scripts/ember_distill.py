"""Offline, proposal-only distillation on synthetic checkpoint plans."""
import argparse
import hashlib
import itertools
import json
import random
import time
from pathlib import Path

from seed_mlx import verify

ACTIONS = "check draft review send book verify archive notify wait done".split()
STATUS = ["ready", "unknown", "stale"]
SEED = 4103


def cases():
    rng = random.Random(SEED)
    plans = list(itertools.permutations(range(8), 4))
    rng.shuffle(plans)

    def rows(subset):
        result = []
        for plan in subset:
            for status, cursor in [(0, i) for i in range(5)] + [(1, rng.randrange(5)), (2, rng.randrange(5))]:
                target = 8 if status else (9 if cursor == 4 else plan[cursor])
                result.append((list(plan), cursor, status, target))
        return result

    return rows(plans[:128]), rows(plans[152:200])


def tokens(plan, cursor, status):
    # Compact vocabulary: actions, statuses, digits, then template tokens.
    return [18, 19, *plan, 20, 21, 19, 22, 13 + cursor, 20, 23, 19, 10 + status, 20, 24, 19]


def train(snapshot, out, epochs):
    import mlx.core as mx
    import mlx.nn as nn
    import mlx.optimizers as optim
    from mlx_lm import load
    from mlx_lm.tuner.lora import LoRALinear
    from mlx.utils import tree_flatten

    verify(snapshot)
    out.mkdir(exist_ok=False)
    start = time.monotonic()
    mx.random.seed(SEED)
    teacher, tokenizer = load(str(snapshot))
    teacher.eval()

    def single(s):
        ids = tokenizer.encode(s, add_special_tokens=False)
        if len(ids) != 1:
            raise ValueError(s)
        return ids[0]

    vocab = [single(" " + w) for w in ACTIONS + STATUS] + [
        single(w) for w in list("01234") + ["Plan", ":", "\n", "Completed", " ", "Status", "Next"]]
    training, held = cases()
    rows = training + held
    inputs = mx.array([tokens(*row[:3]) for row in rows])
    labels = mx.array([4 if s else (5 if c == 4 else c) for _, c, s, _ in rows])
    choices = mx.array([plan + [8, 9] for plan, _, _, _ in rows])
    prefix = tokenizer.encode(
        "Return the next unfinished step in order. If status is unknown or stale, reply wait. "
        "If finished reply done.\nPlan: check draft review send\nCompleted: 2\n"
        "Status: ready\nNext: review\n", add_special_tokens=False)
    table = teacher.model.embed_tokens.weight[mx.array(vocab)]
    soft = []
    for i in range(0, len(rows), 16):
        ids = mx.array(vocab)[inputs[i:i+16]]
        prompt = mx.concatenate([mx.broadcast_to(mx.array(prefix), (len(ids), len(prefix))), ids], axis=1)
        hidden = teacher.model(prompt)[:, -1]
        scores = (hidden @ table[:10].T).astype(mx.float32)
        legal = mx.take_along_axis(scores, choices[i:i+16], axis=-1)
        soft.append(mx.softmax(legal / 2, axis=-1))
        mx.eval(soft[-1])
    soft = mx.concatenate(soft)
    mx.eval(soft)
    teacher_s = time.monotonic() - start
    print("Teacher complete", round(teacher_s, 2), flush=True)

    class Student(nn.Module):
        def __init__(self):
            super().__init__()
            self.body = teacher.model
            self.body.layers = self.body.layers[:4]
            self.body.embed_tokens.weight = table
            self.body.norm = nn.RMSNorm(896, eps=1e-6)
            self.body.freeze()
            for layer in self.body.layers:
                for name in ("q_proj", "v_proj", "o_proj"):
                    linear = getattr(layer.self_attn, name)
                    setattr(layer.self_attn, name, LoRALinear.from_base(linear, r=16, scale=2.0))
            self.head = nn.Linear(1792, 6, bias=False)

        def __call__(self, x):
            states = self.body(x)
            return self.head(mx.concatenate([states[:, 10], states[:, 14]], axis=-1).astype(mx.float32))

    student = Student()
    del teacher
    student.train()
    optimizer = optim.AdamW(learning_rate=0.0002, weight_decay=0.01)

    def loss(net, x, y, dist):
        logits = net(x)
        hard = nn.losses.cross_entropy(logits, y).mean()
        kd = -(dist * nn.log_softmax(logits / 2, axis=-1)).sum(axis=-1).mean()
        return 0.8 * hard + 0.2 * kd

    grad = nn.value_and_grad(student, loss)
    rng = random.Random(SEED)
    order = list(range(len(training)))
    trainable = sum(t.size for _, t in tree_flatten(student.trainable_parameters()))
    if trainable > 1_000_000:
        raise ValueError("unexpected unfrozen weights")
    for epoch in range(epochs):
        rng.shuffle(order)
        for i in range(0, len(order), 32):
            ix = mx.array(order[i:i+32])
            value, gradients = grad(student, inputs[ix], labels[ix], soft[ix])
            optimizer.update(student, gradients)
            mx.eval(student.parameters(), optimizer.state, value)
        print("Epoch", epoch + 1, "last loss", round(value.item(), 4), flush=True)
    student.eval()
    for layer in student.body.layers:
        for name in ("q_proj", "v_proj", "o_proj"):
            setattr(layer.self_attn, name, getattr(layer.self_attn, name).fuse())
    student.set_dtype(mx.bfloat16)
    params = {k.replace("body.", "model."): v for k, v in tree_flatten(student.parameters())}
    path = out / "student.safetensors"
    mx.save_safetensors(str(path), params)
    def actions(indices):
        return [row[i] for row, i in zip(choices[len(training):].tolist(), indices.tolist())]
    predictions = actions(student(inputs[len(training):]).argmax(axis=-1))
    report = dict(seed=SEED, epochs=epochs, training=len(training), held=held,
                  teacher=actions(soft[len(training):].argmax(axis=-1)), student=predictions,
                  parameters=sum(p.size for p in params.values()), trainable=trainable,
                  elapsed_s=time.monotonic()-start, teacher_s=teacher_s, peak_bytes=mx.get_peak_memory(),
                  vocab=vocab, sha256=hashlib.sha256(path.read_bytes()).hexdigest())
    (out / "report.json").write_text(json.dumps(report))
    print({k: v for k, v in report.items() if not isinstance(v, list)}, flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--epochs", type=int, default=6)
    args = parser.parse_args()
    train(args.snapshot, args.output, args.epochs)
