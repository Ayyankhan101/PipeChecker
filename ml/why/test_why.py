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
assert kind("test result: ok. 5 passed; 0 failed") == "other"
print("ok")
