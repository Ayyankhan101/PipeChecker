"""Write tests/data/secret_golden.json: exact scores of the exported model for 35 inputs, used to check that the Rust
forward pass equals the Python reference.

Cases avoid provider-shaped credential strings so that no committed file looks like a leaked secret to scanners:
hand-written edge cases, real and generated look-alike negatives, and generic (not provider-specific) positives.

    python3 ml/secrets/export_golden.py   (after train.py has written src/ml/secret_model.json)
"""
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import features as F
from evaluate import Model
from forest import Forest, logit, sigmoid

REPO = pathlib.Path(__file__).resolve().parents[2]
GENERIC_POSITIVES = {"hex_key", "base64_key", "password_mixed", "password_word", "db_url"}


def main():
    model = Model(REPO / "src" / "ml" / "secret_model.json")
    rows = [json.loads(l) for l in open(REPO / "ml" / "data" / "secrets" / "dataset.jsonl")]
    test = [r for r in rows if r["split"] == "test"]
    picked = [r for r in test if r["src"] in ("real", "hardneg")][:15] + [r for r in test if r["src"] in GENERIC_POSITIVES][:10]
    cases = [("API_KEY", "abc123", "env-step"), ("PASSWORD", "", "env-job"), ("GITHUB_TOKEN", "${{ github.token }}", "env-step"),
             ("DB", "postgres://admin:s3cr3t@db.example.com:5432/app", "env-workflow"),
             ("COMMIT", "3f2a9c1d4e5b6a7f8091a2b3c4d5e6f708192a3b", "env-step"),
             ("camelCaseKey", "Wörld-ünïcode-値", "with"), ("K", "x" * 300, "env-step"), ("", "value", "env-step"),
             ("NODE_VERSION", "20.11.1", "env-step"), ("DEPLOY", "Zx9Qm2LkP7vR4tYw8NcB3hJfZx9Qm2Lk", "with")]
    cases += [(r["key"], r["value"], r["where"]) for r in picked]
    forest = Forest()
    golden = []
    for key, value, where in cases:
        sparse, dense = F.featurize(key, value, where)
        net = float(model.score_features(sparse, dense))
        zf = forest.z_features(sparse, dense, F.N_SPARSE)
        # score is the ensemble (average of the two logits); the parts are kept to say which side moved on a mismatch
        golden.append(dict(key=key, value=value, where=where, score=sigmoid((logit(net) + zf) / 2), net_score=net, forest_z=zf))
    (REPO / "tests" / "data" / "secret_golden.json").write_text(json.dumps(golden, indent=1))
    print(len(golden), "golden vectors")


if __name__ == "__main__":
    main()
