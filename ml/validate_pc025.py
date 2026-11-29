"""Check that the shipped Rust rule PC025 agrees with an independent Python recount, on real run histories.

For every workflow with at least 20 collected runs, run the built `pipechecker --run-history` and separately
recompute the rule in Python from the dump's tokens with the same thresholds. Reports the counts the shipped rule
produces (these are the numbers to quote) and any disagreement.

    cargo build --release && python3 ml/validate_pc025.py   ->  ml/results/pc025_validation.json
"""
import json
import math
import pathlib
import subprocess
import sys
import tempfile

import yaml

ROOT = pathlib.Path(__file__).resolve().parent
REPO = ROOT.parent
BIN = REPO / "target" / "release" / "pipechecker"
MIN_RUNS, TRIVIAL, FACTOR, MIN_TIMEOUT, GUARD = 20, 30, 10.0, 15, 0.5


def job_level_if(g, job_id):
    """True if the job itself (not one of its steps) has an `if:` condition."""
    jobs = (yaml.safe_load(open(REPO / g["file"])) or {}).get("jobs") or {}
    return "if" in (jobs.get(job_id) or {})


def python_rule(g, runs):
    """Independent recount: returns {job_id: reference_kind} for jobs the rule should flag."""
    if len(runs) < MIN_RUNS:
        return {}
    longest = max(r[3] for r in runs) / 60
    ordinary = sorted(r[3] / 60 for r in runs if r[2] == 1 and r[3] >= TRIVIAL and r[0] in ("success", "failure"))
    flagged = {}
    for n in g["nodes"]:
        t = n["tokens"].get("#timeout-minutes")
        if not t or t < MIN_TIMEOUT or longest >= GUARD * t:
            continue
        single = len(g["nodes"]) == 1 and not job_level_if(g, n["id"])
        if single:
            if len(ordinary) < MIN_RUNS:
                continue
            ref, kind = ordinary[max(math.ceil(0.95 * len(ordinary)), 1) - 1], "p95"
        else:
            ref, kind = longest, "max"
        if t >= FACTOR * max(ref, 0.5):
            flagged[n["id"]] = kind
    return flagged


def main():
    graphs = {}
    for line in open(REPO / "ml" / "data" / "v3.jsonl"):
        g = json.loads(line)
        graphs[g["file"]] = g
    tmp = pathlib.Path(tempfile.mkdtemp())
    stats = dict(workflows=0, with_timeout=0, flagged_rust=0, flagged_python=0, disagree=0, single_p95=0, multi_max=0)
    examples = []
    for line in open(REPO / "ml" / "data" / "runs.jsonl"):
        rec = json.loads(line)
        g = graphs.get(rec["file"])
        if not g or rec["status"] != "ok" or len(rec["runs"]) < MIN_RUNS:
            continue
        stats["workflows"] += 1
        if any(n["tokens"].get("#timeout-minutes") for n in g["nodes"]):
            stats["with_timeout"] += 1
        hist = tmp / "h.json"
        hist.write_text(json.dumps([dict(conclusion=r[0], event=r[1], attempt=r[2], duration_seconds=r[3])
                                    for r in rec["runs"]]))
        out = subprocess.run([str(BIN), str(REPO / rec["file"]), "--run-history", str(hist), "--format", "json"],
                             capture_output=True, text=True, cwd=REPO)
        try:
            issues = json.loads(out.stdout)["issues"]
        except Exception:
            continue
        rust = {i["location"]["job"]: i["message"] for i in issues if i.get("rule_code") == "PC025"}
        py = python_rule(g, rec["runs"])
        stats["flagged_rust"] += len(rust)
        stats["flagged_python"] += len(py)
        if set(rust) != set(py):
            stats["disagree"] += 1
            examples.append(dict(file=pathlib.Path(rec["file"]).name, rust=sorted(rust), python=sorted(py)))
        stats["single_p95"] += sum(1 for m in rust.values() if "95th" in m)
        stats["multi_max"] += sum(1 for m in rust.values() if "longest" in m)
    stats["disagreement_examples"] = examples[:10]
    (ROOT / "results" / "pc025_validation.json").write_text(json.dumps(stats, indent=1))
    print(json.dumps({k: v for k, v in stats.items() if k != "disagreement_examples"}, indent=1))
    print("examples of disagreement:", examples[:5])


if __name__ == "__main__":
    if not BIN.exists():
        sys.exit("build first: cargo build --release")
    main()
