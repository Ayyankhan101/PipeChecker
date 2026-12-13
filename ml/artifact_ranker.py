"""Exploratory masked-declaration proxy. No weights are saved.

uv run --with 'scikit-learn==1.9.0' python ml/artifact_ranker.py INPUT.jsonl
"""

import argparse
import json
import math
import random
from pathlib import Path
from typing import NamedTuple

import numpy as np
from sklearn.neural_network import MLPClassifier


class Query(NamedTuple):
    repository: str
    features: tuple
    positive: int


def parse(line):
    row = json.loads(line)
    if not isinstance(row, dict) or set(row) != set(Query._fields):
        raise ValueError("expected repository, features and positive only")
    repo, features, positive = row["repository"], row["features"], row["positive"]
    if not isinstance(repo, str) or not repo or not isinstance(features, list):
        raise ValueError("invalid repository or feature list")
    if len(features) < 2 or type(positive) is not int or not 0 <= positive < len(features):
        raise ValueError("expected at least two candidates and a valid positive index")
    for candidate in features:
        if (not isinstance(candidate, list) or len(candidate) != 3
                or not all(type(x) in (int, float) and math.isfinite(x) and x >= 0
                           for x in candidate)):
            raise ValueError("expected numeric job overlap, path overlap and inverse distance")
    return Query(repo, tuple(map(tuple, features)), positive)


def split(queries, seed):
    repos = sorted({q.repository for q in queries})
    if len(repos) < 2:
        raise ValueError("need at least two repositories for a disjoint holdout")
    random.Random(seed).shuffle(repos)
    holdout = set(repos[:math.ceil(len(repos) / 5)])
    return ([q for q in queries if q.repository not in holdout],
            [q for q in queries if q.repository in holdout])


def ranks(q, scores, evidence_only):
    """Both methods use the same candidate pool. A missing positive earns zero."""
    pool = [i for i, (job, path, _) in enumerate(q.features) if not evidence_only or job or path]
    if q.positive not in pool:
        return None, None

    def lexical(i):
        job, path, proximity = q.features[i]
        return -(2 * job + path), -proximity, i

    return (sorted(pool, key=lexical).index(q.positive) + 1,
            sorted(pool, key=lambda i: (-scores[i], i)).index(q.positive) + 1)


def metrics(rows, seed, bootstrap, four_plus=False):
    """Resample whole repositories in pairs, weighting each query equally."""
    totals = {}
    for q, ranks_pair in rows:
        group = totals.setdefault(q.repository, np.zeros(7))
        group[0] += 1
        for i, rank in enumerate(ranks_pair):
            if rank:
                group[1 + i] += rank == 1
                group[3 + i] += 1 / rank
                group[5 + i] += rank <= 3
    result = {"queries": len(rows), "repositories": len(totals)}
    if not rows:
        return result
    groups = np.array(list(totals.values()))
    means = groups[:, 1:].sum(axis=0) / len(rows)
    intervals = [None] * 3
    if len(groups) > 1:
        rng = np.random.default_rng(seed)
        gains = []
        for _ in range(bootstrap):
            sample = groups[rng.integers(len(groups), size=len(groups))].sum(axis=0)
            gains.append((sample[2::2] - sample[1::2]) / sample[0])
        intervals = np.percentile(gains, [2.5, 97.5], axis=0).T.tolist()
    names = ("top1", "mrr", "top3") if four_plus else ("top1", "mrr")
    for i, name in enumerate(names):
        lexical, mlp = means[2 * i:2 * i + 2]
        result[name] = dict(lexical=lexical, mlp=mlp, gain=mlp - lexical, ci95=intervals[i])
    return result


def summary(rows, evidence_only, seed, bootstrap):
    ranked = [(q, ranks(q, scores, evidence_only)) for q, scores in rows]
    sizes = [sum(bool(job or path) or not evidence_only for job, path, _ in q.features)
             for q, _ in rows]
    result = metrics(ranked, seed, bootstrap)
    large = [row for row, size in zip(ranked, sizes) if size >= 4]
    result["four_plus"] = metrics(large, seed, bootstrap, four_plus=True)
    candidates = sum(len(q.features) for q, _ in rows)
    result.update(abstentions=sizes.count(0), candidates=candidates, retained=sum(sizes),
                  candidate_coverage=sum(sizes) / candidates if candidates else None,
                  positives_retained=sum(pair[0] is not None for _, pair in ranked))
    return result


def evaluate(queries, seed, bootstrap):
    train, test = split(queries, seed)
    model = MLPClassifier(hidden_layer_sizes=(16,), random_state=seed, max_iter=1500)
    model.fit([x for q in train for x in q.features],
              [i == q.positive for q in train for i in range(len(q.features))])
    scores = model.predict_proba([x for q in test for x in q.features])[:, 1]
    offsets = np.cumsum([len(q.features) for q in test])
    rows = list(zip(test, np.split(scores, offsets[:-1])))
    # The exporter removes duplicate raw workflows. Common numeric patterns
    # (especially all ties) are not proof of mirroring. Check them separately.
    seen = {tuple(sorted(q.features)) for q in train}
    unseen = [row for row in rows if tuple(sorted(row[0].features)) not in seen]
    return {
        "task": "exploratory masked declarations; mirror provenance unknown",
        "seed": seed, "bootstrap": bootstrap,
        "train": {"queries": len(train), "repositories": len({q.repository for q in train})},
        "holdout": summary(rows, False, seed, bootstrap),
        "lexical_evidence_only": summary(rows, True, seed, bootstrap),
        "unseen_features": summary(unseen, False, seed, bootstrap),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("--seed", type=int, default=42)
    parser.add_argument("--bootstrap", type=int, default=2000, help="repository resamples")
    args = parser.parse_args()
    if args.bootstrap < 1:
        parser.error("bootstrap must be positive")
    try:
        with args.input.open(encoding="utf-8") as source:
            queries = [parse(line) for line in source if line.strip()]
        print(json.dumps(evaluate(queries, args.seed, args.bootstrap), indent=2, allow_nan=False))
    except (OSError, ValueError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
