"""python3 -I ml/why/test_why.py"""
import json
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from clean import clean  # noqa: E402
from data import chunk_lines  # noqa: E402
from keywords import kind  # noqa: E402

with open(os.path.join(HERE, "..", "..", "tests", "data", "why_clean_golden.json"), encoding="utf-8") as f:
    for case in json.load(f):
        assert clean(case["raw"]) == case["clean"], (case, clean(case["raw"]))

assert chunk_lines(["a", "", "x FAIL one", "two", "three y", "b"], "FAIL one\ntwo\nthree") == {2, 3, 4}
assert chunk_lines(["a", "b"], "zzz") == set()
assert kind("npm ERR! code ERESOLVE") == "dependency"
assert kind("pip install x\nERROR: connect timed out while fetching index") == "network"
assert kind("test result: ok. 5 passed; 0 failed") == "other"
from features import heuristic, kind_features, line_features, window, words  # noqa: E402

assert words("Error: E0425 at x9, café!") == ["error", "e0000", "at", "x0", "caf", "é"]
assert line_features(["exit 1"], 0) == line_features(["exit 9"], 0)
assert line_features(["a", "fail"], 0) != line_features(["b", "fail"], 0)
assert max(line_features(["x y z"], 0)) < 8192 + 2
assert window(["a", "", "b", "c"], [0.0, 9.0, 1.0, 1.0], 2) == [2, 3]
assert window(["a"], [1.0], 10) == [0]
assert window([], [], 10) == []
assert heuristic(["ok", "x error", "y"]) == [1]
assert heuristic(["a", "", "b"]) == [0, 2]
assert heuristic(["   Compiling thiserror v1.0.69", "error: bad", "  Downloaded quick-error v1.2.3"]) == [1]
assert kind_features("") == {}
assert list(kind_features("ab").values()) == [1.0]
assert kind_features("Exit 137 FAIL") == kind_features("exit 255 fail")
assert abs(sum(v * v for v in kind_features("connection refused by host").values()) - 1) < 1e-9
assert max(kind_features("é\tü connection")) < 16384
import numpy as np  # noqa: E402
from sklearn.metrics import f1_score  # noqa: E402

from evaluate import counts, macro_f1  # noqa: E402

truth, said = [0, 1, 1, 2, 2, 2], [0, 1, 2, 2, 0, 2]
assert np.isclose(macro_f1(counts(truth, said, list("aabbcc"), [1, 2]).sum(0)),
                  f1_score(truth, said, labels=[1, 2], average="macro"))
from collect_gha import is_ci  # noqa: E402

assert is_ci({"event": "push", "name": "CI", "path": ".github/workflows/ci.yml"})
assert not is_ci({"event": "pull_request_target", "name": "CI", "path": "ci.yml"})
assert not is_ci({"event": "pull_request", "name": "Lint PR Title", "path": "lint-pr-title.yml"})
assert not is_ci({"event": "pull_request", "name": "CLA Assistant", "path": "cla.yml"})
assert is_ci({"event": "pull_request", "name": "Classic build", "path": "classic.yml"})
print("ok")
