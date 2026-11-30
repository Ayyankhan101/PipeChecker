"""Train the secret detector (a small MLP over hashed character n-grams) and export it for Rust.

Model: input (1792 hashed sparse features + 14 numbers) -> 24 ReLU units -> 1 sigmoid. About 43k weights.

Evaluation, all on held-out data:
  * test            : real negatives from held-out repositories + hard negatives + positives of seen formats
  * test_unseen     : positives of six token formats never seen in training (recall only)
  * ablations       : key-only and value-only models, to check that neither the key nor the value alone
                      leaks the label (key-only must be much worse than the full model)
  * real false alarms are counted per 1,000 real values

    python3 ml/secrets/train.py
      -> src/ml/secret_model.json, tests/data/secret_golden.json, ml/results/secret_model.json
"""
import json
import pathlib
import sys

import numpy as np
import scipy.sparse as sp
import torch
from sklearn.metrics import average_precision_score, roc_auc_score

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import features as F

REPO = pathlib.Path(__file__).resolve().parents[2]
HIDDEN = 64
KEY_START = F.V_BUCKETS + F.S_BUCKETS


def matrix(rows, mask="full"):
    r, c, v, dense = [], [], [], []
    for i, row in enumerate(rows):
        sparse, d = F.featurize(row["key"], row["value"], row["where"])
        for idx, w in sparse:
            if mask == "key" and idx < KEY_START:
                continue
            if mask == "value" and idx >= KEY_START:
                continue
            r.append(i); c.append(idx); v.append(w)
        dense.append([0.0] * F.N_DENSE if mask == "key" else d)
    X = sp.csr_matrix((v, (r, c)), shape=(len(rows), F.N_SPARSE), dtype=np.float32)
    return sp.hstack([X, sp.csr_matrix(np.array(dense, dtype=np.float32))]).tocsr()


class Net(torch.nn.Module):
    def __init__(self):
        super().__init__()
        self.l1 = torch.nn.Linear(F.N_INPUT, HIDDEN)
        self.l2 = torch.nn.Linear(HIDDEN, 1)
        self.drop = torch.nn.Dropout(0.1)

    def forward(self, x):
        return self.l2(self.drop(torch.relu(self.l1(x)))).squeeze(1)


def fit(Xtr, ytr, Xva, yva, seed=0, epochs=40, wtr=None, log=None):
    torch.manual_seed(seed)
    net = Net()
    opt = torch.optim.AdamW(net.parameters(), lr=3e-3, weight_decay=1e-4)
    lossf = torch.nn.BCEWithLogitsLoss(reduction="none")
    wtr = np.ones(len(ytr), dtype=np.float32) if wtr is None else wtr
    best, state = -1, None
    n = Xtr.shape[0]
    for ep in range(epochs):
        net.train()
        total, seen = 0.0, 0
        perm = np.random.default_rng(seed + ep).permutation(n)
        for i in range(0, n, 512):
            idx = perm[i:i + 512]
            x = torch.tensor(Xtr[idx].toarray()); y = torch.tensor(ytr[idx], dtype=torch.float32)
            opt.zero_grad(); loss = (lossf(net(x), y) * torch.tensor(wtr[idx])).mean(); loss.backward(); opt.step()
            total += float(loss) * len(idx); seen += len(idx)
        net.eval()
        with torch.no_grad():
            pv = torch.sigmoid(net(torch.tensor(Xva.toarray()))).numpy()
        ap = average_precision_score(yva, pv)
        if log is not None:
            log.append(dict(epoch=ep + 1, train_loss=total / seen, val_ap=float(ap)))
        if ap > best:
            best, state = ap, {k: p.clone() for k, p in net.state_dict().items()}
    net.load_state_dict(state); net.eval()
    return net


def predict(net, X):
    out = []
    with torch.no_grad():
        for i in range(0, X.shape[0], 4096):
            out.append(torch.sigmoid(net(torch.tensor(X[i:i + 4096].toarray()))).numpy())
    return np.concatenate(out)


def main():
    rows = [json.loads(l) for l in open(REPO / "ml" / "data" / "secrets" / "dataset.jsonl")]
    by = {s: [r for r in rows if r["split"] == s] for s in ("train", "val", "test", "test_unseen")}
    y = {s: np.array([r["label"] for r in by[s]]) for s in by}
    results = {}
    nets = {}
    for mask in ("full", "key", "value"):
        X = {s: matrix(by[s], mask) for s in by}
        w = np.array([3.0 if r["src"] == "real" else 1.0 for r in by["train"]], dtype=np.float32)  # real negatives count triple
        net = fit(X["train"], y["train"], X["val"], y["val"], wtr=w)
        if mask == "full":
            # Hard-negative mining: negatives that the first model scores >= 0.1 are the ones it would raise false
            # alarms on, so train again with them counting six times. Mined from TRAINING rows only.
            p_train = predict(net, X["train"])
            hard = (y["train"] == 0) & (p_train >= 0.1)
            print(f"mining: {int(hard.sum())} of {int((y['train'] == 0).sum())} training negatives scored >= 0.1", flush=True)
            w2 = w.copy()
            w2[hard] *= 6.0
            net = fit(X["train"], y["train"], X["val"], y["val"], seed=1, wtr=w2)
        nets[mask] = (net, X)
        p_test, p_val = predict(net, X["test"]), predict(net, X["val"])
        # threshold: highest F1 on validation
        grid = np.linspace(0.05, 0.95, 91)
        f1s = [2 * ((p_val >= t) & (y["val"] == 1)).sum() / max((p_val >= t).sum() + y["val"].sum(), 1) for t in grid]
        thr = float(grid[int(np.argmax(f1s))])
        pred = p_test >= thr
        tp = int((pred & (y["test"] == 1)).sum())
        real_neg = np.array([r["src"] == "real" for r in by["test"]])
        hard_neg = np.array([r["src"] == "hardneg" for r in by["test"]])
        unseen_recall = float((predict(net, X["test_unseen"]) >= thr).mean())
        results[mask] = dict(
            threshold=thr, roc_auc=float(roc_auc_score(y["test"], p_test)), pr_auc=float(average_precision_score(y["test"], p_test)),
            precision=tp / max(int(pred.sum()), 1), recall=tp / int(y["test"].sum()),
            seen_format_recall=tp / int(y["test"].sum()), unseen_format_recall=unseen_recall,
            false_alarms_per_1000_real=float(1000 * pred[real_neg].mean()),
            false_alarms_per_1000_hardneg=float(1000 * pred[hard_neg].mean()),
        )
        if mask == "full":
            per = {}
            for split in ("test", "test_unseen"):
                p = predict(net, X[split]) >= thr
                for src in sorted({r["src"] for r in by[split] if r["label"] == 1}):
                    idx = [i for i, r in enumerate(by[split]) if r["src"] == src]
                    per[src + (" (unseen)" if split == "test_unseen" else "")] = float(p[idx].mean())
            results["per_format_recall"] = per
            unseen_scores = predict(net, X["test_unseen"])
            by_provider = {}
            for r, sc in zip(by["test_unseen"], unseen_scores):
                by_provider.setdefault(r.get("provider", "?"), []).append(sc >= thr)
            results["unseen_provider_recall"] = {k: float(np.mean(v)) for k, v in sorted(by_provider.items())}
            kinds = {}
            for r, sc in zip(by["test_unseen"], unseen_scores):
                kinds.setdefault(r.get("kind", "?"), []).append(sc >= thr)
            results["unseen_recall_by_kind"] = {k: float(np.mean(v)) for k, v in kinds.items()}
        print(mask, {k: round(v, 4) for k, v in results[mask].items()}, flush=True)

    net = nets["full"][0]
    sd = {k: v.detach().numpy() for k, v in net.state_dict().items()}
    model = dict(
        version=2, hidden=HIDDEN, confirm_threshold=0.2, sure_threshold=0.5, n_sparse=F.N_SPARSE, n_dense=F.N_DENSE, threshold=results["full"]["threshold"],
        w1=[float(f"{x:.4f}") for x in sd["l1.weight"].T.reshape(-1)],  # row i = weights of input i, HIDDEN each
        b1=[float(f"{x:.4f}") for x in sd["l1.bias"]], w2=[float(f"{x:.4f}") for x in sd["l2.weight"].reshape(-1)],
        b2=float(f"{sd['l2.bias'][0]:.4f}"))
    out = REPO / "src" / "ml"
    out.mkdir(exist_ok=True)
    (out / "secret_model.json").write_text(json.dumps(model, separators=(",", ":")))

    # Golden vectors: the exact scores of the *exported (rounded)* model, so the Rust port is checked against it.
    w1 = np.array(model["w1"], dtype=np.float32).reshape(F.N_INPUT, HIDDEN)
    b1, w2, b2 = np.array(model["b1"], dtype=np.float32), np.array(model["w2"], dtype=np.float32), np.float32(model["b2"])

    def exported_score(key, value, where):
        sparse, dense = F.featurize(key, value, where)
        h = b1.copy()
        for i, w in sparse:
            h += np.float32(w) * w1[i]
        for j, d in enumerate(dense):
            h += np.float32(d) * w1[F.N_SPARSE + j]
        h = np.maximum(h, 0)
        z = float(h @ w2 + b2)
        return 1.0 / (1.0 + np.exp(-z))

    cases = [("API_KEY", "abc123", "env-step"), ("token", "ghp_" + "aB3dE" * 7 + "x", "with"), ("GITHUB_TOKEN", "${{ github.token }}", "env-step"),
             ("PASSWORD", "", "env-job"), ("DB", "postgres://admin:s3cr3t@db.example.com:5432/app", "env-workflow"),
             ("COMMIT", "3f2a9c1d4e5b6a7f8091a2b3c4d5e6f708192a3b", "env-step"), ("camelCaseKey", "Wörld-ünïcode-値", "with"),
             ("K", "x" * 300, "env-step"), ("", "value", "env-step"), ("NODE_VERSION", "20.11.1", "env-step")]
    cases += [(r["key"], r["value"], r["where"]) for r in by["test"][:25]]
    golden = [dict(key=k, value=v, where=w, score=float(exported_score(k, v, w))) for k, v, w in cases]
    (REPO / "tests" / "data").mkdir(exist_ok=True)
    (REPO / "tests" / "data" / "secret_golden.json").write_text(json.dumps(golden, indent=1))
    (REPO / "ml" / "results").mkdir(exist_ok=True)
    (REPO / "ml" / "results" / "secret_model.json").write_text(json.dumps(results, indent=1))
    print("exported", (out / "secret_model.json").stat().st_size // 1024, "KB;", len(golden), "golden vectors")


if __name__ == "__main__":
    main()
