"""Can we suggest a job's `permissions:` block from what the job does? (ML roadmap stage M3, for PC014)

PC014 says "add permissions" and stops. This asks whether a model can say WHICH permissions. Labels do not come from
PipeChecker: they are the `permissions:` blocks humans wrote in the 3,300 public workflows of ml/data/raw (223 repos).
A sample is one job with its own `permissions:`, or, for workflows with a top-level block, the union of the jobs that
inherit it. `read-all` / `write-all` shapes are left out (47). That leaves 4,212 samples from 191 repos.

Population shift, stated up front: PC014 fires on jobs that have NO `permissions:` block, but every sample here is a job
where a person wrote one, usually in a more security-minded repo. Numbers here do not transfer unchanged to the jobs
PC014 actually sees.

Features: the actions a job uses (name without version), the keys it passes to them, shell words that touch the
GitHub API or push (`gh pr`, `git push`, `docker push`, ...), whether it passes GITHUB_TOKEN, and the workflow's events.

Four ways to predict, all scored on held-out REPOSITORIES (5-fold GroupKFold by repo):
  always_read   `contents: read` for everything (the most common block)
  hand_table    a table of what well-known actions need, written from the actions' documentation BEFORE looking at
                any result below, and not changed afterwards
  learned       per-scope logistic regression on the features above (read and write decided separately); three
                thresholds were tried on the same folds, so the best of them is slightly optimistic
  revised_table the hand table after review (see below), scored as a second, separate row

Ship gate, decided before looking: the learned model must beat hand_table by at least 0.05 in exact-match rate AND not
under-grant more often, at the same operating point. If it does not, the model does not ship: the hand table is the
answer (and is not ML), or nothing ships.

Review after the first run (the frozen hand_table row is kept unchanged): the product's worst error is suggesting a WRITE
scope a job does not need, which the metrics above only count softly. So item-level precision per (scope, level) is
reported too, and write entries that the actions' own documentation makes conditional (id-token only for OIDC logins,
packages only for ghcr.io) are conditional in revised_table, which is the table that ships (src/ml/permissions_table.json,
labelled "revised after the evaluation" wherever it is quoted).

Metrics. Levels are ordered none < read < write. A prediction UNDER-GRANTS when it gives a scope less than the human
did (a workflow that would break); it OVER-GRANTS when it gives more. "exact" means the same scope-and-level set. The
human labels are what people chose, not what is minimal: many over-grant, so over-grant counts against the model only
softly. This is a stated limit of the labels.

    python3 ml/permissions/analyze.py     -> ml/results/permissions.json
"""
import collections
import json
import pathlib
import re

import numpy as np
import yaml
from sklearn.feature_extraction import DictVectorizer
from sklearn.linear_model import LogisticRegression
from sklearn.model_selection import GroupKFold

REPO = pathlib.Path(__file__).resolve().parents[2]
RAW = REPO / "ml" / "data" / "raw"
OUT = REPO / "ml" / "results" / "permissions.json"
LEVEL = {"none": 0, "read": 1, "write": 2}
SCOPES = ["actions", "attestations", "checks", "contents", "deployments", "discussions", "id-token", "issues",
          "packages", "pages", "pull-requests", "security-events", "statuses"]

# ---- hand table: written from the actions' documentation, then frozen ------------------------------------------
HAND = {
    "actions/checkout": {"contents": 1},
    "actions/upload-artifact": {}, "actions/download-artifact": {}, "actions/cache": {},
    "actions/setup-node": {}, "actions/setup-python": {}, "actions/setup-go": {}, "actions/setup-java": {},
    "actions/deploy-pages": {"pages": 2, "id-token": 2}, "actions/upload-pages-artifact": {},
    "actions/configure-pages": {"pages": 1},
    "actions/labeler": {"contents": 1, "pull-requests": 2},
    "actions/stale": {"issues": 2, "pull-requests": 2},
    "actions/first-interaction": {"issues": 2, "pull-requests": 2},
    "actions/attest-build-provenance": {"attestations": 2, "id-token": 2},
    "actions/dependency-review-action": {"contents": 1},
    "github/codeql-action/init": {"security-events": 2, "contents": 1},
    "github/codeql-action/analyze": {"security-events": 2, "contents": 1},
    "github/codeql-action/upload-sarif": {"security-events": 2},
    "softprops/action-gh-release": {"contents": 2},
    "peter-evans/create-pull-request": {"contents": 2, "pull-requests": 2},
    "stefanzweifel/git-auto-commit-action": {"contents": 2},
    "ad-m/github-push-action": {"contents": 2},
    "aws-actions/configure-aws-credentials": {"id-token": 2},
    "google-github-actions/auth": {"id-token": 2},
    "azure/login": {"id-token": 2},
    "pypa/gh-action-pypi-publish": {"id-token": 2},
    "docker/login-action": {"packages": 2},
    "docker/build-push-action": {},
    "codecov/codecov-action": {},
    "dorny/paths-filter": {"pull-requests": 1, "contents": 1},
    "dependabot/fetch-metadata": {"pull-requests": 1},
    "release-drafter/release-drafter": {"contents": 2, "pull-requests": 1},
    "marocchino/sticky-pull-request-comment": {"pull-requests": 2},
    "peaceiris/actions-gh-pages": {"contents": 2},
    "actions/github-script": {"contents": 1},
}
HAND_RUN = [  # (regex over the shell text, scope, level)
    (r"\bgh\s+pr\b", "pull-requests", 2), (r"\bgh\s+issue\b", "issues", 2), (r"\bgh\s+release\b", "contents", 2),
    (r"\bgit\s+push\b", "contents", 2), (r"\bgit\s+tag\b", "contents", 1), (r"\bgh\s+run\b", "actions", 1),
]


def read_perms(block):
    """A permissions mapping to {scope: level}; None for the read-all / write-all shapes."""
    if not isinstance(block, dict):
        return None
    out = {}
    for k, v in block.items():
        lvl = LEVEL.get(str(v).lower())
        if lvl is None:
            return None
        out[str(k).strip().lower()] = lvl
    return out


def action_name(uses):
    if not isinstance(uses, str) or uses.startswith(("docker://", "./")):
        return None
    return uses.split("@")[0].lower()


def events_of(doc):
    on = doc.get("on", doc.get(True))
    if isinstance(on, str):
        return [on]
    if isinstance(on, (list, dict)):
        return [str(x) for x in on]
    return []


def job_features(job, events):
    f = {}
    for e in events:
        f["e:" + e] = 1
    for st in job.get("steps") or []:
        if not isinstance(st, dict):
            continue
        a = action_name(st.get("uses"))
        if a:
            f["a:" + a] = 1
            w = st.get("with")
            if isinstance(w, dict):
                for k, v in w.items():
                    f[f"k:{a}:{k}"] = 1
                    if isinstance(v, str) and "ghcr.io" in v:
                        f["v:ghcr"] = 1
                    if isinstance(v, str) and ("github.token" in v or "secrets.GITHUB_TOKEN" in v):
                        f["token"] = 1
        run = st.get("run")
        if isinstance(run, str):
            for pat, scope, lvl in HAND_RUN:
                if re.search(pat, run):
                    f[f"r:{scope}:{lvl}"] = 1
            for word in ("npm publish", "docker push", "twine upload", "cargo publish", "curl", "api.github.com", "git commit"):
                if word in run:
                    f["r:" + word] = 1
            if "GITHUB_TOKEN" in run or "github.token" in run:
                f["token"] = 1
        env = st.get("env")
        if isinstance(env, dict) and any(isinstance(v, str) and ("GITHUB_TOKEN" in v or "github.token" in v) for v in env.values()):
            f["token"] = 1
    if job.get("environment"):
        f["environment"] = 1
    return f


def load():
    samples = []
    for path in sorted(RAW.glob("*.yml")):
        repo = "__".join(path.name.split("__")[:2])
        try:
            doc = yaml.safe_load(path.read_text())
        except Exception:
            continue
        if not isinstance(doc, dict) or not isinstance(doc.get("jobs"), dict):
            continue
        events = events_of(doc)
        top = read_perms(doc["permissions"]) if "permissions" in doc else None
        inherit, n_inherit = {}, 0
        for job in doc["jobs"].values():
            if not isinstance(job, dict) or "uses" in job:  # reusable-workflow calls take their rights from the caller
                continue
            if "permissions" in job:
                lab = read_perms(job["permissions"])
                if lab is not None:
                    samples.append(dict(repo=repo, label=lab, feats=job_features(job, events), kind="job"))
            elif top is not None:
                inherit.update(job_features(job, events))
                n_inherit += 1
        if top is not None and n_inherit:
            samples.append(dict(repo=repo, label=top, feats=inherit, kind="workflow"))
    return samples


# ---- predictions -----------------------------------------------------------------------------------------------
def pred_always_read(s):
    return {"contents": 1}


def pred_hand(s):
    p = {}
    for k in s["feats"]:
        if k.startswith("a:") and k[2:] in HAND:
            for scope, lvl in HAND[k[2:]].items():
                p[scope] = max(p.get(scope, 0), lvl)
        if k.startswith("r:") and k.count(":") == 2:
            _, scope, lvl = k.split(":")
            p[scope] = max(p.get(scope, 0), int(lvl))
    if "v:ghcr" in s["feats"]:
        p["packages"] = 2
    return {k: v for k, v in p.items() if v > 0}


TABLE = json.loads((REPO / "src" / "ml" / "permissions_table.json").read_text())


def pred_revised(s):
    """The shipped table. Conditions look at the job's input keys and values (flattened to features here)."""
    f = s["feats"]
    p = {}
    for k in f:
        if k.startswith("a:") and k[2:] in TABLE["actions"]:
            a = k[2:]
            for g in TABLE["actions"][a]:
                if "if_input" in g and f"k:{a}:{g['if_input']}" not in f:
                    continue
                if "unless_input" in g and f"k:{a}:{g['unless_input']}" in f:
                    continue
                if "if_value_contains" in g and "v:ghcr" not in f:
                    continue
                p[g["scope"]] = max(p.get(g["scope"], 0), LEVEL[g["level"]])
        if k.startswith("r:") and k.count(":") == 2:
            _, scope, lvl = k.split(":")
            p[scope] = max(p.get(scope, 0), int(lvl))
    return {k: v for k, v in p.items() if v > 0}


def item_precision(samples, preds):
    """Per (scope, level) the table suggests: how often a person granted at least that. Write items matter most."""
    hit, tot = collections.Counter(), collections.Counter()
    for s, p in zip(samples, preds):
        for k, v in p.items():
            key = f"{k}:{'write' if v == 2 else 'read'}"
            tot[key] += 1
            hit[key] += s["label"].get(k, 0) >= v
    return {k: dict(suggested=tot[k], granted_by_people=round(hit[k] / tot[k], 3)) for k in sorted(tot, key=lambda x: -tot[x])}


def exact_vector(samples, preds):
    return np.array([{k: v for k, v in p.items() if v > 0} == {k: v for k, v in s["label"].items() if v > 0}
                     for s, p in zip(samples, preds)], dtype=float)


def bootstrap_diff(groups, a, b, rounds=2000, seed=0):
    """95% interval of mean(a) - mean(b), resampling whole repositories (samples of one repo are alike)."""
    rng = np.random.default_rng(seed)
    repos = sorted(set(groups))
    idx = {r: np.where(groups == r)[0] for r in repos}
    diffs = []
    for _ in range(rounds):
        pick = rng.choice(len(repos), len(repos))
        ii = np.concatenate([idx[repos[j]] for j in pick])
        diffs.append(a[ii].mean() - b[ii].mean())
    return [round(float(np.percentile(diffs, 2.5)), 4), round(float(np.percentile(diffs, 97.5)), 4)]


def score(samples, preds):
    n = len(samples)
    exact = under = over = extra = write_hit = write_all = 0
    for s, p in zip(samples, preds):
        lab = {k: v for k, v in s["label"].items() if v > 0}
        pp = {k: v for k, v in p.items() if v > 0}
        exact += pp == lab
        u = any(pp.get(k, 0) < v for k, v in lab.items())
        o = any(v > lab.get(k, 0) for k, v in pp.items())
        under += u
        over += o and not u
        extra += sum(max(0, v - lab.get(k, 0)) for k, v in pp.items())
        for k, v in lab.items():
            if v == 2:
                write_all += 1
                write_hit += pp.get(k, 0) == 2
    return dict(n=n, exact=round(exact / n, 4), under_grant=round(under / n, 4), over_grant_only=round(over / n, 4),
                extra_levels_per_job=round(extra / n, 3), write_recall=round(write_hit / max(write_all, 1), 4))


def fit_predict(train, test, t_any, t_write):
    vec = DictVectorizer()
    X = vec.fit_transform([s["feats"] for s in train])
    Xt = vec.transform([s["feats"] for s in test])
    preds = [dict() for _ in test]
    for scope in SCOPES:
        for lvl, thr in ((1, t_any), (2, t_write)):
            y = np.array([s["label"].get(scope, 0) >= lvl for s in train])
            if y.sum() < 5 or y.sum() == len(y):
                continue
            clf = LogisticRegression(C=1.0, max_iter=300).fit(X, y)
            for i, h in enumerate(clf.predict_proba(Xt)[:, 1] >= thr):
                if h:
                    preds[i][scope] = max(preds[i].get(scope, 0), lvl)
    return preds


def main():
    samples = load()
    groups = np.array([s["repo"] for s in samples])
    print(f"{len(samples)} samples from {len(set(groups))} repos "
          f"({sum(s['kind'] == 'job' for s in samples)} jobs, {sum(s['kind'] == 'workflow' for s in samples)} workflows)")
    result = dict(samples=len(samples), repos=len(set(groups)), methods={})
    top = collections.Counter(groups).most_common(1)[0]
    result["largest_repo_share"] = round(top[1] / len(samples), 3)
    hand_preds = [pred_hand(s) for s in samples]
    rev_preds = [pred_revised(s) for s in samples]
    for name, preds in (("always_read", [pred_always_read(s) for s in samples]), ("hand_table", hand_preds),
                        ("revised_table", rev_preds)):
        result["methods"][name] = score(samples, preds)
    result["item_precision_hand_table"] = item_precision(samples, hand_preds)
    result["item_precision_revised_table"] = item_precision(samples, rev_preds)
    folds = list(GroupKFold(n_splits=5).split(samples, groups=groups))
    for name, thr in (("learned_p0.5", 0.5), ("learned_p0.35", 0.35), ("learned_p0.2", 0.2)):
        preds = [None] * len(samples)
        for tr, te in folds:
            out = fit_predict([samples[i] for i in tr], [samples[i] for i in te], thr, thr)
            for i, p in zip(te, out):
                preds[i] = p
        result["methods"][name] = score(samples, preds)
        if name == "learned_p0.5":
            result["exact_gain_learned_p0.5_over_hand_table_ci95_by_repo"] = bootstrap_diff(
                groups, exact_vector(samples, preds), exact_vector(samples, hand_preds))
    labels = collections.Counter(tuple(sorted((k, v) for k, v in s["label"].items() if v > 0)) for s in samples)
    result["most_common_labels"] = [[dict(k), n] for k, n in labels.most_common(6)]
    OUT.write_text(json.dumps(result, indent=1) + "\n")
    print("largest repo share", result["largest_repo_share"], "| exact gain of learned_p0.5 over hand_table, 95% by repo:",
          result["exact_gain_learned_p0.5_over_hand_table_ci95_by_repo"])
    for name, m in result["methods"].items():
        print(f"{name:14} exact {m['exact']:.3f}  under-grant {m['under_grant']:.3f}  over-only {m['over_grant_only']:.3f}  "
              f"extra/job {m['extra_levels_per_job']:.2f}  write recall {m['write_recall']:.3f}")


if __name__ == "__main__":
    main()
