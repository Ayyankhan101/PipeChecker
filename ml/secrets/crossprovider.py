"""Measure the PC006 secret model on GitLab CI and CircleCI files (it was trained on GitHub Actions workflows only).

    python3 ml/scrape_other.py                                  # once: fetch the files into ml/data/other/
    cargo build --release --example values_report
    python3 ml/secrets/crossprovider.py                         ->  ml/results/secret_crossprovider.json

What it measures: for every value the tool looks at (`variables:` in GitLab CI, `environment:` in CircleCI), the old
name rule's verdict and the learned detector's, exactly as `pipechecker gui` computes them (examples/values_report.rs
reuses the dashboard's code). The comparison number is the real-value flag rate, taken from the values the model never
trained on: the validation and test splits of the 31,667 real GitHub Actions values (5,707 values, 10 flagged by the
model, about 1.8 per 1,000; 6 of the 10 look like real keys). The train split is left out on purpose: the model
trained on those 25,960 values and flags none of them, so it says nothing about unseen input. Generated look-alike
false alarms (35 per 1,000 in the README) are a different measure and are not compared here.

The gate is a rate ratio: the model's flag rate on a provider divided by the GitHub held-out rate, with an exact 95%
interval that includes the uncertainty of both counts (a conditional binomial on the pooled flags). The result is
"pass" when the whole interval is within TOLERANCE, "fail" when all of it is above, and "inconclusive" otherwise.
Values are counted once per (file, key, masked value, length), like the GitHub data, which is deduplicated per
repository; the raw count of occurrences is recorded next to it. Because one file can dominate, the rate without the
file that has the most flags is reported too.

There are no labelled positives for these providers, so precision is estimated from a small hand review of the flagged
values: write the counts to ml/results/secret_crossprovider_review.json
({"gitlab": {"reviewed": N, "credential_looking": K}, ...}) and rerun. The flagged values themselves are third-party
content and stay in ml/data/other/flagged_for_review.jsonl (gitignored), never in a committed result.

Sample bias: the files are found through GitHub, so GitLab files are mostly mirrors and small projects and CircleCI
files belong to projects that also live on GitHub. The numbers below are not a random sample of either system.
"""
import collections
import json
import pathlib
import subprocess
import sys

from scipy.stats import beta

REPO = pathlib.Path(__file__).resolve().parents[2]
OTHER = REPO / "ml" / "data" / "other"
OUT = REPO / "ml" / "results" / "secret_crossprovider.json"
FALSE_ALARM_BUDGET_PER_1000 = 2  # M1b gate, written in docs/ML_ROADMAP.md before this measurement was repeated
REVIEW = REPO / "ml" / "results" / "secret_crossprovider_review.json"
BIN = REPO / "target" / "release" / "examples" / "values_report"
POLICIES = json.loads((REPO / "ml" / "results" / "secret_policies.json").read_text())["real"]
HELD_OUT = {k: POLICIES["val"][k] + POLICIES["test"][k] for k in ("values", "original", "new model")}
TOLERANCE = 3.0  # the model's flag rate may be up to this many times the GitHub held-out rate


def run(files):
    rows = []
    for i in range(0, len(files), 100):
        r = subprocess.run([str(BIN), *map(str, files[i:i + 100])], capture_output=True, text=True, check=True)
        rows += [json.loads(line) for line in r.stdout.splitlines()]
    return rows


def ratio_interval(k1, n1, k2, n2, alpha=0.05):
    """Rate ratio (k1/n1) / (k2/n2) with an exact interval: conditional on the pooled flags, k1 is binomial."""
    total = k1 + k2
    if total == 0:
        return None
    lo_p = 0.0 if k1 == 0 else beta.ppf(alpha / 2, k1, total - k1 + 1)
    hi_p = 1.0 if k1 == total else beta.ppf(1 - alpha / 2, k1 + 1, total - k1)
    to_ratio = lambda p: float("inf") if p >= 1 else p / (1 - p) * (n2 / n1)
    return to_ratio(lo_p), to_ratio(hi_p)


def gate(interval):
    if interval is None:
        return "inconclusive"
    lo, hi = interval
    return "fail" if lo > TOLERANCE else "pass" if hi <= TOLERANCE else "inconclusive"


def summarize(provider, rows, flagged_out):
    parsed = [r for r in rows if "error" not in r]
    everything = [(r["file"], v) for r in parsed for v in r["values"]]
    # one value per (file, key, masked value, length): the same variable repeated in several jobs counts once
    seen, values = set(), []
    for f, v in everything:
        k = (f, v["key"], v["preview"], v["length"])
        if k not in seen:
            seen.add(k)
            values.append((f, v))
    n = len(values)
    # One file can dominate (a project with many near-identical variables), so also report the rate without the file
    # that has the most flags, in both the flags and the values.
    per_file = collections.Counter(f for f, v in values if v["flagged"])
    top_file, top_flags = (per_file.most_common(1)[0] if per_file else (None, 0))
    rest = [(f, v) for f, v in values if f != top_file]
    n_rest = len(rest)
    flagged_rest = sum(1 for _, v in rest if v["flagged"])
    skipped = sum(1 for _, v in values if v["skip_reason"])
    old = [(f, v) for f, v in values if v["heuristic"] and v["place"] != "with"]
    flagged = [(f, v) for f, v in values if v["flagged"]]
    reasons = {}
    for _, v in values:
        if v["skip_reason"]:
            reasons[v["skip_reason"]] = reasons.get(v["skip_reason"], 0) + 1
    places = {}
    for _, v in values:
        places[v["place"]] = places.get(v["place"], 0) + 1
    gh_rate = HELD_OUT["new model"] / HELD_OUT["values"] * 1000
    rate = len(flagged) / n * 1000 if n else 0.0
    interval = ratio_interval(len(flagged), n, HELD_OUT["new model"], HELD_OUT["values"]) if n else None
    for f, v in flagged:
        flagged_out.append(dict(provider=provider, file=pathlib.Path(f).name, job=v["job"], key=v["key"],
                                place=v["place"], score=v["score"], preview=v["preview"], length=v["length"],
                                old_rule=bool(v["heuristic"] and v["place"] != "with")))
    interval_r = ratio_interval(flagged_rest, n_rest, HELD_OUT["new model"], HELD_OUT["values"]) if n_rest else None
    return dict(
        without_largest_contributor=dict(
            file_flags=top_flags, values=n_rest, model_flags=flagged_rest,
            model_per_1000=round(flagged_rest / n_rest * 1000, 2) if n_rest else 0.0,
            rate_ratio=round(flagged_rest / n_rest * 1000 / gh_rate, 1) if n_rest and gh_rate else None,
            rate_ratio_ci95=[round(x, 1) if x != float("inf") else None for x in interval_r] if interval_r else None,
            gate=gate(interval_r)),
        files_with_a_flag=len(per_file),
        files=len(rows), parsed=len(parsed), parse_errors=len(rows) - len(parsed), values=n,
        values_counted_with_repeats=len(everything),
        where=places, skipped_by_exact_filters=skipped, skip_reasons=reasons,
        scored_by_model=sum(1 for _, v in values if v["score"] is not None),
        old_rule_flags=len(old), old_rule_per_1000=round(len(old) / n * 1000, 2) if n else 0.0,
        model_flags=len(flagged), model_per_1000=round(rate, 2),
        github_held_out_per_1000=round(gh_rate, 2),
        rate_ratio=round(rate / gh_rate, 1) if gh_rate else None,
        rate_ratio_ci95=[round(x, 1) if x != float("inf") else None for x in interval] if interval else None,
        gate=gate(interval),
    )


def main():
    global OUT, REVIEW
    only = "all"
    if len(sys.argv) == 3 and sys.argv[1] == "--only" and sys.argv[2] in ("original", "new"):
        only = sys.argv[2]
        # `original` = the first 900 + 900 files (original_files.txt, written before the larger crawl of M1b); `new` = the rest.
        # The descriptive-key filter was designed on the original files, so `new` is its independent test.
        OUT = OUT.with_name(f"secret_crossprovider_{only}.json")
        REVIEW = REVIEW.with_name(f"secret_crossprovider_review_{only}.json")
    original = set((OTHER / "original_files.txt").read_text().split()) if (OTHER / "original_files.txt").exists() else set()
    if not BIN.exists():
        sys.exit(f"build the reader first: cargo build --release --example values_report ({BIN} is missing)")
    result = dict(
        github_reference=dict(
            split="validation + test: real values the model never trained on",
            values=HELD_OUT["values"], old_rule_flags=HELD_OUT["original"], model_flags=HELD_OUT["new model"],
            reviewed_look_like_real_keys=6, train_values=POLICIES["train"]["values"],
            train_model_flags=POLICIES["train"]["new model"],
            note="The model flags 0 of the 25,960 train values it learned from, so the train split is not a baseline."),
        tolerance=TOLERANCE, providers={},
        sample_bias="Found through GitHub code search: GitLab files are mostly mirrors and small projects, CircleCI "
                    "files belong to projects that also live on GitHub. Not a random sample of either system.",
    )
    flagged = []
    for provider in ("gitlab", "circleci"):
        files = sorted((OTHER / provider).glob("*.yml"))
        if only != "all":
            files = [f for f in files if (f"{provider}/{f.name}" in original) == (only == "original")]
        if not files:
            print(f"no {provider} files in {OTHER / provider}; run ml/scrape_other.py", file=sys.stderr)
            continue
        result["providers"][provider] = summarize(provider, run(files), flagged)
    if REVIEW.exists():
        for provider, rv in json.loads(REVIEW.read_text()).items():
            if provider in result["providers"]:
                result["providers"][provider]["hand_review"] = rv
                # M1b gate: reviewed FALSE alarms per 1,000 values against an absolute budget, with an exact interval
                n, k = result["providers"][provider]["values"], rv["not_secret"]
                lo = float(beta.ppf(0.025, k, n - k + 1)) if k else 0.0
                hi = float(beta.ppf(0.975, k + 1, n - k)) if k < n else 1.0
                budget = FALSE_ALARM_BUDGET_PER_1000 / 1000
                result["providers"][provider]["false_alarms"] = dict(
                    reviewed_false_alarms=k, values=n, per_1000=round(1000 * k / n, 2), ci95_per_1000=[round(1000 * lo, 2), round(1000 * hi, 2)],
                    budget_per_1000=FALSE_ALARM_BUDGET_PER_1000,
                    gate="pass" if hi <= budget else ("fail" if lo > budget else "inconclusive"),
                    point_estimate_within_budget=bool(k / n <= budget))
    OUT.write_text(json.dumps(result, indent=1) + "\n")
    (OTHER / (f"flagged_for_review_{only}.jsonl" if only != "all" else "flagged_for_review.jsonl")).write_text("".join(json.dumps(f) + "\n" for f in flagged))
    for provider, s in result["providers"].items():
        print(f"{provider}: {s['values']} values ({s['values_counted_with_repeats']} with repeats) in "
              f"{s['parsed']}/{s['files']} files; old rule {s['old_rule_flags']} ({s['old_rule_per_1000']}/1000), "
              f"model {s['model_flags']} ({s['model_per_1000']}/1000) vs GitHub held-out {s['github_held_out_per_1000']}"
              f"/1000: ratio {s['rate_ratio']} (95% {s['rate_ratio_ci95']}), gate within {TOLERANCE}x: {s['gate']}")
        fa = s.get("false_alarms")
        if fa:
            print(f"   reviewed false alarms: {fa['reviewed_false_alarms']} of {fa['values']} ({fa['per_1000']}/1000, 95% {fa['ci95_per_1000']}) against a budget of "
                  f"{fa['budget_per_1000']}/1000: {fa['gate']} (point estimate within budget: {fa['point_estimate_within_budget']})")
        d = s["without_largest_contributor"]
        print(f"   without the file with the most flags ({d['file_flags']}): {d['model_flags']} of {d['values']} "
              f"({d['model_per_1000']}/1000), ratio {d['rate_ratio']} (95% {d['rate_ratio_ci95']}): {d['gate']}; "
              f"{s['files_with_a_flag']} files hold a flag")
    print(f"flagged values for hand review: {OTHER / 'flagged_for_review.jsonl'} ({len(flagged)})")


if __name__ == "__main__":
    main()
