"""Assemble the self-contained dashboard page: template + engine + trained weights + numbers from the result files.

    python3 ml/dashboard/build.py   ->  ml/dashboard/dist/inside-pipechecker.html

Every displayed figure is read from ml/results/*.json or counted from the training data. The only hand-entered numbers are
the three counts of the hand-labelled real alarms, which are documented in docs/ML_SECRET_DETECTOR.md.
"""
import json
import pathlib
from collections import Counter

REPO = pathlib.Path(__file__).resolve().parents[2]
HERE = pathlib.Path(__file__).parent
OUT = HERE / "dist"
OUT.mkdir(exist_ok=True)


def main():
    policies = json.load(open(REPO / "ml" / "results" / "secret_policies.json"))
    # the template calls the earlier model "previous model"
    for table in (policies["synthetic"], *policies["real"].values()):
        if "shipped model" in table:
            table["previous model"] = table.pop("shipped model")

    rows = [json.loads(l) for l in open(REPO / "ml" / "data" / "secrets" / "dataset.jsonl")]
    c = Counter((r["split"], r["src"] if r["src"] in ("real", "hardneg") else "pos") for r in rows)
    leaks = json.load(open(REPO / "ml" / "data" / "secrets" / "gitleaks_samples.json"))
    held = json.load(open(REPO / "ml" / "data" / "secrets" / "held_out_providers.json"))
    providers = {r.get("provider") for r in rows if r["label"] == 1}
    training = dict(real_train=c[("train", "real")], hard_train=c[("train", "hardneg")], pos_train=c[("train", "pos")],
                    rules=len(leaks), providers=len(providers), providers_held_out=len(held))
    data = dict(secret=policies, training=training, flags=dict(real=6, false=2, unclear=2))

    model = open(REPO / "src" / "ml" / "secret_model.json").read()
    golden = json.load(open(REPO / "tests" / "data" / "secret_golden.json"))
    page = open(HERE / "template.html").read()
    for marker, content in (("/*ENGINE*/", open(HERE / "engine.js").read()), ("/*MODEL*/", model),
                            ("/*GOLDEN*/", json.dumps(golden, separators=(",", ":"))),
                            ("/*DATA*/", json.dumps(data, separators=(",", ":")))):
        assert page.count(marker) == 1, marker
        page = page.replace(marker, content)
    assert "</script>" not in model and "</script>" not in json.dumps(data)
    (OUT / "inside-pipechecker.html").write_text(page)
    print(f"wrote {OUT / 'inside-pipechecker.html'} ({len(page) // 1024} KB); training {training}")


if __name__ == "__main__":
    main()
