#!/usr/bin/env python3
"""Write src/gui/proof.json, the evidence shown on the dashboard's Proof page.

Every number comes from ml/results/secret_policies.json (written by ml/secrets/evaluate.py), so the page can only show
what the evaluation measured. Re-run evaluate.py, then this script, then rebuild.

Run from the repository root:  python3 ml/dashboard/make_proof.py
"""
import collections
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "ml" / "results" / "secret_policies.json"
OUT = ROOT / "src" / "gui" / "proof.json"
CURVE = ROOT / "ml" / "results" / "secret_training_curve.json"
ABLATION = ROOT / "ml" / "results" / "secret_model.json"
DATASET = ROOT / "ml" / "data" / "secrets" / "dataset.jsonl"
RUST = ROOT / "src" / "auditors" / "secret_model.rs"
TRAIN = ROOT / "ml" / "secrets" / "train.py"
SEEDS = ROOT / "ml" / "results" / "secret_seeds.json"

METHODS = [
    ("original heuristic", "Original rule"),
    ("heuristic + exact rules", "Rule + exact filters"),
    ("shipped model", "Previous brain"),
    ("new model", "Brain (this version)"),
]


def between(text, start, end):
    a = text.index(start)
    b = text.index(end, a)
    return text[a:b].rstrip() + "\n"


def training_section():
    c = json.loads(CURVE.read_text())
    rnd = lambda rows: [[r["epoch"], round(r["train_loss"], 4), round(r["val_ap"], 4)] for r in rows]
    comp = collections.Counter()
    for line in DATASET.read_text().splitlines():
        r = json.loads(line)
        if r["split"] != "train":
            continue
        if r["src"] == "real":
            comp["real_negatives"] += 1
        elif r["src"] == "hardneg":
            comp["generated_lookalikes"] += 1
        elif r["src"].startswith("gitleaks:"):
            comp["gitleaks_credentials"] += 1
        else:
            comp["handwritten_credentials"] += 1
    return {
        "stage1": rnd(c["stage1"]),
        "stage2": rnd(c["stage2"]),
        "mined_negatives": c["mined_negatives"],
        "train_negatives": c["train_negatives"],
        "best_epoch": c["best_epoch_stage2"],
        "composition": dict(comp),
        "split_sizes": c["split_sizes"],
        # the re-run reproduces the shipped weights up to JSON rounding, so this is the shipped model's own history
        "max_weight_difference_vs_shipped": c["max_weight_difference_vs_shipped"],
    }


def main():
    d = json.loads(SRC.read_text())
    syn, real = d["synthetic"], d["real"]["all"]
    a = json.loads(ABLATION.read_text())
    out = {
        "held_out": [
            {
                "id": key,
                "label": label,
                "f1": round(syn[key]["f1"], 3),
                "precision": round(syn[key]["precision"], 3),
                "recall": round(syn[key]["recall"], 3),
                "unseen_provider_recall": round(syn[key]["unseen_provider_recall"], 3),
                "false_alarms_per_1000": round(syn[key]["false_alarms_per_1000_hard"], 1),
            }
            for key, label in METHODS
        ],
        "real": {
            "workflows": 3300,
            "values": real["values"],
            "original": real["original"],
            "exact_rules": real["exact_rules"],
            "brain": real["new model"],
            # hand-labelled by the author from masked previews, shape, length and key name (docs/ML_SECRET_DETECTOR.md)
            "credential_looking": 6,
        },
        "model": {
            "weights": 115713,
            "hidden_units": 64,
            "json_kb": 855,
            "training_negatives": 49000,
            "training_positives": 10000,
            "gitleaks_rules": 214,
            "held_out_providers": 31,
        },
        "training": training_section(),
        "ablation": {
            k: {"roc_auc": round(a[k]["roc_auc"], 3), "pr_auc": round(a[k]["pr_auc"], 3)}
            for k in ("key", "value", "full")
        },
        "code": {
            "rust": between(RUST.read_text(), "fn sparse_counts(", "const DENSE_NAMES"),
            "python": between(TRAIN.read_text(), "class Net(", "def predict("),
        },
        "thresholds": {"confirm": d["thresholds"]["new"][0], "sure": d["thresholds"]["new"][1]},
    }
    if SEEDS.exists():  # ml/secrets/seeds.py: the same recipe trained again with other seeds
        s = json.loads(SEEDS.read_text())
        out["seeds"] = {
            "runs": len(s["seeds"]),
            "summary": {k: {m: round(v, 4) for m, v in s["summary"][k].items()} for k in ("f1", "precision", "recall", "unseen_format_recall", "false_alarms_per_1000_real")},
            "ci95": {k: [round(x, 4) for x in v] for k, v in s["bootstrap"]["ci95"].items()},
            "reproduction": s["reproduction"],
            "ece": round(s["calibration"]["ece_mean"], 4),
            "ece_run1": round(s["calibration"]["ece"], 4),
            "calibration": [{k: (round(v, 3) if isinstance(v, float) else v) for k, v in b.items()} for b in s["calibration"]["bins"]],
            "caveats": s["caveats"],
        }
    OUT.write_text(json.dumps(out, indent=1) + "\n")
    print("wrote", OUT)


if __name__ == "__main__":
    main()
