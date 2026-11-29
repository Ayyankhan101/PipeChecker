"""Train and evaluate MLP / GCN on job graphs; compare against the PyTorch twin.

python3 train.py data.jsonl [--epochs 300]
Writes results.json next to the data file.
"""
import argparse
import json
import pathlib
import numpy as np
from sklearn.metrics import average_precision_score

import dataset
from gcn_numpy import GCN, SAGE, Adam, neighbor_mean
import gcn_torch

HIDDEN = 64
LR = 1e-2
L2 = 1e-4


def metrics(P, Y, thresholds):
    out = {}
    for r in range(Y.shape[1]):
        pred = P[:, r] >= thresholds[r]
        tp = float((pred & (Y[:, r] == 1)).sum())
        prec = tp / max(pred.sum(), 1)
        rec = tp / max(Y[:, r].sum(), 1)
        out[r] = dict(
            support=int(Y[:, r].sum()), tp=int(tp), pred=int(pred.sum()),
            precision=prec, recall=rec,
            f1=2 * prec * rec / max(prec + rec, 1e-9),
            ap=float(average_precision_score(Y[:, r], P[:, r])) if Y[:, r].sum() else None,
        )
    return out


def best_thresholds(P, Y):
    ts = []
    for r in range(Y.shape[1]):
        best, bt = -1, 0.5
        for t in np.linspace(0.05, 0.95, 19):
            pred = P[:, r] >= t
            tp = (pred & (Y[:, r] == 1)).sum()
            f1 = 2 * tp / max(pred.sum() + Y[:, r].sum(), 1)
            if f1 > best:
                best, bt = f1, t
        ts.append(bt)
    return ts


def run(prop, data, rules, pos_w, epochs, seed=0, verbose=True, kind="gcn", masks=None):
    (Xtr, Atr, Ytr), (Xva, Ava, Yva), (Xte, Ate, Yte) = data
    net = (SAGE if kind == "sage" else GCN)([Xtr.shape[1], HIDDEN, len(rules)], prop, seed=seed)
    init = {k: v.copy() for k, v in net.params.items()}
    opt = Adam(net.params, lr=LR)
    history, best_ap, best_params = [], -1, None
    for ep in range(epochs):
        loss, grads = net.loss_and_grads(Xtr, Atr, Ytr, pos_w, L2)
        opt.step(net.params, grads)
        history.append(float(loss))
        if ep % 10 == 9:
            m = metrics(net.predict_proba(Xva, Ava), Yva, [0.5] * len(rules))
            ap = np.mean([v["ap"] for v in m.values() if v["ap"] is not None])
            if ap > best_ap:
                best_ap, best_params = ap, {k: v.copy() for k, v in net.params.items()}
            if verbose and ep % 50 == 49:
                print(f"  prop={prop} epoch {ep+1} loss {loss:.4f} val mAP {ap:.3f}")
    net.params = best_params
    th = best_thresholds(net.predict_proba(Xva, Ava), Yva)
    Pte = net.predict_proba(Xte, Ate)
    res = metrics(Pte, Yte, th)
    res_edge = metrics(Pte[masks["edge"]], Yte[masks["edge"]], th)
    res_noedge = metrics(Pte[~masks["edge"]], Yte[~masks["edge"]], th)
    return (res, res_edge, res_noedge), history, init


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("data")
    ap.add_argument("--epochs", type=int, default=300)
    ap.add_argument("--seeds", type=int, default=3)
    a = ap.parse_args()

    graphs = dataset.load(a.data)
    tr, va, te = dataset.split_by_repo(graphs)
    rules = dataset.choose_rules(tr)
    print(f"graphs train/val/test = {len(tr)}/{len(va)}/{len(te)}; rules = {rules}")

    out = {"rules": rules, "n_graphs": [len(tr), len(va), len(te)], "models": {}}
    # test nodes that belong to a workflow with at least one `needs` edge
    mask = np.array([bool(g["edges"]) for g in te for _ in g["nodes"]])
    masks = {"edge": mask}
    out["edge_subset_nodes"] = int(mask.sum())
    out["models_edge"], out["models_noedge"], out["train_loss"] = {}, {}, {}
    for name, prop, use_edges, kind in [("MLP (no edges)", (False, False), False, "gcn"),
                                        ("GCN 1-hop", (True, False), True, "gcn"),
                                        ("GCN 2-hop", (True, True), True, "gcn"),
                                        ("SAGE 1-hop", (True, False), True, "sage"),
                                        ("SAGE 2-hop", (True, True), True, "sage")]:
        data = []
        for g in (tr, va, te):
            X, A, Y, _ = dataset.batch(g, rules, use_edges)
            data.append((X, neighbor_mean(A) if kind == "sage" else A, Y))
        Ytr = data[0][2]
        pos = Ytr.sum(0)
        pos_w = np.clip(np.sqrt((len(Ytr) - pos) / np.maximum(pos, 1)), 1, 10).astype(np.float32)
        runs, losses = [], []
        for seed in range(a.seeds):
            print(f"{name} seed {seed}")
            rr, hist, init = run(prop, data, rules, pos_w, a.epochs, seed,
                                 verbose=seed == 0, kind=kind, masks=masks)
            runs.append(rr)
            losses.append(hist[-1])
        out["train_loss"][name] = float(np.mean(losses))
        for key, idx in (("models", 0), ("models_edge", 1), ("models_noedge", 2)):
            rs = [r_[idx] for r_ in runs]
            out[key][name] = {
                rules[r]: {k: float(np.mean([x[r][k] for x in rs if x[r][k] is not None]))
                           if rs[0][r][k] is not None else None
                           for k in ("precision", "recall", "f1", "ap")} | {"support": rs[0][r]["support"]}
                for r in range(len(rules))
            }
        if name == "GCN 2-hop":
            # Validate the numpy implementation against PyTorch from identical init.
            # Adam amplifies float round-off on this loss surface, so the curves drift
            # apart late in training. Plain gradient descent is stable: use it to
            # show the two implementations follow the same trajectory.
            Xtr, Atr, Ytr = (m.astype(np.float64) for m in data[0])
            pw64 = pos_w.astype(np.float64)
            ref = GCN([Xtr.shape[1], HIDDEN, len(rules)], prop, seed=0, dtype=np.float64)
            gd = []
            for _ in range(a.epochs):
                loss, grads = ref.loss_and_grads(Xtr, Atr, Ytr, pw64, L2)
                for k in ref.params:
                    ref.params[k] -= (0.1 * grads[k]).astype(ref.params[k].dtype)
                gd.append(float(loss))
            init0 = {k: v.copy() for k, v in GCN([Xtr.shape[1], HIDDEN, len(rules)], prop, seed=0, dtype=np.float64).params.items()}
            th = gcn_torch.train_torch(init0, prop, Xtr, Atr, Ytr, pw64, a.epochs, 0.1, L2, "sgd")
            out["curves"] = {"numpy_gd": gd, "torch_gd": th, "numpy_adam": hist}
            print(f"GD curves numpy vs torch: final {gd[-1]:.5f} / {th[-1]:.5f}; "
                  f"max |diff| {np.max(np.abs(np.array(gd) - np.array(th))):.2e}")
    res_dir = pathlib.Path(__file__).parent / "results"
    res_dir.mkdir(exist_ok=True)
    path = res_dir / "results.json"
    path.write_text(json.dumps(out, indent=1))
    print("wrote", path)
    print("final train loss:", {n: round(v, 3) for n, v in out["train_loss"].items()})
    for key, title in (("models", "ALL TEST NODES"), ("models_edge", "NODES IN GRAPHS WITH needs EDGES"),
                       ("models_noedge", "NODES IN EDGELESS GRAPHS")):
        print(f"\n{title}: F1 per rule")
        print(f"{'rule':7}{'supp':>6}" + "".join(f"{n[:14]:>16}" for n in out[key]))
        for r in rules:
            sup = out[key]["MLP (no edges)"][r]["support"]
            print(f"{r:7}{sup:>6}" + "".join(f"{out[key][n][r]['f1']:>16.3f}" for n in out[key]))
        for label, skip in (("macro", ()), ("no PC013", ("PC013",)), ("no PC003/13", ("PC003", "PC013"))):
            macro = lambda n: np.mean([out[key][n][r]["f1"] for r in rules
                                       if out[key][n][r]["support"] >= 10 and r not in skip])
            print(f"{label:13}" + "".join(f"{macro(n):>16.3f}" for n in out[key]) + "  (rules with support>=10)")


if __name__ == "__main__":
    main()
