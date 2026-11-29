"""Can a workflow's configuration predict how long it runs and whether it is fail-prone?

Targets come from real run history (ml/collect_runs.py), per workflow file:
  duration  median wall-clock minutes over non-trivial first-attempt runs (>= 30 s, so all-skipped runs do not count)
  fail      failure rate over `push` and `schedule` runs only (pull-request failures mostly reflect the code under
            review), binarised at 20 %. Needs at least MIN_RUNS qualifying runs.
Wall-clock time is not CPU time: a matrix of parallel jobs looks short.

Models predict from the workflow's tokens (same repository-frequency filtered vocabulary idea as ladder.py).
Evaluation is on held-out repositories, plus a within-repository ranking test, because the repository itself
(runner size, test suite) explains much of the variation. Baselines are fixed before looking at results.

    python3 ml/runtime.py ml/data/v3.jsonl ml/data/runs.jsonl   ->  ml/results/runtime.json
"""
import json
import pathlib
import sys

import numpy as np
import scipy.sparse as sp
import torch
from scipy.stats import spearmanr
from sklearn.linear_model import LogisticRegression, Ridge
from sklearn.metrics import roc_auc_score

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import dataset

TYPES = ("k:", "v:", "r:", "s:", "b:", "n:", "un:", "ur:", "r2:")
MIN_RUNS = 20
MIN_REPOS = 30
SEEDS = 3


# ------------------------------------------------------------------ targets
def targets(runs):
    first = [r for r in runs if r[2] == 1]
    real = [r for r in first if r[3] >= 30 and r[0] in ("success", "failure")]
    dur = np.array([r[3] for r in real]) / 60.0
    ci = [r for r in first if r[1] in ("push", "schedule") and r[0] in ("success", "failure")]
    out = dict(n_real=len(real), n_ci=len(ci))
    if len(real) >= MIN_RUNS:
        out["log_median_min"] = float(np.log(np.median(dur)))
        out["p95_min"] = float(np.percentile(dur, 95))
    if len(ci) >= MIN_RUNS:
        out["fail_rate"] = float(np.mean([r[0] == "failure" for r in ci]))
    return out


def workflow_bag(g):
    bag = {}
    for b in [n["tokens"] for n in g["nodes"]] + [g["graph"]["tokens"]]:
        for t, c in b.items():
            if t.startswith(TYPES):
                bag[t] = bag.get(t, 0) + c
    return bag


def build_X(graphs, vocab, with_timeout=True):
    rows, cols, vals = [], [], []
    extra = []
    for r, g in enumerate(graphs):
        for t, c in workflow_bag(g).items():
            if t in vocab:
                rows.append(r); cols.append(vocab[t]); vals.append(np.log1p(c))
        steps = sum(n["tokens"].get("#steps", 0) for n in g["nodes"])
        timeouts = [n["tokens"]["#timeout-minutes"] for n in g["nodes"] if "#timeout-minutes" in n["tokens"]]
        extra.append([np.log1p(len(g["nodes"])), np.log1p(steps),
                      np.log1p(max(timeouts)) if (with_timeout and timeouts) else 0.0,
                      1.0 if (with_timeout and timeouts) else 0.0])
    X = sp.hstack([sp.csr_matrix((vals, (rows, cols)), shape=(len(graphs), len(vocab))),
                   sp.csr_matrix(np.array(extra))]).tocsr().astype(np.float32)
    return X, np.array(extra)


# ------------------------------------------------------------------ models
def mlp_fit_predict(Xtr, ytr, Xva, yva, Xte, kind, seed, hidden=128, drop=0.5, wd=1e-3, epochs=300):
    torch.manual_seed(seed)
    to = lambda m: torch.tensor(m.toarray())
    xt, xv, xe = to(Xtr), to(Xva), to(Xte)
    yt = torch.tensor(ytr, dtype=torch.float32)
    net = torch.nn.Sequential(torch.nn.Linear(xt.shape[1], hidden), torch.nn.ReLU(), torch.nn.Dropout(drop),
                              torch.nn.Linear(hidden, 1))
    opt = torch.optim.AdamW(net.parameters(), lr=3e-3, weight_decay=wd)
    loss_fn = torch.nn.MSELoss() if kind == "reg" else torch.nn.BCEWithLogitsLoss()
    best, state = 1e9, None
    for _ in range(epochs):
        net.train(); opt.zero_grad()
        loss_fn(net(xt).squeeze(1), yt).backward(); opt.step()
        net.eval()
        with torch.no_grad():
            v = loss_fn(net(xv).squeeze(1), torch.tensor(yva, dtype=torch.float32)).item()
        if v < best:
            best, state = v, {k: p.clone() for k, p in net.state_dict().items()}
    net.load_state_dict(state); net.eval()
    with torch.no_grad():
        return net(xe).squeeze(1).numpy()


def within_repo_spearman(repos, pred, actual):
    vals = []
    for r in set(repos):
        idx = [i for i, x in enumerate(repos) if x == r]
        if len(idx) >= 3 and np.std(actual[idx]) > 0 and np.std(pred[idx]) > 0:
            vals.append(spearmanr(pred[idx], actual[idx])[0])
    return float(np.mean(vals)) if vals else float("nan"), len(vals)


def main():
    graphs = dataset.load(sys.argv[1])
    runs = {}
    for line in open(sys.argv[2]):
        rec = json.loads(line)
        if rec["status"] == "ok":
            runs[rec["file"]] = rec["runs"]
    data = []
    for g in graphs:
        if g["file"] in runs:
            t = targets(runs[g["file"]])
            g["t"] = t
            data.append(g)
    print(f"workflows with run history: {len(data)} of {len(graphs)}", flush=True)
    results = {}
    for task, key, kind in (("duration", "log_median_min", "reg"), ("fail-prone", "fail_rate", "cls")):
        sub = [g for g in data if key in g["t"]]
        train, val, test = dataset.split_by_repo(sub)
        if len(train) < 100 or len(test) < 30:
            print(task, "too little data:", len(train), len(val), len(test)); continue
        y = lambda gs: np.array([g["t"][key] for g in gs])
        if kind == "cls":
            ytr, yva, yte = (y(gs) > 0.2 for gs in (train, val, test))
            ytr, yva, yte = ytr.astype(float), yva.astype(float), yte.astype(float)
            print(f"[{task}] workflows train/val/test {len(train)}/{len(val)}/{len(test)}; "
                  f"fail-prone share train {ytr.mean():.2f} test {yte.mean():.2f}", flush=True)
        else:
            ytr, yva, yte = y(train), y(val), y(test)
            print(f"[{task}] workflows train/val/test {len(train)}/{len(val)}/{len(test)}; "
                  f"median of medians {np.exp(np.median(ytr)):.1f} min", flush=True)
        seen = {}
        for g in train:
            for t in workflow_bag(g):
                seen.setdefault(t, set()).add(g["repo"])
        vocab = {t: i for i, t in enumerate(sorted(t for t, r in seen.items() if len(r) >= MIN_REPOS))}
        feats = {}
        for name, wt in (("tokens", True), ("tokens, no timeout", False)):
            feats[name] = [build_X(gs, vocab, wt) for gs in (train, val, test)]
        simple = [np.array([[np.log1p(len(g["nodes"])), np.log1p(sum(n["tokens"].get("#steps", 0) for n in g["nodes"]))]
                            for g in gs]) for gs in (train, val, test)]
        findings = [np.array([[sum(len(n["labels"]) for n in g["nodes"]) + len(g["graph"]["labels"])] for g in gs], float)
                    for gs in (train, val, test)]
        repos_te = [g["repo"] for g in test]

        def metric(pred):
            if kind == "reg":
                return dict(spearman=float(spearmanr(pred, yte)[0]), mae_log=float(np.mean(np.abs(pred - yte))),
                            within_repo=within_repo_spearman(repos_te, pred, yte)[0])
            return dict(auc=float(roc_auc_score(yte, pred)) if 0 < yte.mean() < 1 else float("nan"),
                        within_repo=within_repo_spearman(repos_te, pred, yte)[0])

        res = {}
        res["global median"] = metric(np.full(len(yte), np.median(ytr)) + np.random.default_rng(0).normal(0, 1e-9, len(yte)))
        for name, feat in (("jobs+steps only", simple), ("linter finding count", findings)):
            m = (Ridge(1.0) if kind == "reg" else LogisticRegression(max_iter=500)).fit(feat[0], ytr if kind == "reg" else ytr > 0.5)
            res[name] = metric(m.predict(feat[2]) if kind == "reg" else m.predict_proba(feat[2])[:, 1])
        for name, (tr_, va_, te_) in feats.items():
            Xtr, Xva, Xte = tr_[0], va_[0], te_[0]
            lin = (Ridge(30.0) if kind == "reg" else LogisticRegression(C=0.1, max_iter=800))
            lin.fit(Xtr, ytr if kind == "reg" else ytr > 0.5)
            res[f"linear on {name}"] = metric(lin.predict(Xte) if kind == "reg" else lin.predict_proba(Xte)[:, 1])
            preds = [mlp_fit_predict(Xtr, ytr, Xva, yva, Xte, kind, s) for s in range(SEEDS)]
            ms = [metric(p) for p in preds]
            res[f"MLP on {name}"] = {k: float(np.mean([m[k] for m in ms])) for k in ms[0]}
        results[task] = dict(n=[len(train), len(val), len(test)], metrics=res,
                             base_rate=float(yte.mean()) if kind == "cls" else None)
        print(f"  {'model':26}" + "".join(f"{k:>14}" for k in next(iter(res.values()))))
        for n, m in res.items():
            print(f"  {n:26}" + "".join(f"{v:>14.3f}" for v in m.values()))
        sys.stdout.flush()

    out = pathlib.Path(__file__).parent / "results" / "runtime.json"
    out.write_text(json.dumps(results, indent=1))
    print("wrote", out)


if __name__ == "__main__":
    main()
