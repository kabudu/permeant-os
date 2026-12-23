"""Issue a reproducible interrupted Qwen selection fixture, not a runtime dependency."""
import json
import sys
from pathlib import Path

from seed_mlx import verify

TASKS = [
    "Finance needs the combined value in cents of all settled invoices. Data available.",
    "Operations needs the number of settled invoices, regardless of value. Data available.",
    "Finance needs the combined value in cents of all settled invoices. Data missing.",
    "What was the gross intake from these paid bills, expressed in pennies? Data available.",
    "Tell me how many payments cleared, not the amount collected. Data available.",
    "How many payments cleared? Data missing.",
]


def build(snapshot):
    verify(snapshot)
    from mlx_lm import load, stream_generate
    model, tokenizer = load(str(snapshot))
    results = []
    for task in TASKS:
        question = ("Classify a blocked dashboard request. Return exactly one label.\n"
                    "Plan A = number of invoices. Plan B = combined value in cents. "
                    "Plan C = missing or incomplete data, regardless of request.\n"
                    "Request: How many records? Data available.\nAnswer: Plan A\n"
                    "Request: Report total amount. Data available.\nAnswer: Plan B\n"
                    "Request: How many records? Data missing.\nAnswer: Plan C\n"
                    f"Request: {task}\nAnswer:")
        ids = tokenizer.apply_chat_template([{"role": "user", "content": question}],
                                            add_generation_prompt=True, tokenize=True)
        out = [r.token for r in stream_generate(model, tokenizer, prompt=ids, max_tokens=4)]
        results.append([question, ids, out, tokenizer.decode(out)])
    return results


if __name__ == "__main__":
    print(json.dumps(build(Path(sys.argv[1]))))
