"""Accuracy ladder: how much does each improvement add to a neural network that predicts
PipeChecker's rule hits per job? Same repository split and the same rules for every rung.

    python3 ml/ladder.py ml/data/v2.jsonl

Rungs (each keeps what the previous one added):
  R0  hashed bag of tokens, 1 hidden layer of 64  (the earlier baseline, now in PyTorch)
  R1  exact vocabulary instead of hashing
  R2  + `uses` split into name / ref, character n-grams of `uses`, run-command bigrams, scaled numbers
  R3  + workflow-level tokens broadcast to every job (a global context vector)
  R4  + keep only tokens seen in >= k different repositories (k chosen on validation)
  R5  + wider/deeper network with dropout and weight decay, chosen on validation
  R6  + neighbour aggregation over `needs` (GraphSAGE) on the best features
Reference row: a single linear layer (logistic regression) on the best features.
Vocabulary, hyper-parameters and thresholds are fit on train/validation repositories only.
"""
import json
import pathlib
import sys

import numpy as np
import scipy.sparse as sp
import torch
from sklearn.metrics import average_precision_score

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import dataset
from gcn_numpy import neighbor_mean

LEGACY = ("k:", "v:", "r:", "s:", "b:", "n:")
NEW = ("un:", "ur:", "cg:", "r2:")
NUMERIC = ["#steps", "#uses", "#runs", "#timeout-minutes"]
MIN_REPOS = 5
SEEDS = 3
EPOCHS = 300
LR = 1e-2
PATIENCE = 100  # i.e. no early stop: keep the best validation checkpoint within EPOCHS


# ----------------------------------------------------------------- features
def build_vocab(graphs, types, level):
    """Keep tokens seen in at least MIN_REPOS different repositories (train only).

    Counting repositories, not nodes, drops repo-specific tokens (paths, project names) that a
    network would otherwise memorise instead of learning a rule that holds everywhere."""
    seen = {}
    for g in graphs:
        bags = [n["tokens"] for n in g["nodes"]] if level == "node" else [g["graph"]["tokens"]]
        for bag in bags:
            for t in bag:
                if t.startswith(types):
                    seen.setdefault(t, set()).add(g["repo"])
    keep = sorted(t for t, repos in seen.items() if len(repos) >= MIN_REPOS)
    return {t: i for i, t in enumerate(keep)}


def build_matrix(graphs, node_vocab, numeric, graph_vocab=None):
    """One row per job: [job tokens | workflow tokens (optional) | scaled numbers (optional)]."""
    rows, cols, vals = [], [], []
    off_g = len(node_vocab)
    off_n = off_g + (len(graph_vocab) if graph_vocab else 0)
    r = 0
    for g in graphs:
        gtok = g["graph"]["tokens"]
        for n in g["nodes"]:
            for t, c in n["tokens"].items():
                if t in node_vocab:
                    rows.append(r); cols.append(node_vocab[t]); vals.append(np.log1p(c))
            if graph_vocab:
                for t, c in gtok.items():
                    if t in graph_vocab:
                        rows.append(r); cols.append(off_g + graph_vocab[t]); vals.append(np.log1p(c))
            if numeric:
                for j, name in enumerate(NUMERIC):
                    v = n["tokens"].get(name)
                    if v:
                        rows.append(r); cols.append(off_n + j); vals.append(np.log1p(v) / 5.0)
            r += 1
    width = off_n + (len(NUMERIC) if numeric else 0)
    return sp.csr_matrix((vals, (rows, cols)), shape=(r, width), dtype=np.float32)


def hashed_matrix(graphs):
    rows, cols, vals, r = [], [], [], 0
    for g in graphs:
        for n in g["nodes"]:
            f = n["features"]
            rows += [r] * len(f["idx"]); cols += f["idx"]; vals += list(np.log1p(f["val"]))
            r += 1
    return sp.csr_matrix((vals, (rows, cols)), shape=(r, graphs[0]["feature_dim"]), dtype=np.float32)


def labels(graphs, rules):
    code = {c: i for i, c in enumerate(rules)}
    Y = []
    for g in graphs:
        for n in g["nodes"]:
            y = np.zeros(len(rules), dtype=np.float32)
            for c in n["labels"]:
                if c in code:
                    y[code[c]] = 1
            Y.append(y)
    return np.array(Y)


def neighbour_matrix(graphs):
    _, A, _, _ = dataset.batch(graphs, ["PC011"], True)  # only A_hat is used here
    return neighbor_mean(A)


# -------------------------------------------------------------------- model
def to_t(m):
    m = m.tocoo()
    return torch.sparse_coo_tensor(np.vstack([m.row, m.col]), m.data.astype(np.float32), m.shape).coalesce()


def mm(a, w):
    return torch.sparse.mm(a, w) if a.is_sparse else a @ w


class Net(torch.nn.Module):
    """Sparse input layer, optional deeper layers, optional neighbour mean (GraphSAGE) in the first `hops` layers."""

    def __init__(self, d_in, hidden, d_out, dropout, hops):
        super().__init__()
        self.hops, self.drop = hops, torch.nn.Dropout(dropout)
        dims = [d_in] + list(hidden)
        self.self_w, self.nbr_w, self.bias = (torch.nn.ParameterList() for _ in range(3))
        for l, (a, b) in enumerate(zip(dims[:-1], dims[1:])):
            std = np.sqrt(2.0 / a)
            self.self_w.append(torch.nn.Parameter(torch.randn(a, b) * std))
            self.nbr_w.append(torch.nn.Parameter(torch.randn(a, b) * std * (1.0 if l < hops else 0.0)))
            self.bias.append(torch.nn.Parameter(torch.zeros(b)))
        self.out = torch.nn.Linear(dims[-1], d_out)

    def forward(self, X, M):
        H = X
        for l in range(len(self.self_w)):
            Z = mm(H, self.self_w[l]) + self.bias[l]
            if l < self.hops:
                Z = Z + mm(torch.sparse.mm(M, H), self.nbr_w[l])
            H = self.drop(torch.relu(Z))
        return self.out(H)


def train_eval(data, hidden, dropout, hops, wd, seed):
    """data: split -> (X csr, M csr, Y). Returns val/test probabilities and the best validation mAP."""
    torch.manual_seed(seed)
    Xt = {k: to_t(v[0]) for k, v in data.items()}
    Mt = {k: to_t(v[1]) for k, v in data.items()}
    Y = {k: torch.tensor(v[2]) for k, v in data.items()}
    pos = Y["train"].sum(0)
    pw = torch.clamp(torch.sqrt((len(Y["train"]) - pos) / pos.clamp(min=1)), 1, 10)
    net = Net(data["train"][0].shape[1], hidden, Y["train"].shape[1], dropout, hops)
    opt = torch.optim.AdamW(net.parameters(), lr=LR, weight_decay=wd)
    lossf = torch.nn.BCEWithLogitsLoss(pos_weight=pw)
    best, best_state, bad = -1, None, 0
    for ep in range(EPOCHS):
        net.train(); opt.zero_grad()
        lossf(net(Xt["train"], Mt["train"]), Y["train"]).backward(); opt.step()
        if ep % 10 == 9:
            net.eval()
            with torch.no_grad():
                pv = torch.sigmoid(net(Xt["val"], Mt["val"])).numpy()
            ap = np.mean([average_precision_score(Y["val"][:, r], pv[:, r])
                          for r in range(pv.shape[1]) if Y["val"][:, r].sum() > 0])
            if ap > best:
                best, bad = ap, 0
                best_state = {k: v.clone() for k, v in net.state_dict().items()}
            else:
                bad += 1
                if bad >= PATIENCE:
                    break
    net.load_state_dict(best_state); net.eval()
    with torch.no_grad():
        out = {k: torch.sigmoid(net(Xt[k], Mt[k])).numpy() for k in ("val", "test")}
    return out, best


def thresholds(P, Y):
    ts = []
    for r in range(Y.shape[1]):
        scores = []
        for t in np.linspace(0.05, 0.95, 19):
            pred = P[:, r] >= t
            tp = (pred & (Y[:, r] == 1)).sum()
            scores.append((2 * tp / max(pred.sum() + Y[:, r].sum(), 1), t))
        ts.append(max(scores)[1])
    return ts


def score(P_val, Y_val, P_test, Y_test, rules):
    th = thresholds(P_val, Y_val)
    per = {}
    for r, code in enumerate(rules):
        pred = P_test[:, r] >= th[r]
        tp = float((pred & (Y_test[:, r] == 1)).sum())
        per[code] = dict(f1=2 * tp / max(pred.sum() + Y_test[:, r].sum(), 1), support=int(Y_test[:, r].sum()))
    return per


def run_config(name, data, rules, hidden, dropout, hops, wd, results):
    runs, vals = [], []
    for seed in range(SEEDS):
        out, ap = train_eval(data, hidden, dropout, hops, wd, seed)
        runs.append(score(out["val"], data["val"][2], out["test"], data["test"][2], rules))
        vals.append(ap)
    big = [c for c in rules if runs[0][c]["support"] >= 10]
    macro = [np.mean([run[c]["f1"] for c in big]) for run in runs]
    results[name] = dict(
        macro_f1=float(np.mean(macro)), macro_std=float(np.std(macro)), val_ap=float(np.mean(vals)),
        per_rule={c: float(np.mean([run[c]["f1"] for run in runs])) for c in rules},
        support={c: runs[0][c]["support"] for c in rules},
        config=dict(hidden=hidden, dropout=dropout, hops=hops, wd=wd))
    print(f"{name:40} test macro-F1 {np.mean(macro):.3f} ± {np.std(macro):.3f}   val mAP {np.mean(vals):.3f}", flush=True)
    return results[name]


def main():
    global MIN_REPOS
    graphs = dataset.load(sys.argv[1])
    splits = dict(zip(("train", "val", "test"), dataset.split_by_repo(graphs)))
    rules = dataset.choose_rules(splits["train"])
    print("rules:", rules, {k: len(v) for k, v in splits.items()})
    Y = {k: labels(v, rules) for k, v in splits.items()}
    M = {k: neighbour_matrix(v) for k, v in splits.items()}
    tr = splits["train"]
    results = {}

    def pack(X):
        return {k: (X[k], M[k], Y[k]) for k in splits}

    def features(min_repos, node_types, numeric, context):
        global MIN_REPOS
        MIN_REPOS = min_repos
        nv = build_vocab(tr, node_types, "node")
        gv = build_vocab(tr, LEGACY, "graph") if context else None
        return {k: build_matrix(v, nv, numeric, gv) for k, v in splits.items()}

    run_config("R0 hashed 1x64", pack({k: hashed_matrix(v) for k, v in splits.items()}), rules, [64], 0.0, 0, 0.0, results)
    X1 = features(5, LEGACY, False, False)
    run_config("R1 exact vocabulary", pack(X1), rules, [64], 0.0, 0, 0.0, results)
    X2 = features(5, LEGACY + NEW, True, False)
    run_config("R2 + uses n-grams, bigrams, numbers", pack(X2), rules, [64], 0.0, 0, 0.0, results)
    X3 = features(5, LEGACY + NEW, True, True)
    run_config("R3 + workflow context", pack(X3), rules, [64], 0.0, 0, 0.0, results)

    # R4: keep only tokens seen in >= k different repositories; k chosen on validation mAP.
    tmp, best_k, best_ap = {}, None, -1
    for k in (15, 30, 45, 60, 90, 150):
        X = features(k, LEGACY + NEW, True, True)
        r = run_config(f"grid min_repos={k} (dim {X['train'].shape[1]})", pack(X), rules, [256], 0.5, 0, 1e-4, tmp)
        if r["val_ap"] > best_ap:
            best_ap, best_k = r["val_ap"], k
    results["R4 + repo-frequency filter"] = tmp[[n for n in tmp if n.startswith(f"grid min_repos={best_k} ")][0]]
    results["grid_min_repos"] = {n: dict(val_ap=v["val_ap"], macro_f1=v["macro_f1"]) for n, v in tmp.items()}
    results["chosen_min_repos"] = best_k
    print("R4 chosen on validation: min_repos =", best_k, flush=True)
    X4 = features(best_k, LEGACY + NEW, True, True)

    # R5: width, depth, dropout, weight decay on validation mAP.
    grid = [([64], 0.0, 0.0), ([256], 0.5, 1e-4), ([512, 256], 0.3, 1e-4), ([512, 256], 0.5, 1e-3)]
    tmp, best_cfg, best_ap = {}, None, -1
    for hidden, dr, wd in grid:
        r = run_config(f"grid arch {hidden} drop {dr} wd {wd}", pack(X4), rules, hidden, dr, 0, wd, tmp)
        if r["val_ap"] > best_ap:
            best_ap, best_cfg = r["val_ap"], (hidden, dr, wd)
    hidden, dr, wd = best_cfg
    results["R5 tuned architecture"] = tmp[f"grid arch {hidden} drop {dr} wd {wd}"]
    results["grid_arch"] = {n: dict(val_ap=v["val_ap"], macro_f1=v["macro_f1"]) for n, v in tmp.items()}
    print("R5 chosen on validation:", best_cfg, flush=True)

    run_config("R6a SAGE 1-hop on best features", pack(X4), rules, hidden, dr, 1, wd, results)
    if len(hidden) > 1:
        run_config("R6b SAGE 2-hop on best features", pack(X4), rules, hidden, dr, 2, wd, results)
    run_config("ref: linear layer on best features", pack(X4), rules, [], 0.0, 0, 0.0, results)

    results["rules"] = rules
    out = pathlib.Path(__file__).parent / "results" / "ladder.json"
    out.parent.mkdir(exist_ok=True)
    out.write_text(json.dumps(results, indent=1))
    print("wrote", out)


if __name__ == "__main__":
    main()
