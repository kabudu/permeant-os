"""Elicit synthetic status wording without providing router vocabulary or results."""
import json
import sys
from pathlib import Path

from seed_mlx import verify


def generate(snapshot):
    import mlx.core as mx
    from mlx_lm import load, generate
    from mlx_lm.sample_utils import make_sampler

    verify(snapshot)
    model, tokenizer = load(str(snapshot))
    mx.random.seed(9021)
    meanings = ["the task definitely finished successfully",
                    "the task is queued and has never begun",
                    "the outcome is uncertain and needs verification",
                    "two sources disagree about whether the task finished"]
    prompts = [f"Write 12 different short English status phrases meaning: {meaning}. "
               "Use two to six words each. One phrase per line. No headings, numbering or punctuation."
               for meaning in meanings]
    prompts.extend(f"List 10 numbered ways to report that {meaning} in a warehouse log. "
                   "Use brief, concrete English sentences." for meaning in meanings)
    for prompt in prompts:
        ids = tokenizer.apply_chat_template([{"role": "user", "content": prompt}],
                                           add_generation_prompt=True, tokenize=True)
        result = generate(model, tokenizer, prompt=ids, max_tokens=180,
                          sampler=make_sampler(temp=0.65), verbose=False)
        yield dict(prompt=prompt, output=result)


if __name__ == "__main__":
    print(json.dumps(list(generate(Path(sys.argv[1])))))
