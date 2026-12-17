"""When should the detector say it is unsure? Class-wise split conformal prediction on the final score.

    cargo build --release --example secret_eval
    python3 ml/secrets/conformal.py     -> ml/results/conformal.json; if the bars pass, unsure_low / unsure_high
                                           in src/ml/secret_trees.json

For each class the calibration rows give a score cut that keeps 95% of that class. A value's prediction set holds
every class whose cut it passes; it is "unsure" when the set holds both classes or neither, which is the band between
the two cuts. The calibration rows are the half of the validation split that no retraining stops on, and the guarantee
covers only data like them: not providers never seen.
"""
import json
import math
import pathlib
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import judge

REPO = pathlib.Path(__file__).resolve().parents[2]
FOREST = REPO / "src" / "ml" / "secret_trees.json"
COVERAGE = 0.95
MARGIN = 0.15  # the dashboard's previous rule: this close to the alarm bar


def cut(nonconformity):
    """The split-conformal quantile: the ceil((n + 1) * coverage)-th smallest of the calibration scores."""
    s = np.sort(nonconformity)
    return float(s[min(math.ceil((len(s) + 1) * COVERAGE), len(s)) - 1])


def main():
    rows, real = judge.load()
    calibration = [r for r in rows if r["split"] == "val" and judge.calibration_half(r)]
    keep_secret = 1 - cut([1 - r["rust"] for r in calibration if r["label"] == 1])  # lowest score still "secret"
    keep_harmless = cut([r["rust"] for r in calibration if r["label"] == 0])  # highest score still "harmless"
    low, high = sorted((keep_secret, keep_harmless))
    unsure = lambda r: not r["exact_skip"] and low <= r["rust"] <= high

    test = [r for r in rows if r["split"] == "test"]
    coverage = dict(secret=float(np.mean([r["rust"] >= keep_secret for r in test if r["label"] == 1])),
                    harmless=float(np.mean([r["rust"] <= keep_harmless for r in test if r["label"] == 0])))

    # Does the queue hold the mistakes? Compare with the same number of values nearest the alarm bar.
    seen = [r for r in test if not r["exact_skip"]]
    bar = lambda r: judge.CONFIRM if r["heuristic"] and r["where"] != "with" else judge.SURE
    wrong = lambda r: judge.policy(r, r["rust"], judge.CONFIRM, judge.SURE) != bool(r["label"])
    band = [r for r in seen if unsure(r)]
    nearest = sorted(seen, key=lambda r: abs(r["rust"] - bar(r)))[:len(band)]

    out = dict(coverage_target=COVERAGE, calibration_rows=len(calibration), unsure_low=low, unsure_high=high,
               test_coverage=coverage, real_unsure_share=float(np.mean([unsure(r) for r in real])),
               real_margin_share=float(np.mean([not r["exact_skip"] and abs(r["rust"] - bar(r)) <= MARGIN for r in real])),
               queue=len(band), test_mistakes=sum(map(wrong, seen)), mistakes_in_band=sum(map(wrong, band)),
               mistakes_nearest_the_bar=sum(map(wrong, nearest)))
    out["bars"] = {
        "coverage_each_class_at_least_0.93": min(coverage.values()) >= 0.93,
        "unsure_real_values_at_most_0.02": out["real_unsure_share"] <= 0.02,
        "band_holds_more_mistakes_than_margin": out["mistakes_in_band"] > out["mistakes_nearest_the_bar"],
    }
    out["passes"] = all(out["bars"].values())
    (REPO / "ml" / "results" / "conformal.json").write_text(json.dumps(out, indent=1) + "\n")
    print(json.dumps(out, indent=1))

    if out["passes"]:
        forest = json.loads(FOREST.read_text())
        forest.update(unsure_low=round(low, 4), unsure_high=round(high, 4))
        FOREST.write_text(json.dumps(forest, separators=(",", ":")))


if __name__ == "__main__":
    main()
