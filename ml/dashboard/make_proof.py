#!/usr/bin/env python3
"""Write src/gui/proof.json, the evidence shown on the dashboard's Proof page.

The detector's numbers come from ml/results/secret_ensemble_policies.json (ml/secrets/evaluate_ensemble.py: the shipped
network plus forest), the previous model's row from ml/results/secret_policies.json (ml/secrets/evaluate.py), so the page
can only show what the evaluations measured. The seeds, training and ablation blocks describe the network alone. Re-run
the evaluation, then this script, then rebuild.

Run from the repository root:  python3 ml/dashboard/make_proof.py
"""
import collections
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "ml" / "results" / "secret_policies.json"
SHIPPED = ROOT / "ml" / "results" / "secret_ensemble_policies.json"
OUT = ROOT / "src" / "gui" / "proof.json"
CURVE = ROOT / "ml" / "results" / "secret_training_curve.json"
ABLATION = ROOT / "ml" / "results" / "secret_model.json"
DATASET = ROOT / "ml" / "data" / "secrets" / "dataset.jsonl"
RUST = ROOT / "src" / "auditors" / "secret_model.rs"
TRAIN = ROOT / "ml" / "secrets" / "train.py"
SEEDS = ROOT / "ml" / "results" / "secret_seeds.json"
JOBS = ROOT / "ml" / "results" / "job_durations.json"
FIXES = ROOT / "ml" / "results" / "fix_rates.json"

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
    e = json.loads(SHIPPED.read_text())
    real = e["real"]["all"]
    syn = {
        "original heuristic": e["synthetic"]["original heuristic"],
        "heuristic + exact rules": e["synthetic"]["heuristic + exact rules"],
        "shipped model": d["synthetic"]["shipped model"],  # the model before this one
        "new model": e["synthetic"]["ensemble"],  # what ships: network plus forest
    }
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
            "brain": real["ensemble"],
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
            "forest_trees": 200,
            "forest_json_kb": 315,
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
        "thresholds": {"confirm": e["thresholds"]["ensemble"][0], "sure": e["thresholds"]["ensemble"][1]},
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
    tried = {}  # roadmap experiments that did not pass their ship gate, shown so the negative results are visible too
    if JOBS.exists():
        j = json.loads(JOBS.read_text())
        best, ridge = j["models"][j["best"]], j["models"]["ridge"]
        tried["job_time"] = {"jobs": j["jobs"], "repos": j["repos"], "model": j["best"], "spearman": round(best["spearman"], 2),
                             "typical_error_factor": round(best["median_error_factor"], 1), "within_2x": round(best["within_2x"], 2),
                             "baseline_error_factor": round(j["models"]["median per runner OS"]["median_error_factor"], 1),
                             "interval_factor": round(ridge["interval_90_typical_factor"], 1), "interval_coverage": round(ridge["interval_90_coverage_on_held_out_repos"], 2)}
    if FIXES.exists():
        f = json.loads(FIXES.read_text())
        rules = sorted(((c, m) for c, m in f["per_rule"].items() if m["findings"] >= 30), key=lambda kv: -kv[1]["rate"])
        tried["fix_rank"] = {"findings": f["findings"], "repos": f["repositories"], "base_rate": round(f["base_rate"], 3),
                             "rules": [{"code": c, "rate": round(m["rate"], 3), "findings": m["findings"]} for c, m in rules],
                             "auc_severity": round(f["held_out_auc"]["severity_order"], 3), "auc_table": round(f["held_out_auc"]["rule_fix_rate_table"], 3),
                             "auc_with_file_activity": round(f["held_out_auc"]["logistic_plus_file_activity"], 3), "caveats": f["caveats"]}
    if tried:
        out["tried"] = tried
    OUT.write_text(json.dumps(out, indent=1) + "\n")
    print("wrote", OUT)


if __name__ == "__main__":
    main()
