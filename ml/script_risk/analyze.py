"""M4 evaluation of the mined fix-commit labels against PC029, following the gate in docs/ML_ROADMAP.md.

    python3 ml/script_risk/analyze.py     -> ml/results/script_risk.json   (needs ml/data/script_risk/labels.jsonl)

Unit: one `${{ expression }}` in a run:/script: of a workflow BEFORE a human-judgement fix commit.
  positive = moved to env by the commit, kept = left in the script by the same commit ("other" is not used).
Gate pool: commits whose message names injection/untrusted/pwn/GHSL/CVE/vulnerability and no tool (mine.py already
separates tool commits; none reached this file, so the check is repeated here).
Split: by repository (md5), 60 / 20 / 20, after removing duplicate before-files. Candidates:
  PC029            the shipped exact rule (the baseline)
  extended list    PC029 plus every context class whose TRAIN precision and support clear a bar fixed in advance
  logistic model   regression on hashed tokens of the expression, threshold chosen on VAL
Difference to PC029 is F1 on the TEST repositories with a 95% interval from a bootstrap over repositories.
"""
import hashlib
import json
import pathlib
import re
import sys

import numpy as np
import yaml
from sklearn.feature_extraction import FeatureHasher
from sklearn.linear_model import LogisticRegression

sys.path.insert(0, str(pathlib.Path(__file__).parent))
from mine import EXPR, PC029, TOOL, scripts_of

REPO = pathlib.Path(__file__).resolve().parents[2]
STRONG = re.compile(r"inject|pwn|untrusted|ghsl|cve-|vulnerab", re.I)
MIN_PRECISION, MIN_SUPPORT = 0.5, 8  # fixed before looking at validation or test numbers
# Second, narrower list. The 0.75 bar was chosen AFTER seeing the training table and the corpus alarm rate of the first
# list (which fails the alarm clause of the gate), so it is reported as a post-hoc variant, not as a pre-registered result.
HP_PRECISION = 0.75
BOOTSTRAP = 2000


def context_class(expr):
    """The kind of value an expression reads: its first two path parts for github.event.*, else a family."""
    e = expr.strip()
    parts = re.findall(r"[A-Za-z_][\w-]*", e)
    if not parts:
        return "other"
    head = parts[0]
    if head == "github" and len(parts) > 1:
        if parts[1] == "event" and len(parts) > 2:
            return ".".join(parts[:4]) if parts[2] in ("pull_request", "issue", "comment", "review", "head_commit", "release", "discussion") and len(parts) > 3 else ".".join(parts[:3])
        return "github." + parts[1]
    if head in ("steps", "needs"):
        return head + ".outputs"
    return head


def split_of(repo):
    h = int(hashlib.md5(f"script:{repo}".encode()).hexdigest(), 16) % 100
    return "train" if h < 60 else ("val" if h < 80 else "test")


def f1(pred, y):
    tp = int((pred & y).sum())
    return 2 * tp / max(int(pred.sum()) + int(y.sum()), 1)


def tokens(expr):
    toks = re.findall(r"[A-Za-z_][\w-]*|\d+", expr)
    feats = [f"t:{t.lower()}" for t in toks] + [f"c:{context_class(expr)}", f"h:{toks[0].lower() if toks else ''}"]
    feats += [f"p:{'.'.join(t.lower() for t in toks[:n])}" for n in (2, 3, 4) if len(toks) >= n]
    return feats


def main():
    rows = [json.loads(line) for line in open(REPO / "ml" / "data" / "script_risk" / "labels.jsonl")]
    seen, units = set(), []
    for r in rows:
        if r["pool"] != "human" or TOOL.search(r["message"]) or not STRONG.search(r["message"]):
            continue
        for x in r["rows"]:
            if x["label"] == "other":
                continue
            key = (r["before_hash"], x["job"], x["step"], x["expr"])  # same before-file, same expression: one unit
            if key in seen:
                continue
            seen.add(key)
            units.append(dict(repo=r["repo"], expr=x["expr"], y=int(x["label"] == "positive"), pc029=bool(x["pc029"]), split=split_of(r["repo"])))
    y = np.array([u["y"] for u in units])
    repos_pos = {u["repo"] for u in units if u["y"]}
    print(f"{len(units)} labelled expressions, {int(y.sum())} positive, positives from {len(repos_pos)} repositories")
    minimums_ok = len(units) >= 300 and int(y.sum()) >= 100 and len(repos_pos) >= 40
    out = dict(units=len(units), positives=int(y.sum()), repos_with_positives=len(repos_pos), minimums_met=minimums_ok,
               by_split={s: dict(units=sum(u["split"] == s for u in units), positives=int(sum(u["y"] for u in units if u["split"] == s)),
                                 repos=len({u["repo"] for u in units if u["split"] == s})) for s in ("train", "val", "test")})
    sp = np.array([u["split"] for u in units])
    cls = np.array([context_class(u["expr"]) for u in units])

    # headroom: PC029's recall on positives (all repositories, then test only)
    p29 = np.array([u["pc029"] for u in units])
    out["pc029"] = dict(recall_all=float(p29[y == 1].mean()), precision_all=float(y[p29].mean()) if p29.any() else None,
                        recall_test=float(p29[(y == 1) & (sp == "test")].mean()))
    print(f"PC029: recall {out['pc029']['recall_all']:.2f} on positives, precision {out['pc029']['precision_all']:.2f}; test recall {out['pc029']['recall_test']:.2f}")

    # context table on TRAIN repositories only
    table = {}
    for c in sorted(set(cls)):
        m = (cls == c) & (sp == "train")
        if m.sum():
            table[c] = dict(train_pos=int(y[m].sum()), train_kept=int((1 - y[m]).sum()), pc029=bool(p29[cls == c].any()))
    include = {c for c, t in table.items() if t["train_pos"] + t["train_kept"] >= MIN_SUPPORT and t["train_pos"] / (t["train_pos"] + t["train_kept"]) >= MIN_PRECISION}
    out["extension"] = dict(rule=f"train precision >= {MIN_PRECISION} with support >= {MIN_SUPPORT}", included=sorted(include),
                            context_table={c: table[c] for c in sorted(table, key=lambda c: -(table[c]["train_pos"] + table[c]["train_kept"]))[:40]})
    include_hp = {c for c, t in table.items() if t["train_pos"] + t["train_kept"] >= MIN_SUPPORT and t["train_pos"] / (t["train_pos"] + t["train_kept"]) >= HP_PRECISION}
    out["extension"]["high_precision_included"] = sorted(include_hp)
    ext = np.array([bool(p29[i]) or cls[i] in include for i in range(len(units))])
    ext_hp = np.array([bool(p29[i]) or cls[i] in include_hp for i in range(len(units))])

    # logistic model on tokens, threshold on validation
    hasher = FeatureHasher(n_features=2 ** 12, input_type="string")
    X = hasher.transform([tokens(u["expr"]) for u in units])
    tr, va, te = sp == "train", sp == "val", sp == "test"
    model = LogisticRegression(C=0.5, max_iter=2000, class_weight="balanced").fit(X[tr], y[tr])
    pv = model.predict_proba(X[va])[:, 1]
    grid = np.linspace(0.1, 0.9, 41)
    thr = float(max(grid, key=lambda t: f1(pv >= t, y[va])))
    lr = model.predict_proba(X)[:, 1] >= thr
    cands = {"PC029": p29, "extended list": ext, "high-precision list (post hoc)": ext_hp, "logistic model": lr}

    # test-set numbers and bootstrap over repositories
    test_repos = sorted({u["repo"] for u in units if u["split"] == "test"})
    by_repo = {r: np.where((np.array([u["repo"] for u in units]) == r) & te)[0] for r in test_repos}
    rng = np.random.default_rng(0)
    res = {}
    for name, pred in cands.items():
        m = te
        tp = int((pred & (y == 1) & m).sum())
        res[name] = dict(f1=f1(pred[m], y[m]), precision=tp / max(int(pred[m].sum()), 1), recall=tp / max(int(y[m].sum()), 1), flagged=int(pred[m].sum()))
    diffs = {n: [] for n in cands if n != "PC029"}
    for _ in range(BOOTSTRAP):
        idx = np.concatenate([by_repo[r] for r in rng.choice(test_repos, len(test_repos))])
        base = f1(cands["PC029"][idx], y[idx])
        for n in diffs:
            diffs[n].append(f1(cands[n][idx], y[idx]) - base)
    for n, d in diffs.items():
        res[n]["f1_minus_pc029"] = res[n]["f1"] - res["PC029"]["f1"]
        res[n]["ci95"] = [float(np.percentile(d, 2.5)), float(np.percentile(d, 97.5))]
    out["test"] = dict(repos=len(test_repos), logistic_threshold=thr, candidates=res)
    for n, r in res.items():
        extra = f" dF1 {r['f1_minus_pc029']:+.3f} (95% {r['ci95'][0]:+.3f}..{r['ci95'][1]:+.3f})" if "ci95" in r else ""
        print(f"test {n:30} F1 {r['f1']:.3f} precision {r['precision']:.2f} recall {r['recall']:.2f}{extra}")

    # alarms on the unlabelled corpus: expressions in run:/script: of 3,413 public workflows, per 1,000 workflows
    corpus_files = sorted((REPO / "ml" / "data" / "raw").glob("*.y*ml"))
    alarms = {n: 0 for n in cands}
    files_hit = {n: 0 for n in cands}
    for f in corpus_files:
        try:
            doc = yaml.safe_load(f.read_text())
        except (yaml.YAMLError, UnicodeDecodeError):
            continue
        before = dict(alarms)
        for _, (name, text, _env) in scripts_of(doc).items():
            for e in {m.strip() for m in EXPR.findall(text or "")}:
                alarms["PC029"] += bool(PC029.search(e))
                alarms["extended list"] += bool(PC029.search(e)) or context_class(e) in include
                alarms["high-precision list (post hoc)"] += bool(PC029.search(e)) or context_class(e) in include_hp
                alarms["logistic model"] += bool(model.predict_proba(hasher.transform([tokens(e)]))[0, 1] >= thr)
        for n in alarms:
            files_hit[n] += alarms[n] > before[n]
    out["corpus_alarms"] = dict(workflows=len(corpus_files), expressions_flagged=alarms, workflows_with_an_alarm=files_hit,
                                findings_per_1000_workflows={n: 1000 * a / max(len(corpus_files), 1) for n, a in alarms.items()},
                                workflows_with_an_alarm_per_1000={n: 1000 * a / max(len(corpus_files), 1) for n, a in files_hit.items()})
    print("corpus findings per 1,000 workflows:", {n: round(v, 1) for n, v in out["corpus_alarms"]["findings_per_1000_workflows"].items()})
    print("corpus workflows with an alarm per 1,000:", {n: round(v, 1) for n, v in out["corpus_alarms"]["workflows_with_an_alarm_per_1000"].items()})
    (REPO / "ml" / "results" / "script_risk.json").write_text(json.dumps(out, indent=1))


if __name__ == "__main__":
    main()
