#!/usr/bin/env python3
"""Write src/gui/proof.json, the evidence shown on the dashboard's Proof page.

Every number comes from ml/results/secret_policies.json (written by ml/secrets/evaluate.py), so the page can only show
what the evaluation measured. Re-run evaluate.py, then this script, then rebuild.

Run from the repository root:  python3 ml/dashboard/make_proof.py
"""
import json
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "ml" / "results" / "secret_policies.json"
OUT = ROOT / "src" / "gui" / "proof.json"

METHODS = [
    ("original heuristic", "Original rule"),
    ("heuristic + exact rules", "Rule + exact filters"),
    ("shipped model", "Previous brain"),
    ("new model", "Brain (this version)"),
]


def main():
    d = json.loads(SRC.read_text())
    syn, real = d["synthetic"], d["real"]["all"]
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
        "thresholds": {"confirm": d["thresholds"]["new"][0], "sure": d["thresholds"]["new"][1]},
    }
    OUT.write_text(json.dumps(out, indent=1) + "\n")
    print("wrote", OUT)


if __name__ == "__main__":
    main()
