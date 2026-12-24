"""The distillation experiment. Rules: docs/superpowers/plans/2026-12-24-secret-distillation.md

    python3 ml/secrets/distill.py transfer      # build the unlabelled practice strings, print their SHA-256
    python3 ml/secrets/distill.py search alone|self|big
    python3 ml/secrets/distill.py seeds alone|self|big
    python3 ml/secrets/distill.py teacher       # the development go/no-go check for ModernBERT

`big` and `teacher` need ml/data/secrets/teacher/chosen.json (the two fold teachers) and their predictions.
"""
import argparse
import hashlib
import json
import pathlib
import random
import string
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))

import numpy as np  # noqa: E402
import torch  # noqa: E402
from sklearn.metrics import average_precision_score  # noqa: E402

import features as F  # noqa: E402
from evaluate import DATA, NEW_MODEL, run_rust  # noqa: E402
from forest import Forest  # noqa: E402
from teacher import OUT as TEACHERS, fold_of  # noqa: E402
from train import HIDDEN, matrix  # noqa: E402

REPO = pathlib.Path(__file__).resolve().parents[2]
TRANSFER = DATA / "transfer.jsonl"
CANDIDATES = DATA / "candidates"
RESULTS = REPO / "ml" / "results"
ARMS = ("alone", "self", "big")
SHIPPED_CONFIG = dict(init="scratch", lr=3e-3, wd=1e-4, dropout=0.1, epochs=40, hard=6, a=1.0, T=1, w_tf=0.0)


def read(path):
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f]


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


# ---- transfer set ------------------------------------------------------------------------------------

def build_transfer():
    rng = random.Random(11)
    train = [r for r in read(DATA / "dataset.jsonl") if r["split"] == "train"]
    pos = [r for r in train if r["label"] == 1]
    neg = [r for r in train if r["label"] == 0]
    sep = [r for r in pos if any(c in "_-.:" for c in r["value"][:20])]
    known = {r["value"] for r in train}
    charsets = [string.hexdigits[:16], string.ascii_lowercase + string.digits, string.ascii_letters + string.digits,
                string.ascii_letters + string.digits + "-_"]

    def head(r):
        return r["value"][:rng.randint(3, 12)]

    def splice():
        a, b = rng.choice(pos), rng.choice(pos)
        return a, head(a) + b["value"][rng.randint(3, max(3, len(b["value"]) - 8)):]

    def new_body():
        a = rng.choice(pos)
        chars = rng.choice(charsets)
        return a, a["value"][:rng.randint(0, 12)] + "".join(rng.choice(chars) for _ in range(rng.randint(12, 80)))

    def swap_separators():
        a = rng.choice(sep)
        first = "".join(rng.choice([s for s in "_-." if s != c]) if c in "_-.:" else c for c in a["value"][:20])
        return a, first + a["value"][20:]

    def cut():
        a = rng.choice(pos)
        return a, a["value"][:rng.randint(6, max(6, len(a["value"]) - 1))]

    def head_and_negative():
        a = rng.choice(pos)
        return a, head(a) + rng.choice(neg)["value"]

    def negative_splice():
        a, b = rng.choice(neg), rng.choice(neg)
        first = a["value"][:rng.randint(1, max(1, len(a["value"])))]
        return a, first + b["value"][rng.randint(0, max(0, len(b["value"]) - 1)):]

    out = []
    for count, make in ((16000, splice), (10000, new_body), (4000, swap_separators), (6000, cut),
                        (8000, head_and_negative), (6000, negative_splice)):
        made = 0
        while made < count:
            row, value = make()
            value = value[:F.MAX_CHARS]
            if not value or value in known:
                continue
            made += 1
            out.append(dict(key=row["key"], value=value, where=row["where"], src=make.__name__))
    TRANSFER.write_text("".join(json.dumps(r) + "\n" for r in out))
    print(len(out), "transfer rows, sha256", sha(TRANSFER))


# ---- scoring -----------------------------------------------------------------------------------------

def logit(p):
    p = np.clip(p, 1e-7, 1 - 1e-7)
    return np.log(p / (1 - p))


def sigmoid(z):
    return 1 / (1 + np.exp(-z))


class Part:
    """One set of rows with everything that does not depend on the network being scored."""

    def __init__(self, rows):
        self.rows = rows
        rust = run_rust(rows)
        self.heuristic = np.array([s["heuristic"] for s in rust])
        self.skip = np.array([s["exact_skip"] for s in rust])
        self.shipped = np.array([s["ml"] for s in rust])  # the shipped network + forest
        self.X = matrix(rows)
        trees = Forest()
        self.forest = np.array([trees.z_features(*F.featurize(r["key"], r["value"], r["where"]), F.N_SPARSE)
                                for r in rows])

    def with_forest(self, net_scores):
        return sigmoid((logit(net_scores) + self.forest) / 2)

    def flags(self, scores, confirm, sure):
        return ~self.skip & ((self.heuristic & (scores >= confirm)) | (scores >= sure))


def weights_of(model):
    """(w1, b1, w2, b2) of an exported network, as the Rust code reads it."""
    w1 = np.array(model["w1"], np.float32).reshape(F.N_INPUT, model["hidden"])
    return w1, np.array(model["b1"], np.float32), np.array(model["w2"], np.float32), np.float32(model["b2"])


def scores_of(model, X):
    w1, b1, w2, b2 = weights_of(model)
    hidden = np.maximum(np.asarray(X @ w1) + b1, 0)
    return sigmoid((hidden @ w2 + b2).astype(np.float64))


def thresholds(val, scores):
    """The frozen rule: most recall on val with no more flags than the shipped detector on each kind of negative."""
    labels = np.array([r["label"] for r in val.rows])
    real = np.array([r["src"] == "real" for r in val.rows])
    hard = np.array([r["src"] == "hardneg" for r in val.rows])
    shipped = val.flags(val.shipped, 0.2, 0.5)
    budget_real, budget_hard = int(shipped[real].sum()), int(shipped[hard].sum())
    best = None
    grid = np.round(np.arange(0.01, 1.0, 0.01), 2)
    for i, sure in enumerate(grid):
        for confirm in grid[:i + 1]:
            flags = val.flags(scores, confirm, sure)
            n_real, n_hard = int(flags[real].sum()), int(flags[hard].sum())
            if n_real > budget_real or n_hard > budget_hard:
                continue
            key = (int(flags[labels == 1].sum()), -(n_real + n_hard), float(sure), float(confirm))
            if best is None or key > best[0]:
                best = (key, n_real, n_hard)
    (hits, _, sure, confirm), n_real, n_hard = best
    return dict(confirm=confirm, sure=sure, val_recall=hits / int(labels.sum()), val_real_flags=n_real,
                val_hard_flags=n_hard)


def dev_score(val, unseen, val_scores, unseen_scores):
    out = thresholds(val, val_scores)
    flags = unseen.flags(unseen_scores, out["confirm"], out["sure"])
    providers = {}
    for r, f in zip(unseen.rows, flags):
        providers.setdefault(r["provider"], []).append(bool(f))
    out["unseen_recall"] = float(flags.mean())
    out["providers"] = {p: float(np.mean(v)) for p, v in sorted(providers.items())}
    return out


def dev_parts():
    rows = read(DATA / "dataset.jsonl")
    return (Part([r for r in rows if r["split"] == "val"]), Part([r for r in rows if r["split"] == "test_unseen"]))


# ---- the student -------------------------------------------------------------------------------------

class Net(torch.nn.Module):
    def __init__(self, dropout, start=None):
        super().__init__()
        self.l1 = torch.nn.Linear(F.N_INPUT, HIDDEN)
        self.l2 = torch.nn.Linear(HIDDEN, 1)
        self.drop = torch.nn.Dropout(dropout)
        if start is not None:
            w1, b1, w2, b2 = weights_of(start)
            with torch.no_grad():
                self.l1.weight.copy_(torch.tensor(w1.T))
                self.l1.bias.copy_(torch.tensor(b1))
                self.l2.weight.copy_(torch.tensor(w2[None, :]))
                self.l2.bias.fill_(float(b2))

    def forward(self, x):
        return self.l2(self.drop(torch.relu(self.l1(x)))).squeeze(1)

    def export(self):
        sd = {k: v.detach().numpy() for k, v in self.state_dict().items()}
        return dict(version=2, hidden=HIDDEN, confirm_threshold=0.2, sure_threshold=0.5, n_sparse=F.N_SPARSE,
                    n_dense=F.N_DENSE, threshold=0.5,
                    w1=[float(f"{x:.4f}") for x in sd["l1.weight"].T.reshape(-1)],
                    b1=[float(f"{x:.4f}") for x in sd["l1.bias"]],
                    w2=[float(f"{x:.4f}") for x in sd["l2.weight"].reshape(-1)], b2=float(f"{sd['l2.bias'][0]:.4f}"))


class Training:
    """Training rows, then (for the arms that use them) the transfer rows, with the teacher's score of each."""

    def __init__(self, arm):
        rows = [r for r in read(DATA / "dataset.jsonl") if r["split"] == "train"]
        self.n = len(rows)
        self.y = np.array([r["label"] for r in rows], np.float32)
        self.weight = np.array([3.0 if r["src"] == "real" else 1.0 for r in rows], np.float32)
        transfer = read(TRANSFER) if arm != "alone" else []
        self.X = matrix(rows + transfer)
        if arm == "self":
            self.teacher = logit(np.array([s["ml"] for s in run_rust(rows + transfer)])).astype(np.float32)
        elif arm == "big":
            self.teacher = big_teacher(rows, transfer)
        else:
            self.teacher = None


def big_teacher(rows, transfer):
    """A training row is graded by the fold teacher that did not train on it; a transfer row by both."""
    names = json.load(open(TEACHERS / "chosen.json"))  # [fold 0 teacher, fold 1 teacher]
    everything = read(DATA / "dataset.jsonl")
    is_train = np.array([r["split"] == "train" for r in everything])
    z = [np.load((DATA / "dataset.jsonl").with_suffix(f".{n}.npy"))[is_train] for n in names]
    fold = np.array([fold_of(r["value"]) for r in rows])
    graded = np.where(fold == 0, z[1], z[0])
    both = [np.load(TRANSFER.with_suffix(f".{n}.npy")) for n in names]
    return np.concatenate([graded, (both[0] + both[1]) / 2]).astype(np.float32)


def fit_round(data, val, config, weight, seed):
    torch.manual_seed(seed)
    start = json.load(open(NEW_MODEL)) if config["init"] == "shipped" else None
    net = Net(config["dropout"], start)
    opt = torch.optim.AdamW(net.parameters(), lr=config["lr"], weight_decay=config["wd"])
    bce = torch.nn.functional.binary_cross_entropy_with_logits
    n = data.X.shape[0]
    a, T = config["a"], config["T"]
    labels = np.array([r["label"] for r in val.rows])
    y, w = torch.tensor(data.y), torch.tensor(weight)
    soft = None if data.teacher is None else torch.sigmoid(torch.tensor(data.teacher) / T)
    best, state = -1.0, None
    for epoch in range(config["epochs"]):
        net.train()
        perm = np.random.default_rng(seed + epoch).permutation(n)
        for i in range(0, n, 512):
            idx = perm[i:i + 512]
            z = net(torch.tensor(data.X[idx].toarray()))
            if soft is None:  # no teacher: the training rows are all there is
                loss = bce(z, y[idx], reduction="none") * w[idx]
            else:
                mine = torch.from_numpy(idx < data.n)
                row = torch.from_numpy(idx[idx < data.n])
                loss = T * T * bce(z / T, soft[idx], reduction="none")
                labelled = a * bce(z[mine], y[row], reduction="none") + (1 - a) * loss[mine]
                loss = loss * config["w_tf"]
                loss[mine] = labelled * w[row]
            opt.zero_grad()
            loss.mean().backward()
            opt.step()
        net.eval()
        with torch.no_grad():
            p = torch.sigmoid(net(torch.tensor(val.X.toarray()))).numpy()
        ap = average_precision_score(labels, p)
        if ap > best:
            best, state = ap, {k: v.clone() for k, v in net.state_dict().items()}
    net.load_state_dict(state)
    net.eval()
    return net


def fit(data, val, config, seed):
    """The shipped recipe: train, then train again with the training negatives it would flag counting more."""
    net = fit_round(data, val, config, data.weight, 100 * seed)
    with torch.no_grad():
        p = np.concatenate([torch.sigmoid(net(torch.tensor(data.X[i:min(i + 4096, data.n)].toarray()))).numpy()
                            for i in range(0, data.n, 4096)])
    weight = data.weight.copy()
    weight[(data.y == 0) & (p >= 0.1)] *= config["hard"]
    return fit_round(data, val, config, weight, 100 * seed + 1).export()


def configs(arm):
    """24 settings; the common part is the same in every arm, and `a`, `T`, `w_tf` the same in self and big."""
    common, extra = random.Random(5), random.Random(6)
    out = [dict(SHIPPED_CONFIG)]
    for _ in range(23):
        out.append(dict(init=common.choice(["scratch", "shipped"]), lr=10 ** common.uniform(-4, -2),
                        wd=common.choice([0.0, 1e-4, 1e-3]), dropout=common.choice([0.0, 0.1, 0.3]),
                        epochs=common.choice([10, 20, 40]), hard=common.choice([1, 6, 12])))
    for c in out:
        distill = dict(a=extra.choice([0.3, 0.6, 0.9]), T=extra.choice([1, 2, 4]), w_tf=extra.choice([0.3, 1.0]))
        c.update(distill if arm != "alone" else dict(a=1.0, T=1, w_tf=0.0))
    return out


def evaluate_model(model, val, unseen):
    v, u = scores_of(model, val.X), scores_of(model, unseen.X)
    out = dev_score(val, unseen, val.with_forest(v), unseen.with_forest(u))
    out["network_alone"] = dev_score(val, unseen, v, u)
    return out


def search(arm):
    val, unseen = dev_parts()
    data = Training(arm)
    path = RESULTS / f"secret_distill_search_{arm}.json"
    done = json.load(open(path)) if path.exists() else []
    for i, config in enumerate(configs(arm)):
        if i < len(done):
            continue
        r = evaluate_model(fit(data, val, config, 0), val, unseen)
        done.append(dict(config=config, unseen_recall=r["unseen_recall"], val_recall=r["val_recall"],
                         confirm=r["confirm"], sure=r["sure"],
                         network_alone_unseen=r["network_alone"]["unseen_recall"]))
        path.write_text(json.dumps(done, indent=1) + "\n")
        print(f"{arm} {i + 1}/24 unseen {r['unseen_recall']:.4f} val {r['val_recall']:.4f} {config}", flush=True)


def seeds(arm):
    val, unseen = dev_parts()
    data = Training(arm)
    found = json.load(open(RESULTS / f"secret_distill_search_{arm}.json"))
    assert len(found) == 24, "finish the search first"
    best = max(found, key=lambda r: (r["unseen_recall"], r["val_recall"]))["config"]
    CANDIDATES.mkdir(exist_ok=True)
    out = []
    for s in range(10):
        model = fit(data, val, best, s)
        path = CANDIDATES / f"{arm}-s{s}.json"
        path.write_text(json.dumps(model, separators=(",", ":")))
        r = evaluate_model(model, val, unseen)
        out.append(dict(seed=s, sha256=sha(path), unseen_recall=r["unseen_recall"], val_recall=r["val_recall"],
                        confirm=r["confirm"], sure=r["sure"], network_alone=r["network_alone"]))
        print(f"{arm} seed {s} unseen {r['unseen_recall']:.4f} val {r['val_recall']:.4f}", flush=True)
    candidate = max(out, key=lambda r: (r["unseen_recall"], r["val_recall"]))["seed"]
    (RESULTS / f"secret_distill_seeds_{arm}.json").write_text(
        json.dumps(dict(config=best, candidate_seed=candidate, seeds=out), indent=1) + "\n")
    print(f"{arm}: candidate is seed {candidate}, sha256 {out[candidate]['sha256']}")


def teacher_gate():
    val, unseen = dev_parts()
    names = json.load(open(TEACHERS / "chosen.json"))
    everything = read(DATA / "dataset.jsonl")
    z = sum(np.load((DATA / "dataset.jsonl").with_suffix(f".{n}.npy")).astype(np.float64) for n in names) / 2
    split = np.array([r["split"] for r in everything])
    big = dev_score(val, unseen, sigmoid(z[split == "val"]), sigmoid(z[split == "test_unseen"]))
    shipped = dev_score(val, unseen, val.shipped, unseen.shipped)
    better = sum(big["providers"][p] > shipped["providers"][p] for p in big["providers"])
    worse = sum(big["providers"][p] < shipped["providers"][p] for p in big["providers"])
    passed = big["unseen_recall"] >= shipped["unseen_recall"] + 0.02 and better > worse
    out = dict(teachers=names, teacher=big, shipped=shipped, providers_better=better, providers_worse=worse,
               passed=bool(passed))
    (RESULTS / "secret_distill_teacher.json").write_text(json.dumps(out, indent=1) + "\n")
    for name, r in (("teacher", big), ("shipped", shipped)):
        print(f"{name}: unseen {r['unseen_recall']:.4f} val {r['val_recall']:.4f} at {r['confirm']}/{r['sure']} "
              f"(val flags: {r['val_real_flags']} real, {r['val_hard_flags']} look-alike)")
    print(f"providers better {better}, worse {worse}: {'PASS' if passed else 'FAIL'}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=("transfer", "search", "seeds", "teacher"))
    parser.add_argument("arm", nargs="?", choices=ARMS)
    args = parser.parse_args()
    torch.set_num_threads(4)
    if args.command == "transfer":
        build_transfer()
    elif args.command == "teacher":
        teacher_gate()
    else:
        {"search": search, "seeds": seeds}[args.command](args.arm)
