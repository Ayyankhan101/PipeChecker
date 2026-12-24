"""Score the fresh test set F, once, after every candidate is fixed.
Rules: docs/superpowers/plans/2026-12-24-secret-distillation.md

    python3 ml/secrets/score_fresh.py score   # synthetic parts of F -> ml/results/secret_distill.json
    python3 ml/secrets/score_fresh.py files   # flags on the GitLab/CircleCI files; writes the blind review list
    python3 ml/secrets/score_fresh.py judge   # after the review list is labelled: ship bar part 4
"""
import argparse
import json
import pathlib
import random
import subprocess
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))

import numpy as np  # noqa: E402

import distill as D  # noqa: E402
from teacher import OUT as TEACHERS  # noqa: E402

REPO = D.REPO
F_PATH = D.DATA / "fresh_test.jsonl"
F_SHA = "22cf16cce5757e90dac73ce8390d7d5b12303ca14de37384ae6577d4456d1685"
OUT = D.RESULTS / "secret_distill.json"
OTHER = REPO / "ml" / "data" / "other"
MODEL, TREES = REPO / "src" / "ml" / "secret_model.json", REPO / "src" / "ml" / "secret_trees.json"
BIN = REPO / "target" / "release" / "examples" / "values_report"


def candidates():
    """For each arm that ran: its seeds file, after checking every network still has the recorded hash."""
    out = {}
    for arm in D.ARMS:
        path = D.RESULTS / f"secret_distill_seeds_{arm}.json"
        if not path.exists():
            continue
        seeds = json.load(open(path))
        for s in seeds["seeds"]:
            assert D.sha(D.CANDIDATES / f"{arm}-s{s['seed']}.json") == s["sha256"], f"{arm} seed {s['seed']} changed"
        out[arm] = seeds
    return out


def measure(part, scores, t):
    """Every number the rules use, for one model at its own thresholds."""
    flags = part.flags(scores, t["confirm"], t["sure"])
    groups = {}
    for r, f in zip(part.rows, flags):
        groups.setdefault((r["part"], r["kind"]), []).append(bool(f))
    formats = {k: [int(sum(v)), len(v)] for (p, k), v in groups.items() if p == "unseen"}

    def picked(keep):
        return [f for (p, k), v in groups.items() if keep(p, k) for f in v]

    return dict(unseen_recall=float(np.mean(picked(lambda p, k: p == "unseen"))),
                unseen_prefixed=float(np.mean(picked(lambda p, k: p == "unseen" and not k.startswith("unprefixed:")))),
                unseen_keyword=float(np.mean(picked(lambda p, k: p == "unseen" and k.startswith("unprefixed:")))),
                seen_recall=float(np.mean(picked(lambda p, k: p == "seen"))),
                look_new_flags=int(sum(picked(lambda p, k: p == "look" and k != "hardneg"))),
                look_known_flags=int(sum(picked(lambda p, k: p == "look" and k == "hardneg"))),
                formats=formats)


def credit(a, b, alone_sd):
    """Is arm a's F-unseen recall above arm b's by more than seed noise? a, b: the ten per-seed measures."""
    diff = [x["unseen_recall"] - y["unseen_recall"] for x, y in zip(a, b)]
    mean, wins = float(np.mean(diff)), int(sum(d > 0 for d in diff))
    names = sorted(a[0]["formats"])
    hits = np.array([np.mean([x["formats"][n][0] - y["formats"][n][0] for x, y in zip(a, b)]) for n in names])
    size = np.array([a[0]["formats"][n][1] for n in names])
    picks = np.random.default_rng(0).integers(0, len(names), (10000, len(names)))
    boot = hits[picks].sum(1) / size[picks].sum(1)
    return dict(mean=mean, seeds_better=wins, per_seed=diff,
                interval95=[float(x) for x in np.quantile(boot, [0.025, 0.975])],
                passed=bool(mean > max(0.01, alone_sd) and wins >= 7))


def ship_bar(c, shipped):
    better = sum(c["formats"][n][0] > shipped["formats"][n][0] for n in c["formats"])
    worse = sum(c["formats"][n][0] < shipped["formats"][n][0] for n in c["formats"])
    parts = {
        "misses_cut_by_a_third": bool(1 - c["unseen_recall"] <= (1 - shipped["unseen_recall"]) * 2 / 3),
        "more_formats_better_than_worse": bool(better > worse),
        "seen_recall_kept": bool(c["seen_recall"] >= shipped["seen_recall"] - 0.01),
        "new_look_alikes_kept": c["look_new_flags"] <= shipped["look_new_flags"],
        "known_look_alikes_kept": c["look_known_flags"] <= shipped["look_known_flags"] + 5,
    }
    return dict(formats_better=better, formats_worse=worse, parts=parts, passed=all(parts.values()))


def score():
    assert not OUT.exists(), "F has been scored; it is scored once"
    assert D.sha(F_PATH) == F_SHA, "F is not the frozen file"
    val, _ = D.dev_parts()
    arms = candidates()
    part = D.Part(D.read(F_PATH))
    shipped_net = json.load(open(MODEL))
    at_rule = D.thresholds(val, val.shipped)
    net_val = D.scores_of(shipped_net, val.X)
    out = dict(thresholds=dict(shipped=at_rule), shipped=measure(part, part.shipped, at_rule),
               shipped_as_is=measure(part, part.shipped, dict(confirm=0.2, sure=0.5)),
               shipped_network_alone=measure(part, D.scores_of(shipped_net, part.X), D.thresholds(val, net_val)))
    for arm, seeds in arms.items():
        runs, alone = [], []
        for s in seeds["seeds"]:
            net = D.scores_of(json.load(open(D.CANDIDATES / f"{arm}-s{s['seed']}.json")), part.X)
            runs.append(measure(part, part.with_forest(net), s))
            alone.append(measure(part, net, s["network_alone"]))
        c = seeds["candidate_seed"]
        out[arm] = dict(seeds=runs, network_alone=alone, candidate_seed=c, candidate=runs[c],
                        ship_bar=ship_bar(runs[c], out["shipped"]))
    if (TEACHERS / "chosen.json").exists():
        names = json.load(open(TEACHERS / "chosen.json"))
        gate = json.load(open(D.RESULTS / "secret_distill_teacher.json"))["teacher"]
        z = sum(np.load(F_PATH.with_suffix(f".{n}.npy")).astype(np.float64) for n in names) / 2
        out["teacher_alone"] = measure(part, D.sigmoid(z), gate)
    sd = float(np.std([r["unseen_recall"] for r in out["alone"]["seeds"]], ddof=1))
    out["credit"] = dict(alone_seed_sd=sd)
    for a, b in (("self", "alone"), ("big", "alone"), ("big", "self")):
        if a in out and b in out:
            out["credit"][f"{a}_minus_{b}"] = credit(out[a]["seeds"], out[b]["seeds"], sd)
    OUT.write_text(json.dumps(out, indent=1) + "\n")
    keys = ("unseen_recall", "unseen_prefixed", "unseen_keyword", "seen_recall", "look_new_flags", "look_known_flags")
    for name in ("shipped_as_is", "shipped", "shipped_network_alone", "teacher_alone", *D.ARMS):
        if name in out:
            r = out[name].get("candidate", out[name])
            print(f"{name:22}", " ".join(f"{k}={r[k]:.4f}" if isinstance(r[k], float) else f"{k}={r[k]}" for k in keys))
    for arm in D.ARMS:
        if arm in out:
            mean = np.mean([r["unseen_recall"] for r in out[arm]["seeds"]])
            print(f"{arm}: 10-seed mean unseen {mean:.4f}; ship bar {out[arm]['ship_bar']}")
    print(json.dumps({k: (v if not isinstance(v, dict) else {x: v[x] for x in v if x != "per_seed"})
                      for k, v in out["credit"].items()}))


def flags_on_files():
    """What the dashboard's Secret check, rebuilt with whatever is in src/ml now, flags in the files."""
    subprocess.run(["cargo", "build", "--release", "--example", "values_report"], cwd=REPO, check=True,
                   capture_output=True)
    found = {}
    for provider in ("gitlab", "circleci"):
        paths = sorted(str(p) for p in (OTHER / provider).glob("*") if p.is_file())
        for s in range(0, len(paths), 200):
            out = subprocess.run([str(BIN), *paths[s:s + 200]], capture_output=True, text=True, check=True).stdout
            for line in out.splitlines():
                d = json.loads(line)
                for v in d.get("values", []):
                    if v["flagged"]:
                        k = (provider, pathlib.Path(d["file"]).name, v["key"], v["length"], v["preview"])
                        found[k] = dict(zip(("provider", "file", "key", "length", "preview"), k))
    return list(found.values())


def place(x):
    return tuple(x[k] for k in ("provider", "file", "key", "length"))


def row_key(x):
    """One flagged value. Two values can share a place (provider, file, key, length); the masked preview tells them apart."""
    return place(x) + (x["preview"],)


def files():
    arms = candidates()
    val, _ = D.dev_parts()
    old_net, old_trees = MODEL.read_bytes(), TREES.read_bytes()
    models = [("shipped_at_rule", D.thresholds(val, val.shipped), old_net)]
    for arm, seeds in arms.items():
        c = seeds["candidate_seed"]
        models.append((arm, seeds["seeds"][c], (D.CANDIDATES / f"{arm}-s{c}.json").read_bytes()))
    flags = {"shipped": flags_on_files()}
    try:
        for name, t, net in models:
            MODEL.write_bytes(net)
            trees = json.loads(old_trees)
            trees.update(confirm_threshold=t["confirm"], sure_threshold=t["sure"])
            TREES.write_text(json.dumps(trees, separators=(",", ":")))
            flags[name] = flags_on_files()
    finally:
        MODEL.write_bytes(old_net)
        TREES.write_bytes(old_trees)
        flags_on_files()  # leaves the built tool with the shipped weights again
    (OTHER / "f_real_flags.json").write_text(json.dumps(flags, indent=1) + "\n")
    labelled = {row_key(x) for x in json.load(open(OTHER / "f_real_labels.json"))}
    new = {row_key(x): x for rows in flags.values() for x in rows if row_key(x) not in labelled}
    review = list(new.values())
    random.Random(0).shuffle(review)
    (OTHER / "f_real_review.json").write_text(json.dumps(review, indent=1) + "\n")
    print({n: len(v) for n, v in flags.items()}, f"; {len(review)} new flags to read (model names left out)")


def judge():
    """Label every row of f_real_review.json into f_real_labels.json ("credential": true or false) first."""
    flags = json.load(open(OTHER / "f_real_flags.json"))
    labels = {row_key(x): x["credential"] for x in json.load(open(OTHER / "f_real_labels.json"))}
    keep = [place(x) for x in json.load(open(OTHER / "f_real_must_keep.json"))]
    out = json.load(open(OUT))
    shipped_false = sum(not labels[row_key(x)] for x in flags["shipped"])
    for name, rows in flags.items():
        got = {row_key(x) for x in rows}
        places = {place(x) for x in rows}
        r = dict(flags=len(got), listed_credentials_kept=sum(k in places for k in keep),
                 not_credentials=sum(not labels[k] for k in got), shipped_not_credentials=shipped_false)
        r["passed"] = r["listed_credentials_kept"] == len(keep) and r["not_credentials"] <= shipped_false
        out.setdefault("files", {})[name] = r
        print(name, r)
    OUT.write_text(json.dumps(out, indent=1) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("command", choices=("score", "files", "judge"))
    {"score": score, "files": files, "judge": judge}[parser.parse_args().command]()
