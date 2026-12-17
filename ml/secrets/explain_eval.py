"""Does the explanation point at the secret? A generated token is planted inside longer harmless text, each method
colours the characters, and a hit means the hottest character lies inside the token.

    cargo build --release --example secret_eval
    python3 ml/secrets/explain_eval.py          -> ml/results/explain.json

`pieces` is the method the dashboard shipped (remove one or two characters at a time, first 48 only).
`window` removes four characters at a time, one step apart, and gives each character the mean drop.
"""
import json
import pathlib
import random
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
from evaluate import DATA, run_rust

REPO = pathlib.Path(__file__).resolve().parents[2]
TEMPLATES = ["https://api.example.com/v1/{}/items", "deploy-{}-production", "cache/{}/linux-x64",
             "release_{}_final-build", "{}@registry.example.com", "nightly-build-artifact-{}"]
WINDOW = 4


def removals(value, size, step, covered):
    return [(i, value[:i] + value[i + size:]) for i in range(0, covered, step)]


def plan(value, method):
    if method == "pieces":
        covered = min(len(value), 48)
        size = 1 if covered <= 32 else 2
        return size, removals(value, size, size, covered)
    size = min(WINDOW, max(len(value) - 1, 1))
    return size, removals(value, size, 1, len(value) - size + 1)


def heat(value, size, cuts, full, scores):
    total, count = np.zeros(len(value)), np.zeros(len(value))
    for (i, _), score in zip(cuts, scores):
        total[i:i + size] += full - score
        count[i:i + size] += 1
    return np.where(count > 0, total / np.maximum(count, 1), -np.inf)


def main():
    rng = random.Random(0)
    rows = [json.loads(l) for l in open(DATA / "dataset.jsonl")]
    tokens = sorted({r["value"] for r in rows if r["label"] == 1 and r["split"] in ("test", "test_unseen")
                     and 16 <= len(r["value"]) <= 40 and not any(c.isspace() for c in r["value"]) and "://" not in r["value"]})
    cases = []
    for token in rng.sample(tokens, 200):
        template = rng.choice(TEMPLATES)
        start = template.index("{}")
        cases.append((template.format(token), start, len(token)))

    out = {"cases": len(cases), "window": WINDOW,
           "random_position_hit_rate": float(np.mean([n / len(v) for v, _, n in cases]))}
    for method in ("pieces", "window"):
        jobs, request = [], []
        for value, start, length in cases:
            size, cuts = plan(value, method)
            jobs.append((value, start, length, size, cuts))
            request.extend(dict(key="API_KEY", value=v, where="env-step") for v in [value] + [c for _, c in cuts])
        scores = iter(s["ml"] for s in run_rust(request))
        hits = 0
        for value, start, length, size, cuts in jobs:
            full = next(scores)
            h = heat(value, size, cuts, full, [next(scores) for _ in cuts])
            hits += start <= int(np.argmax(h)) < start + length
        out[f"{method}_hit_rate"] = hits / len(cases)
    out["passes"] = (out["window_hit_rate"] >= out["random_position_hit_rate"] + 0.20
                     and out["window_hit_rate"] > out["pieces_hit_rate"])
    (REPO / "ml" / "results" / "explain.json").write_text(json.dumps(out, indent=1) + "\n")
    print(json.dumps(out, indent=1))


if __name__ == "__main__":
    main()
