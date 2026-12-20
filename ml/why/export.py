"""Export the selected linear classifier and synthetic Python reference cases for Rust.

Run from the repository root with `python3 -I ml/why/export.py` after training.
"""

import json
import sys
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from clean import clean
from features import KIND_BUCKETS, excerpt, kind_features
from keywords import KINDS
from train_small import LINEAR, matrix, predict_linear

REPO = HERE.parents[1]
ASSETS = REPO / "src" / "ml"
GOLDEN = REPO / "tests" / "data" / "why_golden.json"


def main():
    with np.load(LINEAR) as model:
        weights = np.asarray(model["weights"], dtype="<f4")
        bias = np.asarray(model["bias"], dtype="<f4")
        threshold = float(model["threshold"])
        if weights.shape != (2 * KIND_BUCKETS, len(KINDS)) or bias.shape != (len(KINDS),):
            raise ValueError("unexpected linear model dimensions")
        if not (np.isfinite(weights).all() and np.isfinite(bias).all() and 0 <= threshold <= 1):
            raise ValueError("invalid linear model coefficients or confidence threshold")

        logs = [
            "",
            (
                "> demo@1.0.0 install\nnpm ERR! code ERESOLVE\n"
                "npm ERR! ERESOLVE unable to resolve dependency tree\n##[error]Process completed with exit code 1.\n"
            ),
            "pip install x\nERROR: connect timed out while fetching index\n",
            (
                "ci\tCompile\t2026-01-02T03:04:05.000Z 10%\r"
                "\x1b[31merror: could not compile `demo`\x1b[0m\n"
            ),
            "Build request returned HTTP 429\n",
            "test result: ok. 5 passed; 0 failed\nerror: could not compile `café`\n",
            "error: café🙂 ABC42 ÅŻ café🙂\n\n" + "é" * 205 + "cut here\nexit status 9\n",
            "error: early failure\n" + "\n".join(f"loading item {i}" for i in range(32))
            + "\n" + "failure: later failure\n" * 10,
        ]
        cases = [{"raw": raw, "excerpt": excerpt(clean(raw))} for raw in logs]
        probabilities = predict_linear(matrix(cases), model)
        for case, scores in zip(cases, probabilities, strict=True):
            case["features"] = list(kind_features(case["excerpt"]).items())
            case["probabilities"] = scores.tolist()

    # Feature-major little-endian float32 rows followed by one bias per class.
    (ASSETS / "why_kind.bin").write_bytes(weights.tobytes() + bias.tobytes())
    (ASSETS / "why_meta.json").write_text(
        json.dumps({"kinds": KINDS, "threshold": threshold}, indent=2) + "\n", encoding="utf-8"
    )
    GOLDEN.write_text(
        "[\n" + ",\n".join("  " + json.dumps(case, ensure_ascii=False) for case in cases) + "\n]\n",
        encoding="utf-8",
    )


if __name__ == "__main__":
    main()
