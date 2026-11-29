"""Judge the audit candidates by re-deriving each rule's documented condition from the raw YAML.

This is an independent, simplified re-implementation of the conditions in the linter's source
(not a copy of its code and not a hand label), so it can be wrong on edge cases; rules whose
condition is too fuzzy to re-derive are reported as `unclear`.

For `model_yes_linter_silent`: condition met  -> linter_miss, not met -> model_error.
For `linter_flags_model_no`  : condition met  -> model_error, not met -> linter_false_positive.

    python3 ml/audit_judge.py   ->  ml/results/audit.json
"""
import collections
import json
import pathlib
import re

import yaml

ROOT = pathlib.Path(__file__).parent
SECRET_WORDS = ("api_key", "apikey", "api-key", "api_secret", "secret_key", "access_key", "auth_token",
                "private_key", "password", "passwd", "token")


def steps(job):
    return [s for s in (job.get("steps") or []) if isinstance(s, dict)]


def env_pairs(doc, job):
    pairs = list((doc.get("env") or {}).items()) + list((job.get("env") or {}).items())
    for s in steps(job):
        pairs += list((s.get("env") or {}).items())
    return pairs


def condition(rule, doc, job):
    """True / False if the rule's documented condition holds for this job, None if unclear."""
    text = yaml.safe_dump(job)
    if rule == "PC011":
        return job.get("timeout-minutes") is None
    if rule == "PC014":
        return "permissions" not in doc and "permissions" not in job
    if rule == "PC018":
        ups = [s for s in steps(job) if "upload-artifact" in str(s.get("uses", ""))]
        return any("retention-days" not in (s.get("with") or {}) for s in ups) if ups else False
    if rule == "PC017":
        caches = [s for s in steps(job) if str(s.get("uses", "")).startswith("actions/cache")]
        return any("hashFiles" not in str((s.get("with") or {}).get("key", "")) for s in caches) if caches else False
    if rule == "PC016":
        c = job.get("concurrency")
        if c is None:
            return False
        return not (isinstance(c, dict) and c.get("cancel-in-progress") not in (None, False))
    if rule == "PC020":
        t = job.get("timeout-minutes")
        return bool(isinstance(t, (int, float)) and t > 60)
    if rule == "PC007":
        return bool(re.search(r"\$\{\{\s*secrets\.", text))
    if rule == "PC006":
        for k, v in env_pairs(doc, job):
            if any(w in str(k).lower() for w in SECRET_WORDS) and str(v) and not str(v).startswith("${{"):
                return True
        return None if env_pairs(doc, job) else False
    if rule == "PC008":
        declared = set((doc.get("env") or {}).keys()) | set((job.get("env") or {}).keys())
        for s in steps(job):
            declared |= set((s.get("env") or {}).keys())
        refs = set(re.findall(r"\$\{\{\s*env\.(\w+)", text))
        return bool(refs - declared) if refs else False
    return None


def main():
    cand = json.load(open(ROOT / "results" / "audit_candidates.json"))
    out = {"counts": cand["counts"], "method": __doc__.strip().split("\n\n")[1].replace("\n", " ")}
    for direction in ("model_yes_linter_silent", "linter_flags_model_no"):
        rows, tally = [], collections.Counter()
        for c in cand[direction]:
            try:
                doc = yaml.safe_load(open(ROOT / "data" / "raw" / c["file"]))
                job = doc["jobs"][c["job"]]
                cond = condition(c["rule"], doc, job)
            except Exception:
                cond = None
            if cond is None:
                verdict = "unclear"
            elif direction == "model_yes_linter_silent":
                verdict = "linter_miss" if cond else "model_error"
            else:
                verdict = "model_error" if cond else "linter_false_positive"
            tally[verdict] += 1
            rows.append(dict(rule=c["rule"], file=c["file"], job=c["job"], model_prob=c["model_prob"], verdict=verdict))
        out[direction] = dict(tally=dict(tally), rows=rows,
                              by_rule={r: dict(collections.Counter(x["verdict"] for x in rows if x["rule"] == r))
                                       for r in sorted({x["rule"] for x in rows})})
        print(direction, dict(tally))
        for r, t in out[direction]["by_rule"].items():
            print("   ", r, t)
    (ROOT / "results" / "audit.json").write_text(json.dumps(out, indent=1))


if __name__ == "__main__":
    main()
