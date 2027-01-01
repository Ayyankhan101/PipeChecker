"""Rule census: what does each rule say about a folder of real workflows?

Runs a built PipeChecker once over the folder and counts, per rule and level, the findings and the files that get
them. The counts are kept per version, so a change in a rule shows up as a change in numbers. Run it before every
release: a rule that suddenly flags many files, or one message that repeats often, usually means the CI system has
new syntax that PipeChecker does not know yet.

Rules that are off until the config turns them on (PC007, PC030, PC032) are not counted.

The folder is not in the repository (ml/data/ is ignored); ml/scrape.py collects a new one.

    python3 ml/rule_census.py                          ->  ml/results/rule_census.json
    python3 ml/rule_census.py --dry-run                    (prints only)
    python3 ml/rule_census.py --folder ml/data/other/gitlab    (another folder is never written to the results file)
"""
import argparse
import collections
import json
import pathlib
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent
RESULTS = ROOT / "ml" / "results" / "rule_census.json"


def run(binary, folder):
    """The json-v2 report for a folder. Exit code 1 only says that there are findings, so it is not an error here."""
    done = subprocess.run(
        [str(binary), str(folder), "--format", "json-v2", "--config", "/dev/null"],
        capture_output=True,
        text=True,
    )
    if not done.stdout.strip():
        raise SystemExit(f"{binary} printed no report (exit {done.returncode}): {done.stderr[-500:]}")
    report = json.loads(done.stdout)
    if not report["audited"]:
        raise SystemExit(f"no workflow could be read in {folder}: collect some with ml/scrape.py")
    return report


def census(report):
    findings = collections.Counter()
    files = collections.defaultdict(set)
    messages = collections.defaultdict(collections.Counter)
    loud = set()
    for f in report["files"]:
        for issue in f["issues"]:
            key = f"{issue.get('rule_code') or 'no code'} {issue['severity']}"
            findings[key] += 1
            files[key].add(f["file"])
            messages[key][issue["message"]] += 1
            if issue["severity"] != "Info":
                loud.add(f["file"])
    rules = {}
    for key in sorted(findings):
        text, count = messages[key].most_common(1)[0]
        rules[key] = {"files": len(files[key]), "findings": findings[key], "most_common": [count, text[:160]]}
    return {
        "audited": report["audited"],
        "failed": report["failed"],
        "files_with_a_warning_or_error": len(loud),
        "rules": rules,
    }


def show(label, new, old_label, old):
    share = 100 * new["files_with_a_warning_or_error"] / max(new["audited"], 1)
    print(f"{label}: {new['audited']} files audited, {new['failed']} could not be read")
    print(f"files with a warning or an error: {new['files_with_a_warning_or_error']} ({share:.1f}%)")
    if old:
        print(f"compared with {old_label}: {old['files_with_a_warning_or_error']}")
        if old["audited"] != new["audited"]:
            print(f"NOT the same files: {old_label} was counted on {old['audited']}, so 'was' says little")
    before = old["rules"] if old else {}
    print(f"\n{'rule':<16}{'files':>7}{'was':>7}{'findings':>10}{'was':>7}   most common message")
    for key in sorted(set(new["rules"]) | set(before)):
        now = new["rules"].get(key, {"files": 0, "findings": 0, "most_common": [0, ""]})
        was = before.get(key, {"files": 0, "findings": 0}) if old else None
        count, text = now["most_common"]
        print(
            f"{key:<16}{now['files']:>7}{was['files'] if was else '-':>7}"
            f"{now['findings']:>10}{was['findings'] if was else '-':>7}   {count}x {text[:90]}"
        )


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--binary", default=ROOT / "target" / "release" / "pipechecker")
    p.add_argument("--folder", default=ROOT / "ml" / "data" / "raw")
    p.add_argument("--label", help="name for these numbers (default: the version the program reports)")
    p.add_argument("--dry-run", action="store_true", help="print the table and leave the results file alone")
    a = p.parse_args()

    report = run(a.binary, a.folder)
    label = a.label or report["tool"]
    saved = json.loads(RESULTS.read_text()) if RESULTS.exists() else {}
    others = [k for k in saved if k != label]
    old_label = others[-1] if others else None
    new = census(report)
    old = saved.get(old_label)
    show(label, new, old_label, old)
    # the results file holds one folder only, so that its versions can be compared
    if not a.dry_run and a.folder == p.get_default("folder"):
        saved[label] = new
        RESULTS.write_text(json.dumps(saved, indent=1) + "\n")
        print(f"\nwritten to {RESULTS.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
