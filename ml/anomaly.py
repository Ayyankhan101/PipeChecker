"""Anomaly detection on whole workflows: which files look unusual compared with thousands of normal ones?

No labels exist for "anomalous", so three checks are used on held-out repositories:
  1. Injection test: copy each test workflow, inject one realistic oddity (a remote script piped to a shell,
     write-all permissions, a cloud deploy step, a removed checkout, ...), and ask whether the mutated copy
     scores as more anomalous than its original ("paired accuracy", 0.5 = chance).
  2. Confound check: the same test for two trivial scores, workflow size and the fraction of never-seen tokens.
  3. Linter overlap and the most anomalous workflows with the tokens that make them stand out.

Models (fit on train repositories only): Isolation Forest on an SVD of token counts, and a neural autoencoder
(a network trained to rebuild the tokens of normal workflows; unusual tokens are rebuilt badly).

    python3 ml/anomaly.py ml/data/v3.jsonl   ->  ml/results/anomaly.json
"""
import json
import pathlib
import subprocess
import sys
import tempfile

import numpy as np
import scipy.sparse as sp
import torch
import yaml
from sklearn.decomposition import TruncatedSVD
from sklearn.ensemble import IsolationForest

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import dataset

ROOT = pathlib.Path(__file__).resolve().parent
REPO = ROOT.parent
DUMP = REPO / "target" / "release" / "examples" / "dump_graph"
TYPES = ("k:", "v:", "r:", "s:", "b:", "n:", "un:", "ur:", "r2:")
MIN_REPOS = 3  # a token must occur in this many training repositories to be in the vocabulary


def workflow_tokens(g):
    """All tokens of a workflow: every job plus the workflow-level ones, summed."""
    bag = {}
    for bag_in in [n["tokens"] for n in g["nodes"]] + [g["graph"]["tokens"]]:
        for t, c in bag_in.items():
            if t.startswith(TYPES):
                bag[t] = bag.get(t, 0) + c
    return bag


def build_vocab(graphs):
    seen = {}
    for g in graphs:
        for t in workflow_tokens(g):
            seen.setdefault(t, set()).add(g["repo"])
    keep = sorted(t for t, r in seen.items() if len(r) >= MIN_REPOS)
    return {t: i for i, t in enumerate(keep)}


def vectorise(graphs, vocab):
    """Returns binary presence X, log-count matrix C, fraction of tokens unseen in training, token count."""
    rows, cols, vals, unk, size = [], [], [], [], []
    for r, g in enumerate(graphs):
        bag = workflow_tokens(g)
        total = sum(bag.values())
        unseen = sum(c for t, c in bag.items() if t not in vocab)
        for t, c in bag.items():
            if t in vocab:
                rows.append(r); cols.append(vocab[t]); vals.append(c)
        unk.append(unseen / max(total, 1)); size.append(total)
    C = sp.csr_matrix((vals, (rows, cols)), shape=(len(graphs), len(vocab)), dtype=np.float32)
    X = (C > 0).astype(np.float32)
    C.data = np.log1p(C.data)
    return X, C, np.array(unk), np.array(size, dtype=float)


class AutoEncoder(torch.nn.Module):
    def __init__(self, d, k=48):
        super().__init__()
        self.enc = torch.nn.Sequential(torch.nn.Dropout(0.2), torch.nn.Linear(d, 256), torch.nn.ReLU(), torch.nn.Linear(256, k))
        self.dec = torch.nn.Sequential(torch.nn.ReLU(), torch.nn.Linear(k, 256), torch.nn.ReLU(), torch.nn.Linear(256, d))

    def forward(self, x):
        return self.dec(self.enc(x))


def fit_autoencoder(Xtr, epochs=150, seed=0):
    torch.manual_seed(seed)
    X = torch.tensor(Xtr.toarray())
    net = AutoEncoder(X.shape[1])
    opt = torch.optim.AdamW(net.parameters(), lr=2e-3, weight_decay=1e-4)
    for _ in range(epochs):
        net.train(); opt.zero_grad()
        loss = torch.nn.functional.binary_cross_entropy_with_logits(net(X), X)
        loss.backward(); opt.step()
    net.eval()
    return net


def ae_scores(net, X):
    """Average surprise of the tokens a workflow contains, and the single most surprising token."""
    x = torch.tensor(X.toarray())
    with torch.no_grad():
        p = torch.sigmoid(net(x)).clamp(1e-6, 1 - 1e-6)
    surprise = -torch.log(p) * x  # only tokens that are present
    n = x.sum(1).clamp(min=1)
    return (surprise.sum(1) / n).numpy(), surprise.max(1).values.numpy(), surprise.numpy()


class Scorers:
    """Fits all scorers on training workflows and scores any list of graphs."""

    def __init__(self, train):
        self.vocab = build_vocab(train)
        Xtr, Ctr, _, _ = vectorise(train, self.vocab)
        self.svd = TruncatedSVD(40, random_state=0).fit(Ctr)
        self.iforest = IsolationForest(n_estimators=300, random_state=0).fit(self.svd.transform(Ctr))
        self.net = fit_autoencoder(Xtr)

    def score(self, graphs):
        X, C, unk, size = vectorise(graphs, self.vocab)
        mean_s, max_s, per_token = ae_scores(self.net, X)
        return {
            "isolation_forest": -self.iforest.score_samples(self.svd.transform(C)),
            "autoencoder_mean": mean_s,
            "autoencoder_max": max_s,
            "baseline_unseen_tokens": unk,
            "baseline_size": size,
        }, per_token


# ------------------------------------------------------------------ mutations
def load(path):
    doc = yaml.safe_load(open(path))
    if isinstance(doc, dict) and True in doc:  # YAML 1.1 reads the key `on` as the boolean True
        doc["on"] = doc.pop(True)
    return doc


def jobs_of(doc):
    return [j for j in doc["jobs"].values() if isinstance(j, dict) and isinstance(j.get("steps"), list)]


def m_remote_script(doc):
    jobs_of(doc)[0]["steps"].append({"run": "curl -sSL https://get.example.sh/install | sudo bash"})


def m_write_all(doc):
    doc["permissions"] = "write-all"


def m_cloud_deploy(doc):
    jobs_of(doc)[0]["steps"] += [{"uses": "aws-actions/configure-aws-credentials@v4"},
                                 {"run": "aws s3 sync ./build s3://prod-bucket --delete"}]


def m_drop_checkout(doc):
    for j in jobs_of(doc):
        j["steps"] = [s for s in j["steps"] if not str(s.get("uses", "")).startswith("actions/checkout")]


def m_echo_secret(doc):
    jobs_of(doc)[0]["steps"].append({"run": "echo ${{ secrets.DEPLOY_TOKEN }} > token.txt && cat token.txt"})


def m_odd_trigger(doc):
    doc["on"] = {"pull_request_target": {"types": ["opened"]}, "workflow_run": {"workflows": ["x"], "types": ["completed"]}}


MUTATIONS = {
    "remote script piped to shell": m_remote_script,
    "write-all permissions": m_write_all,
    "cloud deploy step added": m_cloud_deploy,
    "checkout step removed": m_drop_checkout,
    "secret echoed to a file": m_echo_secret,
    "risky trigger swapped in": m_odd_trigger,
}


def dump_files(paths):
    """Run the Rust dump over files in chunks. Returns {path: graph}."""
    out = {}
    for i in range(0, len(paths), 300):
        res = subprocess.run([str(DUMP), *map(str, paths[i:i + 300])], capture_output=True, text=True, cwd=REPO)
        for line in res.stdout.splitlines():
            g = json.loads(line)
            g["repo"] = "x"
            out[g["file"]] = g
    return out


def injection_test(scorers, test):
    tmp = pathlib.Path(tempfile.mkdtemp())
    jobs = {}
    for name, fn in MUTATIONS.items():
        for k, g in enumerate(test):
            try:
                doc = load(REPO / g["file"])
                fn(doc)
                p = tmp / f"{name.replace(' ', '_')}__{k}.yml"
                p.write_text(yaml.safe_dump(doc, sort_keys=False))
                jobs[str(p)] = (name, k)
            except Exception:
                continue
    dumped = dump_files(list(jobs))
    base, _ = scorers.score(test)
    result = {}
    for name in MUTATIONS:
        idx = [jobs[p][1] for p in dumped if jobs[p][0] == name]
        graphs = [dumped[p] for p in dumped if jobs[p][0] == name]
        mut, _ = scorers.score(graphs)
        result[name] = {"n": len(idx)}
        for s in base:
            result[name][s] = float(np.mean(mut[s] > base[s][idx]))
    return result



def transplant_test(scorers, test, seed=0):
    """Fairer test: swap the steps of a job for the steps of a real job from (A) a workflow in a DIFFERENT
    repository or (B) another workflow of the SAME repository. Sizes are comparable, no new words appear, so
    only context mismatch can separate them. Reports P(score A > score B); 0.5 means no detection."""
    import random
    rng = random.Random(seed)
    by_repo = {}
    for g in test:
        by_repo.setdefault(g["repo"], []).append(g)
    tmp = pathlib.Path(tempfile.mkdtemp())
    pairs = []
    for k, g in enumerate(test):
        same = [h for h in by_repo[g["repo"]] if h is not g]
        other = [h for h in test if h["repo"] != g["repo"]]
        if not same:
            continue
        try:
            donors = []
            for pool in (other, same):
                for _ in range(10):
                    d = load(REPO / rng.choice(pool)["file"])
                    js = jobs_of(d)
                    if js:
                        donors.append(js[0]["steps"]); break
            if len(donors) < 2:
                continue
            files = []
            for tag, steps in zip("AB", donors):
                doc = load(REPO / g["file"])
                jobs_of(doc)[0]["steps"] = steps
                p = tmp / f"{tag}__{k}.yml"
                p.write_text(yaml.safe_dump(doc, sort_keys=False))
                files.append(str(p))
            pairs.append((k, *files))
        except Exception:
            continue
    dumped = dump_files([f for _, a, b in pairs for f in (a, b)])
    keep = [(k, a, b) for k, a, b in pairs if a in dumped and b in dumped]
    A, _ = scorers.score([dumped[a] for _, a, _ in keep])
    B, _ = scorers.score([dumped[b] for _, _, b in keep])
    out = {"pairs": len(keep)}
    for name in A:
        out[name] = float(np.mean(A[name] > B[name]) + 0.5 * np.mean(A[name] == B[name]))
    out["mean_size_other_repo"] = float(A["baseline_size"].mean())
    out["mean_size_same_repo"] = float(B["baseline_size"].mean())
    return out


def top_tokens(per_token, vocab_items, row, k=4):
    idx = np.argsort(-per_token[row])[:k]
    return [vocab_items[i] for i in idx if per_token[row][i] > 0]


def main():
    graphs = dataset.load(sys.argv[1])
    train, val, test = dataset.split_by_repo(graphs)
    scorers = Scorers(train)
    vocab_items = [t for t, _ in sorted(scorers.vocab.items(), key=lambda kv: kv[1])]
    print("vocabulary:", len(vocab_items), "tokens; train/test workflows:", len(train), len(test), flush=True)

    inj = injection_test(scorers, test)
    names = ["isolation_forest", "autoencoder_mean", "autoencoder_max", "baseline_unseen_tokens", "baseline_size"]
    print(f"{'injected oddity':32}" + "".join(f"{n[:14]:>16}" for n in names))
    for m, r in inj.items():
        print(f"{m:32}" + "".join(f"{r[n]:>16.2f}" for n in names))

    tr = transplant_test(scorers, test)
    print("\ntransplant test (real job from another repository vs from the same repository), P(other > same):")
    print(f"  pairs {tr['pairs']}, mean size other/same repo {tr['mean_size_other_repo']:.0f}/{tr['mean_size_same_repo']:.0f}")
    print("  " + "  ".join(f"{n[:18]} {tr[n]:.2f}" for n in names), flush=True)

    # Linter overlap and the top of the ranking, on held-out workflows.
    sc, per_token = scorers.score(test)
    flagged = np.array([any(l for n in g["nodes"] for l in n["labels"]) or bool(g["graph"]["labels"]) for g in test])
    n_issues = np.array([sum(len(n["labels"]) for n in g["nodes"]) + len(g["graph"]["labels"]) for g in test])
    overlap = {}
    for s in names:
        top = np.argsort(-sc[s])[: max(len(test) // 20, 1)]
        overlap[s] = dict(top5pct_with_linter_findings=float(flagged[top].mean()),
                          corr_with_size=float(np.corrcoef(sc[s], sc["baseline_size"])[0, 1]),
                          corr_with_linter_findings=float(np.corrcoef(sc[s], n_issues)[0, 1]))
    print("overall share of test workflows with a linter finding:", round(float(flagged.mean()), 3))
    for s, o in overlap.items():
        print(f"{s:26} top-5% with findings {o['top5pct_with_linter_findings']:.2f}   corr(size) {o['corr_with_size']:+.2f}"
              f"   corr(findings) {o['corr_with_linter_findings']:+.2f}")

    order = np.argsort(-sc["autoencoder_mean"])[:25]
    top = [dict(file=pathlib.Path(test[i]["file"]).name, score=round(float(sc["autoencoder_mean"][i]), 3),
                jobs=len(test[i]["nodes"]), size=int(sc["baseline_size"][i]),
                surprising_tokens=top_tokens(per_token, vocab_items, i)) for i in order]
    out = pathlib.Path(__file__).parent / "results" / "anomaly.json"
    out.write_text(json.dumps(dict(injection=inj, transplant=tr, overlap=overlap, top_anomalies=top,
                                   share_with_findings=float(flagged.mean()), vocabulary=len(vocab_items)), indent=1))
    print("wrote", out)


if __name__ == "__main__":
    main()
