import argparse
import hashlib
import json
import platform
import subprocess
from pathlib import Path

import numpy as np
import scipy
import sklearn
from scipy.special import expit
from scipy.sparse import csr_matrix
from sklearn.linear_model import LogisticRegression
from sklearn.neural_network import MLPClassifier
from threadpoolctl import threadpool_limits

# Load LightGBM after scikit-learn: on macOS the reverse order loads two OpenMP
# runtimes and the MLP fit segfaults.
import lightgbm  # noqa: E402

import features
from evaluate import BIN, DATA, REPO


F1_LOSS = 0.005
RECALL_LOSS = 0.01
FLAG_BUDGET = 3.0
SEED = 19


def encode(value):
    return json.dumps(value, separators=(",", ":"), allow_nan=False).encode()


def input_record(row):
    return {key: row[key] for key in ("key", "value", "where")}


def matrix(rows):
    indices, values, offsets = [], [], [0]
    for row in rows:
        sparse, dense = features.featurize(row["key"], row["value"], row["where"])
        for index, value in sparse + list(enumerate(dense, features.N_SPARSE)):
            if value:
                indices.append(index)
                values.append(value)
        offsets.append(len(indices))
    return csr_matrix((np.asarray(values, dtype=np.float32), indices, offsets),
                      shape=(len(rows), features.N_INPUT))


def array(value):
    return np.asarray(value, dtype=np.float64).round(7).tolist()


def network(w1, b1, w2, b2):
    return dict(hidden=len(b1), w1=array(w1.ravel()), b1=array(b1), w2=array(w2), b2=round(float(b2), 7))


def network_logit(x, net):
    if net["hidden"] == 0:
        return np.zeros(x.shape[0], np.float32)
    weights = np.asarray(net["w1"], dtype=np.float32).reshape(features.N_INPUT, net["hidden"])
    hidden = np.maximum(x @ weights + np.asarray(net["b1"], dtype=np.float32), 0)
    return np.sum(hidden * np.asarray(net["w2"], dtype=np.float32), axis=1) + np.float32(net["b2"])


def flatten(root):
    tree = {column: [] for column in ("f", "t", "l", "r", "v")}
    nodes = [root]
    for node in nodes:
        if "leaf_value" in node:
            fields = (-1, 0, -1, -1, 2 * node["leaf_value"])
        else:
            assert node["decision_type"] == "<=" and node["missing_type"] == "None"
            fields = (node["split_feature"], node["threshold"], len(nodes), len(nodes) + 1,
                      2 * node["internal_value"])
            nodes.extend((node["left_child"], node["right_child"]))
        for column, value in zip(tree.values(), fields, strict=True):
            column.append(round(value, 7) if isinstance(value, float) else value)
    return tree


def forest_logit(x, trees):
    score = np.zeros(x.shape[0], dtype=np.float32)
    for tree in trees:
        f, lo, hi = (np.asarray(tree[key], dtype=np.int32) for key in ("f", "l", "r"))
        t, v = (np.asarray(tree[key], dtype=np.float32) for key in ("t", "v"))
        node = np.zeros(x.shape[0], dtype=np.int32)
        active = np.flatnonzero(f[node] >= 0)
        while active.size:
            parent = node[active]
            node[active] = np.where(x[active, f[parent]] <= t[parent], lo[parent], hi[parent])
            active = active[f[node[active]] >= 0]
        score += v[node]
    return score


def fit_mined(make, x, y, weights):
    first = make().fit(x, y, sample_weight=weights)
    hard = (~y) & (first.predict_proba(x)[:, 1] >= 0.1)
    return make().fit(x, y, sample_weight=np.where(hard, weights * 6, weights))


def apply_policy(scores, heuristic, skip, thresholds):
    confirm, sure = thresholds
    return (~skip) & ((heuristic & (scores >= confirm)) | (scores >= sure))


def metrics(flags, labels, real, hard):
    tp = int(np.sum(flags & labels))
    fp = int(np.sum(flags & ~labels))
    positives = int(labels.sum())
    real_flags = int(flags[real].sum())
    hard_flags = int(flags[hard].sum())
    return dict(f1=2 * tp / max(positives + tp + fp, 1), precision=tp / max(tp + fp, 1),
                recall=tp / positives, tp=tp, fp=fp, positives=positives,
                real_flags=real_flags, real_total=int(real.sum()),
                real_flags_per_1000=1000 * real_flags / int(real.sum()),
                hard_flags=hard_flags, hard_total=int(hard.sum()))


def calibrate(scores, heuristic, skip, labels, real, hard):
    best = None
    for confirm in (0.01, 0.02, 0.05, 0.1, 0.15, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9):
        for sure in (0.1, 0.15, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 0.95, 0.99, 0.999):
            if confirm > sure:
                continue
            pair = (confirm, sure)
            result = metrics(apply_policy(scores, heuristic, skip, pair), labels, real, hard)
            if result["real_flags_per_1000"] <= FLAG_BUDGET:
                rank = (result["f1"], -result["real_flags"], sure, confirm)
                if best is None or rank > best[0]:
                    best = (rank, pair)
    if best is None:
        raise ValueError("No threshold pair meets the validation flag budget")
    return best[1]


def report(scores, masks, heuristic, skip, labels, real, hard, thresholds):
    flags = apply_policy(scores, heuristic, skip, thresholds)
    result = {split: metrics(flags[mask], labels[mask], real[mask], hard[mask])
              for split, mask in masks.items() if split in ("val", "test")}
    unseen = masks["test_unseen"]
    result["unseen"] = dict(detected=int(flags[unseen].sum()), total=int(unseen.sum()),
                            recall=float(flags[unseen].mean()))
    return result


def main(args):
    dataset = args.data.read_bytes()
    rows = [json.loads(line) for line in dataset.splitlines()]
    splits = np.array([row["split"] for row in rows])
    masks = {split: splits == split for split in ("train", "val", "test", "test_unseen")}
    train, val = masks["train"], masks["val"]
    labels = np.array([row["label"] for row in rows], dtype=bool)
    real = np.array([row["src"] == "real" for row in rows])
    hard = np.array([row["src"] == "hardneg" for row in rows])
    weight = np.where(real[train], 3.0, 1.0)
    batch = b"\n".join(encode(input_record(row)) for row in rows) + b"\n"
    output = subprocess.run([args.baseline], input=batch, stdout=subprocess.PIPE, check=True).stdout
    reference = [json.loads(line) for line in output.splitlines()]
    assert len(reference) == len(rows)
    heuristic = np.array([row["heuristic"] for row in reference], dtype=bool)
    skip = np.array([row["exact_skip"] for row in reference], dtype=bool)
    rust_score = np.array([row["ml"] for row in reference], dtype=np.float32)
    net_path, forest_path = (REPO / "src/ml" / name for name in ("secret_model.json", "secret_trees.json"))
    net = json.loads(net_path.read_bytes())
    forest = json.loads(forest_path.read_bytes())
    shipped_pair = (forest["confirm_threshold"], forest["sure_threshold"])
    shipped_bytes = net_path.stat().st_size + forest_path.stat().st_size
    zero = dict(hidden=0, w1=[], b1=[], w2=[], b2=0)
    x = matrix(rows)
    xt = x[train]
    dense = x.toarray()
    shipped_net_z = network_logit(x, net)
    shipped_forest_z = forest_logit(dense, forest["trees"])
    assert np.max(np.abs(expit((shipped_net_z + shipped_forest_z) / 2) - rust_score)) < 0.002

    candidates = {}
    payloads = {}

    def add(name, scores, model=None, trees=None, pair=None, baseline=False):
        if pair is None:
            pair = calibrate(scores[val], heuristic[val], skip[val], labels[val], real[val], hard[val])
        size = shipped_bytes if baseline else 0
        if model is not None:
            revised = dict(forest, trees=trees, confirm_threshold=pair[0], sure_threshold=pair[1])
            payloads[name] = (encode(model), encode(revised))
            size = sum(map(len, payloads[name]))
        candidates[name] = dict(thresholds=pair, payload_bytes=size,
                                **report(scores, masks, heuristic, skip, labels, real, hard, pair))
        print(f"{name}: validation F1 {candidates[name]['val']['f1']:.4f}, {size:,} bytes", flush=True)

    add("exact-filtered heuristic", heuristic.astype(np.float32), pair=(1.0, 1.0))
    add("shipped", rust_score, pair=shipped_pair, baseline=True)
    add("shipped retuned", rust_score, baseline=True)
    add("64-unit MLP alone", expit(shipped_net_z), dict(net, w2=array(2 * np.array(net["w2"])), b2=2 * net["b2"]), [])
    for count in (25, 50, 100, len(forest["trees"])):
        trees = forest["trees"][:count]
        z = shipped_forest_z if count == len(forest["trees"]) else forest_logit(dense, trees)
        add(f"forest alone ({count} trees)", expit(z / 2), zero, trees)
        if count < len(forest["trees"]):
            add(f"shipped MLP + {count} trees", expit((z + shipped_net_z) / 2), net, trees)

    lr = fit_mined(lambda: LogisticRegression(max_iter=2000), xt, labels[train], weight)
    coef = lr.coef_.ravel()
    linear = network(np.column_stack((coef, -coef)), np.zeros(2), np.array([2, -2]), 2 * lr.intercept_[0])
    add("logistic regression", expit(network_logit(x, linear) / 2), linear, [])
    for width in (8, 16):
        mlp = fit_mined(lambda: MLPClassifier(hidden_layer_sizes=(width,), max_iter=100, random_state=SEED,
                                              learning_rate_init=0.003, batch_size=512), xt, labels[train], weight)
        small = network(mlp.coefs_[0], mlp.intercepts_[0], 2 * mlp.coefs_[1].ravel(), 2 * mlp.intercepts_[1][0])
        add(f"{width}-unit MLP", expit(network_logit(x, small) / 2), small, [])

    xt = dense[train]
    small_forest = fit_mined(lambda: lightgbm.LGBMClassifier(n_estimators=80, max_depth=4, num_leaves=12,
                                                            n_jobs=4, random_state=SEED, verbosity=-1),
                             xt, labels[train], weight)
    trees = [flatten(info["tree_structure"]) for info in small_forest.booster_.dump_model()["tree_info"]]
    add("compact boosted trees (80)", expit(forest_logit(dense, trees) / 2), zero, trees)

    baseline_val = candidates["shipped"]["val"]
    eligible = [name for name in payloads if candidates[name]["val"]["f1"] >= baseline_val["f1"] - F1_LOSS
                and candidates[name]["val"]["recall"] >= baseline_val["recall"] - RECALL_LOSS
                and candidates[name]["payload_bytes"] < shipped_bytes]
    selected = min(eligible, key=lambda name: candidates[name]["payload_bytes"], default=None)
    if args.export_dir and selected:
        args.export_dir.mkdir(parents=True, exist_ok=True)
        for path, data in zip((net_path, forest_path), payloads[selected], strict=True):
            (args.export_dir / path.name).write_bytes(data)
    outcome = dict(dataset_sha256=hashlib.sha256(dataset).hexdigest(),
                   shipped_payload_sha256={path.name: hashlib.sha256(path.read_bytes()).hexdigest()
                                           for path in (net_path, forest_path)},
                   environment=dict(platform=platform.platform(), python=platform.python_version(),
                                    numpy=np.__version__, scipy=scipy.__version__, sklearn=sklearn.__version__,
                                    lightgbm=lightgbm.__version__), seed=SEED,
                   dataset_rows={split: int(mask.sum()) for split, mask in masks.items()},
                   selection=dict(validation_max_f1_loss=F1_LOSS, validation_max_recall_loss=RECALL_LOSS,
                                  validation_max_real_flags_per_1000=FLAG_BUDGET, eligible=eligible,
                                  selected=selected), candidates=candidates)
    args.output.write_text(json.dumps(outcome, indent=2) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Compare PC006 models and write only aggregate results.")
    parser.add_argument("--data", type=Path, default=DATA / "dataset.jsonl")
    parser.add_argument("--baseline", type=Path, default=BIN)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--export-dir", type=Path)
    with threadpool_limits(limits=4):
        main(parser.parse_args())
