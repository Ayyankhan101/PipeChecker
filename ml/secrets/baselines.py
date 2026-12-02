"""Why a neural network? Train simpler models on the same data, features, sample weights, hard-negative mining and
validation-chosen threshold as train.py, and score them with the same test definitions.

    python3 ml/secrets/baselines.py     -> ml/results/secret_baselines.json   (never touches the shipped weights)

The network's own row is read from ml/results/secret_model.json, written by train.py.
"""
import json
import pathlib
import sys

import numpy as np
from sklearn.ensemble import HistGradientBoostingClassifier
from sklearn.linear_model import LogisticRegression
from sklearn.metrics import average_precision_score, roc_auc_score

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import features as F
from train import matrix

REPO = pathlib.Path(__file__).resolve().parents[2]
ENTROPY = F.N_SPARSE + 1  # the dense entropy feature


def fit_mined(make, X, y, w):
    """Fit, then fit again with the training negatives it scored >= 0.1 counting six times (as train.py does)."""
    model = make().fit(X, y, sample_weight=w)
    hard = (y == 0) & (model.predict_proba(X)[:, 1] >= 0.1)
    w2 = w.copy()
    w2[hard] *= 6.0
    return make().fit(X, y, sample_weight=w2)


def report(p_val, p_test, p_unseen, y, by):
    grid = np.linspace(0.05, 0.95, 91)
    f1s = [2 * ((p_val >= t) & (y["val"] == 1)).sum() / max((p_val >= t).sum() + y["val"].sum(), 1) for t in grid]
    thr = float(grid[int(np.argmax(f1s))])
    pred = p_test >= thr
    tp = int((pred & (y["test"] == 1)).sum())
    precision, recall = tp / max(int(pred.sum()), 1), tp / int(y["test"].sum())
    src = np.array([r["src"] for r in by["test"]])
    return dict(
        threshold=thr, precision=precision, recall=recall, f1=2 * precision * recall / max(precision + recall, 1e-9),
        roc_auc=float(roc_auc_score(y["test"], p_test)), pr_auc=float(average_precision_score(y["test"], p_test)),
        unseen_format_recall=float((p_unseen >= thr).mean()),
        false_alarms_per_1000_real=float(1000 * pred[src == "real"].mean()),
        false_alarms_per_1000_hardneg=float(1000 * pred[src == "hardneg"].mean()),
    )


def main():
    rows = [json.loads(line) for line in open(REPO / "ml" / "data" / "secrets" / "dataset.jsonl")]
    by = {s: [r for r in rows if r["split"] == s] for s in ("train", "val", "test", "test_unseen")}
    y = {s: np.array([r["label"] for r in by[s]]) for s in by}
    X = {s: matrix(by[s]) for s in by}
    w = np.array([3.0 if r["src"] == "real" else 1.0 for r in by["train"]], dtype=np.float32)

    out = {}
    # entropy alone: the "random-looking means secret" heuristic, scaled to 0..1 for the same threshold search
    e = {s: np.clip(np.asarray(X[s][:, ENTROPY].todense()).ravel(), 0, 1) for s in by}
    out["entropy only"] = report(e["val"], e["test"], e["test_unseen"], y, by)

    models = {
        "logistic regression": lambda: LogisticRegression(max_iter=3000),
        "gradient-boosted trees": lambda: HistGradientBoostingClassifier(max_iter=300, random_state=0),
    }
    for name, make in models.items():
        dense = name.startswith("gradient")
        prep = (lambda m: m.toarray().astype(np.float32)) if dense else (lambda m: m)
        model = fit_mined(make, prep(X["train"]), y["train"], w)
        p = {s: model.predict_proba(prep(X[s]))[:, 1] for s in ("val", "test", "test_unseen")}
        out[name] = report(p["val"], p["test"], p["test_unseen"], y, by)
        print(name, {k: round(v, 3) for k, v in out[name].items()}, flush=True)

    net = json.load(open(REPO / "ml" / "results" / "secret_model.json"))["full"]
    p, r = net["precision"], net["recall"]
    out["neural network (shipped)"] = {**net, "f1": 2 * p * r / max(p + r, 1e-9)}
    json.dump(out, open(REPO / "ml" / "results" / "secret_baselines.json", "w"), indent=1)
    print(f"{'model':28} {'F1':>5} {'prec':>5} {'recall':>6} {'unseen':>6} {'FA/1000 real':>12} {'FA/1000 lookalike':>17}")
    for name, m in out.items():
        print(f"{name:28} {m['f1']:5.2f} {m['precision']:5.2f} {m['recall']:6.2f} {m['unseen_format_recall']:6.2f} "
              f"{m['false_alarms_per_1000_real']:12.1f} {m['false_alarms_per_1000_hardneg']:17.1f}")


if __name__ == "__main__":
    main()
