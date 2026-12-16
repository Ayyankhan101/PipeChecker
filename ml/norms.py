"""Repo-norm drift experiment (gate G1, G2 sample, G3 sanity). Plan and fixed thresholds:
docs/superpowers/plans/2026-12-16-repo-norm-drift.md. Nothing here is tuned on results.

For each workflow, read a few named policy facts (action versions, setup-tool versions, runner image,
checkout persist-credentials). A fact is a deviation when at least MIN_SIBLINGS other workflows in the same
repository carry the same key, at least SHARE of them agree on a value, and this workflow does not use it.

    python3 -I ml/norms.py            ->  ml/results/repo_norms.json
                                          ml/results/repo_norms_review.json   (blinded G2 sample)
                                          ml/results/repo_norms_key.json      (answer key, do not read before labelling)
"""
import collections
import hashlib
import json
import pathlib
import random
import re
import sys

import yaml

RAW = pathlib.Path("ml/data/raw")
OUT = pathlib.Path("ml/results")
MIN_SIBLINGS = 4
SHARE = 0.8
NEAR_LOW = 0.5
MIN_REPO_WORKFLOWS = 5
BUDGET_WORKFLOWS = 0.08  # share of eligible workflows with any finding
BUDGET_PER_100 = 12.0  # findings per 100 eligible workflows
REVIEW_FLAGGED = 80
REVIEW_CONTROL = 80
ATTRIBUTES = ["A1", "A2", "A3", "A4"]

USES = re.compile(r"""^\s*-?\s*uses:\s*['"]?([^\s'"@#]+)@([^\s'"#]+)""")
SETUP_INPUT = re.compile(r"""^\s*-?\s*(node|python|go|java|dotnet)-version:\s*(.*?)\s*$""")
RUNS_ON = re.compile(r"""^\s*runs-on:\s*['"]?([\w.\-]+)['"]?\s*(#.*)?$""")
SHA = re.compile(r"^[0-9a-f]{40}$")
VERSION = re.compile(r"^v?(\d+)(\.\d+){0,2}$")


def repo_of(name):
    parts = name.split("__")
    return "__".join(parts[:2]), "__".join(parts[2:])


def half(repo):
    """Deterministic split by repository: 0 = development (debugging only), 1 = evaluation."""
    return int(hashlib.sha1(repo.encode()).hexdigest(), 16) % 2


def triggers(doc):
    if not isinstance(doc, dict):
        return None
    on = doc.get("on", doc.get(True))
    if isinstance(on, str):
        return {on}
    if isinstance(on, list):
        return {str(x) for x in on}
    if isinstance(on, dict):
        return {str(k) for k in on}
    return None


def norm_ref(ref):
    if SHA.match(ref):
        return ref
    m = VERSION.match(ref)
    if m:
        return "v" + m.group(1)
    return ref


def norm_setup(v):
    v = v.split(" #")[0].strip().strip("'\"")
    if not v or "${{" in v or v[0] in "[|>{&*!":
        return None
    for suffix in (".x", ".*"):
        if v.endswith(suffix):
            v = v[: -len(suffix)]
    return v


def facts_of(text):
    """{(attribute, key): {value: first line number}} for one workflow file."""
    out = {}
    lines = text.splitlines()
    try:
        doc = yaml.safe_load(text)
        parsed = True
    except yaml.YAMLError:
        doc, parsed = None, False
    trig = triggers(doc)
    call_only = trig == {"workflow_call"}

    def put(attr, key, value, line):
        out.setdefault((attr, key), {}).setdefault(value, line)

    first_checkout = None
    for i, line in enumerate(lines, 1):
        if line.lstrip().startswith("#"):
            continue
        m = USES.match(line)
        if m:
            action, ref = m.group(1), m.group(2)
            if not (action.startswith(("./", "docker://")) or ".github/workflows/" in action):
                put("A1", action.lower(), norm_ref(ref), i)
            if action.lower() == "actions/checkout" and first_checkout is None:
                first_checkout = i
            continue
        m = SETUP_INPUT.match(line)
        if m:
            v = norm_setup(m.group(2))
            if v is not None:
                put("A2", m.group(1) + "-version", v, i)
            continue
        m = RUNS_ON.match(line)
        if m and not call_only:
            label = m.group(1)
            fam = re.match(r"(ubuntu|windows|macos)-", label)
            if fam:
                put("A3", fam.group(1), label, i)

    if parsed and isinstance(doc, dict) and isinstance(doc.get("jobs"), dict):
        for job in doc["jobs"].values():
            steps = job.get("steps") if isinstance(job, dict) else None
            if not isinstance(steps, list):
                continue
            for st in steps:
                if not isinstance(st, dict):
                    continue
                u = str(st.get("uses", ""))
                if u.lower().split("@")[0] != "actions/checkout":
                    continue
                w = st.get("with") if isinstance(st.get("with"), dict) else {}
                pc = str(w.get("persist-credentials", "")).strip().lower()
                put("A4", "persist-credentials", "false" if pc == "false" else "default", first_checkout or 1)
    return out, trig, parsed


def load():
    repos = collections.defaultdict(dict)
    bad = 0
    for p in sorted(RAW.iterdir()):
        text = p.read_text(errors="replace")
        facts, trig, parsed = facts_of(text)
        bad += 0 if parsed else 1
        repo, fname = repo_of(p.name)
        repos[repo][fname] = {"facts": facts, "triggers": sorted(trig) if trig else [], "text": text}
    return repos, bad


def judge(vals, sibs, attr):
    """Return ('flag'|'near'|None, detail) for one workflow's values against its siblings' value sets."""
    n = len(sibs)
    counts = collections.Counter(v for s in sibs for v in s)
    norm = {v for v, c in counts.items() if c / n >= SHARE}
    detail = {"siblings": n, "counts": dict(counts)}
    if attr == "A4":
        if "false" in norm and "false" not in vals:
            return "flag", detail
        top, c = counts.most_common(1)[0]
        if top == "false" and NEAR_LOW <= c / n < SHARE and "false" not in vals:
            return "near", detail
        return None, detail
    if norm and not (set(vals) & norm):
        return "flag", detail
    if not norm:
        top, c = counts.most_common(1)[0]
        if NEAR_LOW <= c / n < SHARE and top not in vals:
            return "near", detail
    return None, detail


def evaluate(repos):
    rows = []  # one per judged fact
    eligible = {}
    for repo, files in repos.items():
        if len(files) < MIN_REPO_WORKFLOWS:
            continue
        eligible[repo] = len(files)
        for fname, rec in files.items():
            for (attr, key), vals in rec["facts"].items():
                sibs = [o["facts"][(attr, key)] for f, o in files.items() if f != fname and (attr, key) in o["facts"]]
                if len(sibs) < MIN_SIBLINGS:
                    continue
                verdict, detail = judge(vals, [set(s) for s in sibs], attr)
                rows.append({"repo": repo, "file": fname, "attr": attr, "key": key, "values": dict(vals),
                             "verdict": verdict, "judged": True, **detail})
    return rows, eligible


def g1(rows, eligible, selected_half):
    repos = {r for r in eligible if half(r) == selected_half} if selected_half is not None else set(eligible)
    n_wf = sum(eligible[r] for r in repos)
    flagged = [r for r in rows if r["verdict"] == "flag" and r["repo"] in repos]
    report = {"eligible_repos": len(repos), "eligible_workflows": n_wf, "attributes": {}}
    for a in ATTRIBUTES:
        fl = [r for r in flagged if r["attr"] == a]
        wf = {(r["repo"], r["file"]) for r in fl}
        judged = sum(1 for r in rows if r["attr"] == a and r["repo"] in repos)
        report["attributes"][a] = {
            "judged_facts": judged,
            "findings": len(fl),
            "workflows_flagged": len(wf),
            "workflows_flagged_pct": round(100 * len(wf) / n_wf, 2) if n_wf else 0,
            "findings_per_100": round(100 * len(fl) / n_wf, 2) if n_wf else 0,
        }
    return report, repos, n_wf


def main():
    repos, bad = load()
    rows, eligible = evaluate(repos)
    OUT.mkdir(parents=True, exist_ok=True)
    result = {"workflows": sum(len(f) for f in repos.values()), "repos": len(repos), "unparsed_yaml": bad,
              "eligible_repos": len(eligible), "thresholds": {"min_siblings": MIN_SIBLINGS, "share": SHARE,
              "near_low": NEAR_LOW, "min_repo_workflows": MIN_REPO_WORKFLOWS,
              "budget_workflows_pct": 100 * BUDGET_WORKFLOWS, "budget_per_100": BUDGET_PER_100}}

    for label, h in (("development", 0), ("evaluation", 1), ("all", None)):
        rep, rset, n_wf = g1(rows, eligible, h)
        dropped = [a for a, v in rep["attributes"].items()
                   if v["workflows_flagged_pct"] > 100 * BUDGET_WORKFLOWS or v["findings_per_100"] > BUDGET_PER_100]
        kept = [a for a in ATTRIBUTES if a not in dropped]
        fl = [r for r in rows if r["verdict"] == "flag" and r["repo"] in rset and r["attr"] in kept]
        wf = {(r["repo"], r["file"]) for r in fl}
        per_repo = collections.Counter(r["repo"] for r in fl)
        rep["dropped_attributes"] = dropped
        rep["kept_attributes"] = kept
        rep["total"] = {
            "findings": len(fl),
            "workflows_flagged": len(wf),
            "workflows_flagged_pct": round(100 * len(wf) / n_wf, 2) if n_wf else 0,
            "findings_per_100": round(100 * len(fl) / n_wf, 2) if n_wf else 0,
            "passes_g1": bool(n_wf) and len(wf) / n_wf <= BUDGET_WORKFLOWS and 100 * len(fl) / n_wf <= BUDGET_PER_100,
            "top5_repos_share_of_findings": round(sum(c for _, c in per_repo.most_common(5)) / len(fl), 3) if fl else 0,
            "repos_with_a_finding": len(per_repo),
        }
        result[label] = rep

    # blinded G2 sample from the evaluation half
    rng = random.Random(0)
    ev = result["evaluation"]
    keep = set(ev["kept_attributes"])
    evrepos = {r for r in eligible if half(r) == 1}
    flagged = [r for r in rows if r["verdict"] == "flag" and r["repo"] in evrepos and r["attr"] in keep]
    near = [r for r in rows if r["verdict"] == "near" and r["repo"] in evrepos and r["attr"] in keep]
    by = collections.defaultdict(list)
    for r in flagged:
        by[r["attr"]].append(r)
    pick = []
    per = max(1, REVIEW_FLAGGED // max(1, len(by)))
    for a, lst in sorted(by.items()):
        rng.shuffle(lst)
        pick += lst[:per]
    rest = [r for a, lst in by.items() for r in lst[per:]]
    rng.shuffle(rest)
    pick += rest[: REVIEW_FLAGGED - len(pick)]
    # controls follow the flagged mix by attribute
    mix = collections.Counter(r["attr"] for r in pick)
    nby = collections.defaultdict(list)
    for r in near:
        nby[r["attr"]].append(r)
    ctrl = []
    for a, k in mix.items():
        rng.shuffle(nby[a])
        ctrl += nby[a][:k]
    result["review_sample"] = {"flagged": len(pick), "near_miss_controls": len(ctrl),
                               "flagged_by_attr": dict(mix), "near_pool_by_attr": {a: len(v) for a, v in nby.items()}}

    items = [(r, "flagged") for r in pick] + [(r, "near") for r in ctrl]
    rng.shuffle(items)
    review, key = [], {}
    for i, (r, grp) in enumerate(items):
        rec = repos[r["repo"]][r["file"]]
        lines = rec["text"].splitlines()
        ln = min(r["values"].values())
        lo, hi = max(0, ln - 4), min(len(lines), ln + 2)
        review.append({
            "id": i, "repo": r["repo"], "file": r["file"], "attribute": r["attr"], "key": r["key"],
            "this_file_uses": sorted(r["values"]), "other_files_use": sorted(r["counts"]),
            "other_files_n": r["siblings"], "triggers": rec["triggers"],
            "snippet": [f"{j + 1}: {lines[j]}" for j in range(lo, hi)],
        })
        key[i] = {"group": grp, "counts": r["counts"], "n": r["siblings"]}
    (OUT / "repo_norms_review.json").write_text(json.dumps(review, indent=1))
    (OUT / "repo_norms_key.json").write_text(json.dumps(key, indent=1))

    # G3 sanity: other-repository value vs same-repository value, scored by 1 - sibling share
    pool = collections.defaultdict(lambda: collections.defaultdict(set))
    for repo, files in repos.items():
        for rec in files.values():
            for k, vals in rec["facts"].items():
                pool[k][repo].update(vals)
    wins = ties = total = 0
    cand = [r for r in rows if r["repo"] in evrepos and r["attr"] in keep]
    rng.shuffle(cand)
    for r in cand[:3000]:
        k = (r["attr"], r["key"])
        own = set(r["counts"])
        others = [v for repo, vs in pool[k].items() if repo != r["repo"] for v in vs if v not in own]
        if not others or not own:
            continue
        other_v, same_v = rng.choice(others), rng.choice(sorted(own))
        n = r["siblings"]
        s_other, s_same = 1 - r["counts"].get(other_v, 0) / n, 1 - r["counts"][same_v] / n
        total += 1
        wins += s_other > s_same
        ties += s_other == s_same
    result["g3_sanity"] = {"pairs": total, "other_repo_ranked_higher": round(wins / total, 3) if total else None,
                           "ties": ties, "note": "passes by construction, only catches bugs"}

    (OUT / "repo_norms.json").write_text(json.dumps(result, indent=1))
    print(json.dumps({k: result[k] for k in ("workflows", "repos", "unparsed_yaml", "eligible_repos")}))
    for label in ("development", "evaluation", "all"):
        print(label, json.dumps(result[label]["total"]), "dropped:", result[label]["dropped_attributes"])
        for a, v in result[label]["attributes"].items():
            print("   ", a, v)
    print("review", result["review_sample"])
    print("g3", result["g3_sanity"])


if __name__ == "__main__":
    sys.exit(main())
