"""Measure the secret detector against your own verdicts, and train a candidate when there are enough of them.

The dashboard's "Real secret / Not a secret" buttons write one record per value to ~/.pipechecker/feedback.jsonl. A
record holds the model's input features, not the value (see src/gui_ops.rs), so this script never sees a value.

    python3 ml/secrets/feedback.py [--file PATH]      -> ml/results/secret_feedback.json

What it does
  1. Agreement: how often the shipped detector's verdict (network and forest, recomputed here) matches yours (precision and recall on YOUR labels).
  2. Candidate (the network alone, retrained in Python as a measurement; for a team head that actually applies,
     use `pipechecker train-feedback`): only with at least MIN_LABELS verdicts and MIN_EACH of each kind. Half of your labels go into
     training (counting FEEDBACK_WEIGHT times each), the other half stay out and are used to compare the candidate with
     the same recipe trained without any feedback. The standard test set is scored too, so a candidate that gets worse
     on it is visible. The shipped weights are never touched and the candidate is not saved.
Few labels cannot prove anything. Treat a candidate trained on a few dozen labels as a measurement, not an upgrade.
"""
import argparse
import json
import pathlib
import sys

import numpy as np
import scipy.sparse as sp

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import features as F
from baselines import report
from train import fit, matrix, predict
from evaluate import Model, NEW_MODEL
from forest import Forest, logit, sigmoid

REPO = pathlib.Path(__file__).resolve().parents[2]
DEFAULT = pathlib.Path.home() / ".pipechecker" / "feedback.jsonl"
MIN_LABELS, MIN_EACH, FEEDBACK_WEIGHT = 50, 10, 5.0


def load(path):
    """Latest verdict per value; records made with a different featurizer are skipped, not mixed in."""
    latest, skipped = {}, 0
    for line in open(path):
        try:
            r = json.loads(line)
        except ValueError:
            continue
        if (r.get("feature_version"), r.get("n_sparse"), r.get("n_dense")) != (1, F.N_SPARSE, F.N_DENSE):
            skipped += 1
            continue
        latest[(r.get("root"), r["file"], r.get("job"), r["key"], r["place"], r.get("occurrence"))] = r
    return list(latest.values()), skipped


def to_matrix(recs):
    r, c, v = [], [], []
    for i, rec in enumerate(recs):
        for idx, w in rec["sparse"]:
            r.append(i); c.append(idx); v.append(w)
    X = sp.csr_matrix((v, (r, c)), shape=(len(recs), F.N_SPARSE), dtype=np.float32)
    return sp.hstack([X, sp.csr_matrix(np.array([rec["dense"] for rec in recs], dtype=np.float32))]).tocsr()


def fingerprint(sparse, dense):
    """A value's model input, rounded, so a verdict can be matched against a dataset row without the value."""
    return (tuple((int(i), round(float(w), 3)) for i, w in sparse), tuple(round(float(d), 3) for d in dense))


def policy(score, heuristic, confirm=0.2, sure=0.5):
    """The shipped verdict: the exact rules skip a value (no score), otherwise confirm or be sure."""
    return score is not None and ((heuristic and score >= confirm) or score >= sure)


def confusion(label, flagged):
    tp, fn = int((label & flagged).sum()), int((label & ~flagged).sum())
    fp, tn = int((~label & flagged).sum()), int((~label & ~flagged).sum())
    p, r = tp / max(tp + fp, 1), tp / max(tp + fn, 1)
    return dict(tp=tp, fn=fn, fp=fp, tn=tn, precision=p, recall=r, f1=2 * p * r / max(p + r, 1e-9))


def train_net(X, y, w):
    net = fit(X["train"], y["train"], X["val"], y["val"], seed=0, wtr=w)
    hard = (y["train"] == 0) & (predict(net, X["train"]) >= 0.1)
    w2 = w.copy()
    w2[hard] *= 6.0
    return fit(X["train"], y["train"], X["val"], y["val"], seed=1, wtr=w2)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--file", default=str(DEFAULT))
    path = pathlib.Path(ap.parse_args().file).expanduser()
    if not path.exists():
        sys.exit(f"no feedback yet: {path} does not exist. Click Real secret / Not a secret in the dashboard first.")
    recs, skipped = load(path)
    label = np.array([r["label"] == "secret" for r in recs])
    n = len(recs)
    print(f"{n} verdicts ({int(label.sum())} secret, {int((~label).sum())} not secret)" + (f"; {skipped} skipped (other featurizer)" if skipped else ""))
    if n == 0:
        sys.exit("nothing to measure yet")
    # The shipped verdict is recomputed from each record's features with the model in this checkout (network and forest,
    # as the Rust code does), not read from the record: a record keeps the verdict of whichever model was shipped when it
    # was saved, and records made before the forest would otherwise be measured against the network alone.
    net, forest = Model(NEW_MODEL), Forest()
    def shipped_flag(r):
        if r["score"] is None:  # the exact rules decided: no score, never flagged
            return False
        z = (logit(net.score_features(r["sparse"], r["dense"])) + forest.z_features(r["sparse"], r["dense"], F.N_SPARSE)) / 2
        return policy(sigmoid(z), bool(r["heuristic"]), forest.confirm, forest.sure)
    shipped = np.array([shipped_flag(r) for r in recs])
    old = np.array([bool(r["heuristic"]) for r in recs])
    out = dict(path=str(path), labels=n, secret=int(label.sum()), not_secret=int((~label).sum()), skipped_other_featurizer=skipped,
               shipped_brain_vs_you=confusion(label, shipped), old_rule_vs_you=confusion(label, old))
    for name in ("shipped_brain_vs_you", "old_rule_vs_you"):
        c = out[name]
        print(f"{name:22} precision {c['precision']:.2f} recall {c['recall']:.2f} (tp {c['tp']} fp {c['fp']} fn {c['fn']} tn {c['tn']})")

    enough = lambda lab: len(lab) >= MIN_LABELS and min(int(lab.sum()), int((~lab).sum())) >= MIN_EACH
    if not enough(label):
        out["candidate"] = f"too few labels to retrain: have {n} ({int(label.sum())} secret, {int((~label).sum())} not secret); need at least {MIN_LABELS} with {MIN_EACH} of each"
        print(out["candidate"])
    else:
        rows = [json.loads(line) for line in open(REPO / "ml" / "data" / "secrets" / "dataset.jsonl")]
        by = {s: [r for r in rows if r["split"] == s] for s in ("train", "val", "test", "test_unseen")}
        # A verdict whose features equal a validation or test row would leak that row into training and flatter the
        # standard test, so it is dropped before training (it still counts in the agreement report above).
        eval_prints = {fingerprint(*F.featurize(r["key"], r["value"], r["where"])) for s in ("val", "test", "test_unseen") for r in by[s]}
        keep = [i for i, rec in enumerate(recs) if fingerprint(rec["sparse"], rec["dense"]) not in eval_prints]
        out["dropped_duplicating_evaluation_rows"] = n - len(keep)
        if n - len(keep):
            print(f"dropped {n - len(keep)} verdict(s) that duplicate validation or test rows")
        recs, label = [recs[i] for i in keep], label[keep]
        n = len(recs)
    if "candidate" not in out and not enough(label):
        out["candidate"] = f"too few labels left to retrain: {n} remain after dropping {out['dropped_duplicating_evaluation_rows']} that duplicate evaluation rows; need at least {MIN_LABELS} with {MIN_EACH} of each"
        print(out["candidate"])
    elif "candidate" not in out:
        y = {s: np.array([r["label"] for r in by[s]]) for s in by}
        X = {s: matrix(by[s]) for s in by}
        w = np.array([3.0 if r["src"] == "real" else 1.0 for r in by["train"]], dtype=np.float32)
        order = np.random.default_rng(0).permutation(n)
        half = [order[: n // 2], order[n // 2:]]  # first half trains, second half is held out
        Xfb = to_matrix(recs)
        Xt = {**X, "train": sp.vstack([X["train"], Xfb[half[0]]]).tocsr()}
        yt = {**y, "train": np.concatenate([y["train"], label[half[0]].astype(int)])}
        wt = np.concatenate([w, np.full(len(half[0]), FEEDBACK_WEIGHT, dtype=np.float32)])
        base_net, cand_net = train_net(X, y, w), train_net(Xt, yt, wt)
        hold = half[1]
        heur = np.array([bool(recs[i]["heuristic"]) for i in hold])
        res = {}
        for name, net in (("without feedback", base_net), ("with feedback", cand_net)):
            s = predict(net, Xfb[hold])
            skip = np.array([recs[i]["score"] is None for i in hold])  # the exact rules decided: no score, never flagged
            flagged = np.array([policy(None if skip[k] else float(s[k]), bool(heur[k])) for k in range(len(hold))])
            std = {t: predict(net, X[t]) for t in ("val", "test", "test_unseen")}
            res[name] = dict(on_your_held_out_labels=confusion(label[hold], flagged), standard_test=report(std["val"], std["test"], std["test_unseen"], y, by))
            c, t = res[name]["on_your_held_out_labels"], res[name]["standard_test"]
            print(f"{name:17} your held-out labels: precision {c['precision']:.2f} recall {c['recall']:.2f} | standard test F1 {t['f1']:.3f}, unseen recall {t['unseen_format_recall']:.3f}")
        out["candidate"] = dict(trained_on_labels=len(half[0]), held_out_labels=len(hold), feedback_weight=FEEDBACK_WEIGHT, results=res,
                                note="A measurement on a small set of labels, not an upgrade. The shipped weights were not changed.")
    (REPO / "ml" / "results").mkdir(exist_ok=True)
    (REPO / "ml" / "results" / "secret_feedback.json").write_text(json.dumps(out, indent=1))
    print("wrote ml/results/secret_feedback.json")


if __name__ == "__main__":
    main()
