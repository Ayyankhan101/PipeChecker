"""Load `dump_graph` JSONL, dedupe, split by repository, batch into sparse matrices.

One batch = many workflow graphs stacked into one block-diagonal graph:
  X      (N x D) csr  log1p hashed token counts, one row per job
  A_hat  (N x N) csr  D^-1/2 (A + I) D^-1/2 over the symmetrised `needs` edges
  Y      (N x R)      multi-hot rule labels per job
  gid    (N,)         graph index of each node
Passing use_edges=False gives A_hat = I, i.e. the no-edge MLP baseline run
through the very same code path.
"""
import hashlib
import json
import numpy as np
import scipy.sparse as sp

MIN_POSITIVES = 40  # a rule needs this many positive jobs in train to be modelled


def load(path):
    graphs, seen = [], set()
    for line in open(path):
        g = json.loads(line)
        if not g["nodes"]:
            continue
        # Copy-pasted workflows are common; drop exact structural duplicates.
        key = hashlib.md5(json.dumps(
            [[n["features"]["idx"], n["features"]["val"], n["labels"]] for n in g["nodes"]]
            + [g["edges"]]).encode()).hexdigest()
        if key in seen:
            continue
        seen.add(key)
        parts = g["file"].split("/")[-1].split("__")
        g["repo"] = "/".join(parts[:2])
        graphs.append(g)
    return graphs


def split_by_repo(graphs, seed=0, frac=(0.7, 0.15, 0.15)):
    """Every repo lands in exactly one split, so near-identical files never leak."""
    def bucket(repo):
        h = int(hashlib.md5(f"{seed}:{repo}".encode()).hexdigest(), 16) % 1000 / 1000
        return 0 if h < frac[0] else (1 if h < frac[0] + frac[1] else 2)
    out = ([], [], [])
    for g in graphs:
        out[bucket(g["repo"])].append(g)
    return out


def choose_rules(train_graphs):
    counts = {}
    for g in train_graphs:
        for n in g["nodes"]:
            for c in n["labels"]:
                counts[c] = counts.get(c, 0) + 1
    return sorted(c for c, k in counts.items() if k >= MIN_POSITIVES)


def batch(graphs, rules, use_edges=True):
    dim = graphs[0]["feature_dim"]
    rows, cols, vals, ei, ej, gid = [], [], [], [], [], []
    ycode = {r: i for i, r in enumerate(rules)}
    ylist = []
    off = 0
    for gi, g in enumerate(graphs):
        for k, n in enumerate(g["nodes"]):
            f = n["features"]
            rows += [off + k] * len(f["idx"])
            cols += f["idx"]
            vals += f["val"]
            ylist.append([ycode[c] for c in n["labels"] if c in ycode])
            gid.append(gi)
        if use_edges:
            for a, b in g["edges"]:
                ei += [off + a, off + b]
                ej += [off + b, off + a]
        off += len(g["nodes"])
    X = sp.csr_matrix((np.log1p(vals), (rows, cols)), shape=(off, dim), dtype=np.float32)
    A = sp.csr_matrix((np.ones(len(ei)), (ei, ej)), shape=(off, off))
    A.data[:] = 1.0  # collapse duplicate edges
    A = A + sp.eye(off)
    d = np.asarray(A.sum(1)).ravel() ** -0.5
    A_hat = (sp.diags(d) @ A @ sp.diags(d)).tocsr().astype(np.float32)
    Y = np.zeros((off, len(rules)), dtype=np.float32)
    for i, ys in enumerate(ylist):
        Y[i, ys] = 1.0
    return X, A_hat, Y, np.array(gid)
