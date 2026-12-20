"""Fit and compare structured classifiers using previously opened GitHub collections only."""

import argparse
import json
import subprocess
import sys
from pathlib import Path

import numpy as np
from scipy.sparse import csr_matrix
from sklearn.linear_model import LogisticRegression

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from collect_hybrid_test import REFERENCES  # noqa: E402
from data import gha, labels  # noqa: E402
from evaluate_hybrid import fresh  # noqa: E402
from features import KIND_BUCKETS, kind_features  # noqa: E402
from keywords import KINDS  # noqa: E402

PROJECT = HERE.parents[1]
BINARY = PROJECT / "target" / "release" / "examples"
TEXT_SIZE = KIND_BUCKETS * 2
SOURCES = ("specific", "general", "command", "job")
CAUSES = ("network", "permission", "timeout")
EXTRA = (len(SOURCES) + 3) * len(KINDS) + 3
DIMENSIONS = TEXT_SIZE * 2 + EXTRA
THRESHOLD = 0.25


def examples():
    paths, truths, groups = [], [], []
    for group, name in enumerate(REFERENCES):
        jobs, expected = fresh(HERE / name, round_number=group + 1)
        paths.extend(jobs)
        truths.extend(expected)
        groups.extend([group] * len(jobs))
    known = labels()
    seen = {path for path in paths}
    for job in gha():
        path = Path(job["path"]).resolve()
        if job["id"] in known and path not in seen and path.is_file():
            seen.add(path)
            paths.append(path)
            truths.append(known[job["id"]])
            groups.append(len(REFERENCES))
    return paths, np.array([KINDS.index(kind) for kind in truths]), np.array(groups)


def signals(paths, cache=None):
    if cache is not None and cache.is_file():
        data = json.loads(cache.read_text())
        if data["paths"] == list(map(str, paths)) and "override_kind" in data["signals"][0]:
            return data["signals"]
    out = subprocess.check_output(
        [BINARY / "why_training"], input="".join(f"{path}\n" for path in paths), text=True, timeout=300,
    )
    items = list(map(json.loads, out.splitlines()))
    if len(items) != len(paths):
        raise ValueError("structured extraction did not preserve the input order")
    if cache is not None:
        cache.write_text(json.dumps({"paths": list(map(str, paths)), "signals": items}), encoding="utf-8")
    return items


def vector(item):
    n = len(KINDS)
    row = kind_features(item["output"])
    row.update({TEXT_SIZE + k: 0.65 * v for k, v in kind_features(item["phase"]).items()})
    offset = 2 * TEXT_SIZE
    for prefix, field in enumerate(("command", "job")):
        if item[field] is not None:
            row[offset + prefix * n + KINDS.index(item[field])] = 0.5
    row.update({offset + 2 * n + i: p for i, p in enumerate(item["legacy"])})
    if item["source"] is not None:
        i = SOURCES.index(item["source"])
        row[offset + (3 + i) * n + KINDS.index(item["rule"])] = 0.75
    row[offset + (3 + len(SOURCES)) * n + item["step"]] = 0.35
    return row


def matrix(items):
    values, indices, offsets = [], [], [0]
    for item in items:
        evidence = vector(item)
        indices.extend(evidence.keys())
        values.extend(evidence.values())
        offsets.append(len(values))
    return csr_matrix((values, indices, offsets), shape=(len(items), DIMENSIONS), dtype=np.float32)


def decisions(probabilities, items, policy):
    picked = np.where(probabilities.max(1) >= THRESHOLD, probabilities.argmax(1), -1)
    for i, item in enumerate(items):
        if policy == "runtime":
            if item["successful"]:
                picked[i] = KINDS.index("other")
            elif item["override_kind"] is not None:
                picked[i] = KINDS.index(item["override_kind"])
            elif not item["has_failure"]:
                picked[i] = -1
            elif not item["structured"]:
                picked[i] = np.argmax(item["legacy"]) if max(item["legacy"]) >= THRESHOLD else -1
            continue
        rule = item["rule"]
        if rule is None:
            continue
        if policy == "backoff" or (policy == "specific" and item["source"] == "specific") or (
            policy == "direct" and item["source"] in ("specific", "general")
        ) or (
            policy == "protected" and (
                item["source"] == "specific" or (item["source"] == "general" and rule in CAUSES)
            )
        ):
            picked[i] = KINDS.index(rule)
    return picked


def development(matrix, items, targets, groups):
    recent = groups < len(REFERENCES)
    for use_text in (False, True):
        features = matrix if use_text else matrix[:, -EXTRA:]
        for historical in (0.0, 0.35, 0.7):
            for strength in (0.3, 1.0, 3.0, 10.0):
                scores = {p: [] for p in ("learned", "specific", "protected", "direct", "backoff", "runtime")}
                for cohort in range(len(REFERENCES)):
                    valid = groups == cohort
                    train = ~valid & (recent | (historical > 0))
                    weight = np.where(recent[train], 1.0, historical)
                    fit = LogisticRegression(C=strength, max_iter=600, tol=0.0005).fit(
                        features[train], targets[train], sample_weight=weight,
                    )
                    values = fit.predict_proba(features[valid])
                    subset = [item for i, item in enumerate(items) if valid[i]]
                    for policy in scores:
                        picks = decisions(values, subset, policy)
                        scores[policy].append(int(np.sum(picks == targets[valid])))
                print(f"text={use_text} older={historical} C={strength}: {scores}", flush=True)


def trained_weights(matrix, targets, groups, args):
    recent = groups < len(REFERENCES)
    selected = recent | (args.older > 0)
    features = matrix if args.text else matrix[:, -EXTRA:]
    fit = LogisticRegression(C=args.strength, max_iter=600, tol=0.0005).fit(
        features[selected], targets[selected], sample_weight=np.where(recent[selected], 1.0, args.older),
    )
    if not np.array_equal(fit.classes_, np.arange(len(KINDS))):
        raise ValueError("training data must cover every failure kind")
    weights = np.zeros((DIMENSIONS + 1, len(KINDS)), dtype="<f4")
    weights[DIMENSIONS - features.shape[1]:DIMENSIONS] = fit.coef_.T
    weights[DIMENSIONS] = fit.intercept_
    return weights, int(selected.sum())


def verify(weights, paths, matrix):
    sample = np.linspace(0, len(paths) - 1, 24, dtype=int)
    logits = matrix[sample] @ weights[:-1] + weights[-1]
    py = np.exp(logits - logits.max(1, keepdims=True))
    py /= py.sum(1, keepdims=True)
    out = subprocess.check_output([BINARY / "why_training", "--probabilities"],
                                  input="".join(f"{paths[i]}\n" for i in sample), text=True, timeout=60)
    rust = np.array([json.loads(row) for row in out.splitlines()])
    np.testing.assert_allclose(rust, py, atol=1e-5, rtol=0)
    # The same paths exercise the user-facing hybrid and its abstentions.
    items = signals([paths[i] for i in sample])
    from evaluate_hybrid import predict
    actual = predict(BINARY / "why_compare", [paths[i] for i in sample])[-1]
    expected = [KINDS[i] if i >= 0 else None for i in decisions(py, items, "runtime")]
    if list(actual) != expected:
        raise ValueError("Rust and Python disagree on hybrid categories or abstentions")
    print(f"Rust/Python probability and decision parity on {len(sample)} development logs")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", type=Path)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--export", action="store_true")
    mode.add_argument("--verify", action="store_true")
    parser.add_argument("--text", action="store_true")
    parser.add_argument("--older", type=float, default=0.7)
    parser.add_argument("--strength", type=float, default=10.0)
    args = parser.parse_args()
    paths, truth, groups = examples()
    items = signals(paths, args.cache)
    features = matrix(items)
    print("Cohort sizes:", np.bincount(groups).tolist(), flush=True)
    if args.export or args.verify:
        weights, count = trained_weights(features, truth, groups, args)
        if args.export:
            weights.tofile(PROJECT / "src" / "ml" / "why_structured.bin")
            print(f"Exported {count} jobs, text={args.text}, older={args.older}, C={args.strength:g}")
        else:
            verify(weights, paths, features)
        return
    development(features, items, truth, groups)


if __name__ == "__main__":
    main()
