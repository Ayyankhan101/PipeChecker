"""Measure the PC006 secret model on GitLab CI and CircleCI files (it was trained on GitHub Actions workflows only).

    python3 ml/scrape_other.py                                  # once: fetch the files into ml/data/other/
    cargo build --release --example values_report
    python3 ml/secrets/crossprovider.py                         ->  ml/results/secret_crossprovider.json

What it measures: for every value the tool looks at (`variables:` in GitLab CI, `environment:` in CircleCI), the old
name rule's verdict and the learned detector's, exactly as `pipechecker gui` computes them (examples/values_report.rs
reuses the dashboard's code). The comparison number is the real-value flag rate: on GitHub Actions the model flagged
10 of 31,667 real values (about 0.3 per 1,000; 6 of the 10 look like real keys) and the old rule 1,349 (about 43).
Generated look-alike false alarms (35 per 1,000 in the README) are a different measure and are not compared here.

There are no labelled positives for these providers, so precision is estimated from a small hand review of the flagged
values: write the counts to ml/results/secret_crossprovider_review.json
({"gitlab": {"reviewed": N, "credential_looking": K}, ...}) and rerun. The flagged values themselves are third-party
content and stay in ml/data/other/flagged_for_review.jsonl (gitignored), never in a committed result.

Sample bias: the files are found through GitHub, so GitLab files are mostly mirrors and small projects and CircleCI
files belong to projects that also live on GitHub. The numbers below are not a random sample of either system.
"""
import json
import pathlib
import subprocess
import sys

from scipy.stats import chi2

REPO = pathlib.Path(__file__).resolve().parents[2]
OTHER = REPO / "ml" / "data" / "other"
OUT = REPO / "ml" / "results" / "secret_crossprovider.json"
REVIEW = REPO / "ml" / "results" / "secret_crossprovider_review.json"
BIN = REPO / "target" / "release" / "examples" / "values_report"
GITHUB = json.loads((REPO / "src" / "gui" / "proof.json").read_text())["real"]
TOLERANCE = 3.0  # the model's flag rate may be up to this many times GitHub's before the gate fails


def run(files):
    rows = []
    for i in range(0, len(files), 100):
        r = subprocess.run([str(BIN), *map(str, files[i:i + 100])], capture_output=True, text=True, check=True)
        rows += [json.loads(line) for line in r.stdout.splitlines()]
    return rows


def poisson_interval(k, n, per=1000.0, alpha=0.05):
    """Exact (Garwood) interval for a rate of k events in n values, per `per` values."""
    lo = 0.0 if k == 0 else chi2.ppf(alpha / 2, 2 * k) / 2
    hi = chi2.ppf(1 - alpha / 2, 2 * (k + 1)) / 2
    return lo / n * per, hi / n * per


def summarize(provider, rows, flagged_out):
    parsed = [r for r in rows if "error" not in r]
    values = [(r["file"], v) for r in parsed for v in r["values"]]
    n = len(values)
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
    gh_rate = GITHUB["brain"] / GITHUB["values"] * 1000
    rate = len(flagged) / n * 1000 if n else 0.0
    lo, hi = poisson_interval(len(flagged), n) if n else (0.0, 0.0)
    for f, v in flagged:
        flagged_out.append(dict(provider=provider, file=pathlib.Path(f).name, job=v["job"], key=v["key"],
                                place=v["place"], score=v["score"], preview=v["preview"], length=v["length"],
                                old_rule=bool(v["heuristic"] and v["place"] != "with")))
    return dict(
        files=len(rows), parsed=len(parsed), parse_errors=len(rows) - len(parsed), values=n,
        where=places, skipped_by_exact_filters=skipped, skip_reasons=reasons,
        scored_by_model=sum(1 for _, v in values if v["score"] is not None),
        old_rule_flags=len(old), old_rule_per_1000=round(len(old) / n * 1000, 2) if n else 0.0,
        model_flags=len(flagged), model_per_1000=round(rate, 2), model_per_1000_ci95=[round(lo, 2), round(hi, 2)],
        github_model_per_1000=round(gh_rate, 2),
        ratio_to_github=round(rate / gh_rate, 1) if gh_rate else None,
        # The interval is wide when there are few flags, so the gate asks whether the data rule out "within 3x".
        within_tolerance=bool(lo <= TOLERANCE * gh_rate),
    )


def main():
    if not BIN.exists():
        sys.exit(f"build the reader first: cargo build --release --example values_report ({BIN} is missing)")
    result = dict(
        github_reference=dict(values=GITHUB["values"], old_rule_flags=GITHUB["original"], model_flags=GITHUB["brain"],
                              credential_looking=GITHUB["credential_looking"]),
        tolerance=TOLERANCE, providers={},
        sample_bias="Found through GitHub code search: GitLab files are mostly mirrors and small projects, CircleCI "
                    "files belong to projects that also live on GitHub. Not a random sample of either system.",
    )
    flagged = []
    for provider in ("gitlab", "circleci"):
        files = sorted((OTHER / provider).glob("*.yml"))
        if not files:
            print(f"no {provider} files in {OTHER / provider}; run ml/scrape_other.py", file=sys.stderr)
            continue
        result["providers"][provider] = summarize(provider, run(files), flagged)
    if REVIEW.exists():
        for provider, rv in json.loads(REVIEW.read_text()).items():
            if provider in result["providers"]:
                result["providers"][provider]["hand_review"] = rv
    OUT.write_text(json.dumps(result, indent=1) + "\n")
    (OTHER / "flagged_for_review.jsonl").write_text("".join(json.dumps(f) + "\n" for f in flagged))
    for provider, s in result["providers"].items():
        print(f"{provider}: {s['values']} values in {s['parsed']}/{s['files']} files; old rule {s['old_rule_flags']} "
              f"({s['old_rule_per_1000']}/1000), model {s['model_flags']} ({s['model_per_1000']}/1000, 95% "
              f"{s['model_per_1000_ci95']}) vs GitHub {s['github_model_per_1000']}/1000; within {TOLERANCE}x: "
              f"{s['within_tolerance']}")
    print(f"flagged values for hand review: {OTHER / 'flagged_for_review.jsonl'} ({len(flagged)})")


if __name__ == "__main__":
    main()
