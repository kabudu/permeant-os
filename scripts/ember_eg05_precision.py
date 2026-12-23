"""Diagnose numerical sensitivity using the exact exported EG05 weights."""
import hashlib
import json
import sys
from pathlib import Path

from ember_eg05 import encode, fixtures


def compare(path):
    import mlx.core as mx
    from mlx_lm.models.qwen2 import ModelArgs, Qwen2Model

    pin = "3a97074bdbb8e401eda44f0957422f931ca91d200370312a5317a403e219d24f"
    if hashlib.sha256(path.read_bytes()).hexdigest() != pin:
        raise ValueError("unexpected weights")
    params, metadata = mx.load(str(path), return_metadata=True)
    pieces = json.loads(metadata["pieces"])
    vocab = {s: i for i, s in enumerate(pieces)}
    net = Qwen2Model(ModelArgs("qwen2", 896, 3, 4864, 14, 1e-6, len(vocab), 2))
    head = params.pop("head.weight")
    net.load_weights([(k.removeprefix("model."), v) for k, v in params.items()])
    net.eval()
    texts = sorted({line.split(": ")[1] for _, _, p, _ in fixtures()
                    for line in p.splitlines()[:-1]})
    rows = {s: [encode(s, vocab)] for s in texts}
    for precision in (mx.bfloat16, mx.float32):
        net.set_dtype(precision)
        for i in range(0, len(texts), 32):
            chunk = texts[i:i+32]
            tokens = [rows[s][0] for s in chunk]
            width = max(map(len, tokens))
            x = mx.array([t+[0]*(width-len(t)) for t in tokens])
            h = net(x)[mx.arange(len(chunk)), mx.array([len(t)-1 for t in tokens])]
            logits = h.astype(mx.float32) @ head.astype(mx.float32).T
            for s, scores in zip(chunk, logits.tolist()):
                rows[s].append(scores)
    return rows


if __name__ == "__main__":
    print(json.dumps(compare(Path(sys.argv[1]))))
