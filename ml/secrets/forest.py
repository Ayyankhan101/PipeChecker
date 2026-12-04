"""Reference evaluator for the exported gradient-boosted forest (src/ml/secret_trees.json).

Format (flat arrays per tree, node 0 is the root):
  f  split feature index, -1 for a leaf          t  threshold: go left when x[f] <= t
  l  left child                                  r  right child
  v  node value (leaf output for leaves; for internal nodes the value the tree would give if it stopped there,
     which is what the per-feature contributions are computed from)

The forest's raw score z is the sum of the leaf values reached (a logit). The ensemble's score is
sigmoid((z_network + z_forest) / 2). The Rust port in src/auditors/trees.rs must match this exactly;
tests/data/secret_golden.json pins both together.
"""
import json
import math
import pathlib

REPO = pathlib.Path(__file__).resolve().parents[2]
PATH = REPO / "src" / "ml" / "secret_trees.json"


class Forest:
    def __init__(self, path=PATH):
        d = json.load(open(path))
        self.trees = d["trees"]
        self.threshold = d["threshold"]
        self.confirm, self.sure = d["confirm_threshold"], d["sure_threshold"]
        self.n_features = d["n_features"]

    def z(self, x):
        """Raw forest score for a feature lookup x(i) -> float."""
        total = 0.0
        for t in self.trees:
            n = 0
            while t["f"][n] >= 0:
                n = t["l"][n] if x(t["f"][n]) <= t["t"][n] else t["r"][n]
            total += t["v"][n]
        return total

    def z_features(self, sparse, dense, n_sparse):
        """Raw score for one (sparse, dense) feature pair as featurize() returns it."""
        vals = {i: w for i, w in sparse}
        for j, d in enumerate(dense):
            vals[n_sparse + j] = d
        return self.z(lambda i: vals.get(i, 0.0))


def logit(p):
    p = min(max(p, 1e-7), 1 - 1e-7)
    return math.log(p / (1 - p))


def sigmoid(z):
    return 1.0 / (1.0 + math.exp(-z))
