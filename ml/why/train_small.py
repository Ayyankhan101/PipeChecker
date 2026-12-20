"""The two small cause models: the linear baseline and the distilled student.

python3 -I ml/why/train_small.py linear     before the teacher
python3 -I ml/why/train_small.py student    after teacher.py has written its probabilities
python3 -I ml/why/train_small.py ablation   train without teacher probabilities

Neither looks at a test log; evaluate.py does that.
"""
import json
import os
import random
import sys

import numpy as np
from scipy.sparse import csr_matrix
from sklearn.linear_model import LogisticRegression
from sklearn.metrics import f1_score

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from clean import clean, read  # noqa: E402
from data import ROOT, gha, labels, lc_order, logchunks  # noqa: E402
from features import KIND_BUCKETS, excerpt, kind_features  # noqa: E402
from keywords import KINDS  # noqa: E402

N = 2 * KIND_BUCKETS
EXCERPTS = os.path.join(ROOT, "excerpts.jsonl")  # delete it if the line picker changes
LINEAR = os.path.join(ROOT, "linear.npz")
STUDENT = os.path.join(ROOT, "student.npz")
TEACHER = os.path.join(ROOT, "teacher.npz")
ABLATION = os.path.join(ROOT, "ablation.npz")


def excerpts(records):
    cache = {}
    if os.path.exists(EXCERPTS):
        with open(EXCERPTS, encoding="utf-8") as f:
            cache = {r["id"]: r["text"] for r in map(json.loads, f)}
    with open(EXCERPTS, "a", encoding="utf-8") as f:
        for r in records:
            if r["id"] not in cache:
                cache[r["id"]] = excerpt(clean(read(r["path"])))
                f.write(json.dumps({"id": r["id"], "text": cache[r["id"]]}) + "\n")
    return cache


def examples(splits=None):
    """Logs in the requested splits, with their excerpts and labels where available."""
    lc, hub, kinds = logchunks(), gha(), labels()
    test = set(lc_order(lc)[:16])
    hub_test = {r["project"].lower() for r in hub if r["split"] == "test"}
    out = []
    for r in lc:
        if r["project"] in test:
            out.append(dict(r, source="lc", split="test"))
        elif r["project"].lower() not in hub_test:  # a GitHub test repository is never trained on
            out.append(dict(r, source="lc", split="train"))
    out += [dict(r, source="gha") for r in hub]
    projects = sorted({r["project"] for r in out if r["split"] == "train"})
    random.Random(0).shuffle(projects)
    val = set(projects[:round(0.15 * len(projects))])
    for r in out:
        if r["split"] == "train" and r["project"] in val:
            r["split"] = "val"
    if splits is not None:
        out = [r for r in out if r["split"] in splits]
    text = excerpts(out)
    kept, missing = [], 0
    for r in out:
        r["kind"] = None if r["split"] == "unlabelled" else kinds.get(r["id"])
        r["excerpt"] = text[r["id"]]
        if r["split"] != "unlabelled" and r["kind"] is None:
            missing += 1
        else:
            kept.append(r)
    if missing:
        print(f"warning: {missing} logs have no label yet and are left out")
    return kept


def matrix(items):
    data, columns, rows = [], [], [0]
    for r in items:
        features = kind_features(r["excerpt"])
        columns.extend(features.keys())
        data.extend(features.values())
        rows.append(len(columns))
    return csr_matrix((data, columns, rows), shape=(len(items), N), dtype=np.float32)


def classes(items):
    return np.array([KINDS.index(r["kind"]) for r in items])


def macro_f1(y, p):
    return f1_score(y, p.argmax(1), labels=sorted(set(y)), average="macro", zero_division=0)


def threshold(p, y):
    """Lowest confidence at which the answered validation logs are 85% right, else 0.5."""
    confidence, right = p.max(1), p.argmax(1) == y
    for t in np.sort(confidence):
        if right[confidence >= t].mean() >= 0.85:
            return float(t)
    return 0.5


def softmax(z):
    z = z - z.max(1, keepdims=True)
    return np.exp(z) / np.exp(z).sum(1, keepdims=True)


def predict_linear(x, m):
    return softmax(x @ m["weights"] + m["bias"])


def predict_student(x, m):
    """With the dequantised int8 weights: what the Rust code computes."""
    w1 = m["q1"].astype(np.float32) * m["s1"]
    w2 = m["q2"].astype(np.float32) * m["s2"]
    return softmax(np.maximum(x @ w1 + m["b1"], 0) @ w2 + m["b2"])


def quantise(w):
    scale = np.maximum(np.abs(w).max(0), 1e-12) / 127
    return np.round(w / scale).astype(np.int8), scale.astype(np.float32)


def linear():
    ex = examples()
    train, val = ([r for r in ex if r["split"] == s] for s in ("train", "val"))
    x, y, xv, yv = matrix(train), classes(train), matrix(val), classes(val)
    best = None
    for c in (0.01, 0.03, 0.1, 0.3, 1.0, 3.0, 10.0, 30.0, 100.0):
        for weight in (None, "balanced"):
            fit = LogisticRegression(C=c, class_weight=weight, max_iter=5000).fit(x, y)
            m = {"weights": np.zeros((N, len(KINDS)), np.float32), "bias": np.full(len(KINDS), -30, np.float32)}
            m["weights"][:, fit.classes_] = fit.coef_.T
            m["bias"][fit.classes_] = fit.intercept_
            score = macro_f1(yv, predict_linear(xv, m))
            if best is None or score > best[0]:
                best = score, c, weight, m
    score, c, weight, m = best
    np.savez(LINEAR, threshold=threshold(predict_linear(xv, m), yv), **m)
    print(f"linear: {len(train)} training, {len(val)} validation logs; C={c:g}, class weight {weight}; "
          f"validation macro-F1 {score:.3f}")


def one_student(x, y, soft, weight, xv, yv, a, dropout, seed):
    """Train one student; keep the epoch that is best on validation once quantised."""
    import torch
    from torch import nn

    torch.manual_seed(seed)
    net = nn.Sequential(nn.Linear(N, 128), nn.ReLU(), nn.Dropout(dropout), nn.Linear(128, len(KINDS)))
    optimiser = torch.optim.Adam(net.parameters(), lr=1e-3, weight_decay=1e-4)
    weight = torch.tensor(weight, dtype=torch.float32)
    best = None
    for _ in range(30):
        net.train()
        for batch in torch.randperm(len(y)).split(64):
            z = net(torch.from_numpy(x[batch.numpy()].toarray()))
            target = y[batch]
            hard = nn.functional.cross_entropy(z, target.clamp_min(0), weight=weight, reduction="none")
            if soft is None:
                loss = hard.mean()
            else:
                probs = soft[batch]
                kl = (probs * (probs.clamp_min(1e-9).log() - torch.log_softmax(z / 2, 1))).sum(1) * 4
                loss = torch.where(target >= 0, a * hard + (1 - a) * kl, (1 - a) * kl).mean()
            optimiser.zero_grad()
            loss.backward()
            optimiser.step()
        w = [p.detach().numpy().copy() for p in net.parameters()]
        m = {"b1": w[1], "b2": w[3]}
        m["q1"], m["s1"] = quantise(w[0].T)
        m["q2"], m["s2"] = quantise(w[2].T)
        score = macro_f1(yv, predict_student(xv, m))
        if best is None or score > best[0]:
            best = score, m
    return best


def student():
    import torch

    ex = examples()
    with np.load(TEACHER) as f:
        teacher = dict(zip(f["ids"].tolist(), f["probs"].mean(0)))
    train = [r for r in ex if r["split"] in ("train", "unlabelled")]
    val = [r for r in ex if r["split"] == "val"]
    x, xv, yv = matrix(train), matrix(val), classes(val)
    y = torch.tensor([KINDS.index(r["kind"]) if r["kind"] else -1 for r in train])
    # T = 2: the teacher's probabilities, softened.
    soft = np.sqrt(np.array([teacher[r["id"]] for r in train], np.float32))
    soft = torch.from_numpy(soft / soft.sum(1, keepdims=True))
    counts = np.bincount(y[y >= 0].numpy(), minlength=len(KINDS))
    weight = (counts.sum() / (len(KINDS) * np.maximum(counts, 1))).tolist()
    best = None
    for a in (0.2, 0.5, 0.8):
        for dropout in (0.0, 0.3):
            runs = [one_student(x, y, soft, weight, xv, yv, a, dropout, seed) for seed in range(3)]
            mean = np.mean([r[0] for r in runs])
            print(f"a={a} dropout={dropout}: validation macro-F1 " + " ".join(f"{r[0]:.3f}" for r in runs),
                  flush=True)
            if best is None or mean > best[0]:
                best = mean, a, dropout, runs
    mean, a, dropout, runs = best
    shipped = max(range(3), key=lambda i: runs[i][0])
    m = runs[shipped][1]
    keys = {f"{k}_{seed}": v for seed, (_, run) in enumerate(runs) for k, v in run.items()}
    np.savez(STUDENT, threshold=threshold(predict_student(xv, m), yv), shipped=shipped, **keys)
    print(f"student: {len(train)} training logs ({int((y < 0).sum())} unlabelled), a={a}, dropout={dropout}, "
          f"seed {shipped} ships")


def ablation():
    import torch

    ex = examples(("train", "val"))
    train, val = ([r for r in ex if r["split"] == s] for s in ("train", "val"))
    x, xv, yv = matrix(train), matrix(val), classes(val)
    y = torch.from_numpy(classes(train))
    counts = np.bincount(y.numpy(), minlength=len(KINDS))
    weight = counts.sum() / (len(KINDS) * np.maximum(counts, 1))
    runs = [one_student(x, y, None, weight, xv, yv, 1.0, 0.0, seed) for seed in range(3)]
    keys = {f"{k}_{seed}": v for seed, (_, run) in enumerate(runs) for k, v in run.items()}
    np.savez(ABLATION, **keys)
    print(f"no-teacher ablation: {len(train)} training logs, {len(val)} validation logs, "
          "a=1.0 dropout=0.0; validation macro-F1 " + " ".join(f"{score:.3f}" for score, _ in runs))


if __name__ == "__main__":
    {"linear": linear, "student": student, "ablation": ablation}[sys.argv[1]]()
