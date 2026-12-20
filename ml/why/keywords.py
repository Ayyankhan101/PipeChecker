"""Model 0: frozen keyword baseline and the class order used by `pipechecker why`."""
import json
import os
import re

_PATH = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "src", "ml", "why_keywords.json")
with open(_PATH, encoding="utf-8") as f:
    TABLE = json.load(f)
KINDS = TABLE["order"]
_RULES = {k: [re.compile(r, re.IGNORECASE) for r in TABLE["rules"][k]] for k in KINDS}


def kind(excerpt):
    lines = excerpt.split("\n")
    for k in KINDS:
        if any(rule.search(line) for rule in _RULES[k] for line in lines):
            return k
    return "other"
