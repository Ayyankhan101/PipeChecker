import hashlib
import json
import sys
from collections import Counter, defaultdict
from statistics import median

import numpy as np
from collect_runs import parse_file, ts
from sklearn.ensemble import HistGradientBoostingClassifier
from sklearn.linear_model import LogisticRegression
from sklearn.pipeline import make_pipeline
from sklearn.preprocessing import StandardScaler


def split(repo):
    bucket = int(hashlib.sha256(repo.encode()).hexdigest(), 16) % 10
    return "train" if bucket < 6 else "dev" if bucket < 8 else "test"


def histories(path, counts):
    seen = set()
    with open(path) as source:
        for line in source:
            rec = json.loads(line)
            counts["files"] += 1
            parts = parse_file(rec["file"])
            if rec["status"] != "ok" or not parts:
                counts["skipped_files"] += 1
                continue
            repo = "/".join(parts[:2]).lower()
            groups = defaultdict(list)
            ids = Counter(r[5] for r in rec["runs"] if len(r) == 7)
            for row in rec["runs"]:
                status, event, attempt, seconds, created = row[:5]
                if not event:
                    continue
                runs = groups[event]
                if status != "success" or attempt != 1 or seconds < 30:
                    continue
                if len(row) == 5:
                    counts["legacy_runs"] += 1
                    runs.append((ts(created), 0, seconds))
                elif len(row) == 7 and row[5] and ids[row[5]] == 1 and row[6]:
                    runs.append((ts(row[6]), row[5], seconds))
            for event, runs in groups.items():
                times = Counter(r[:2] for r in runs)
                ordered = sorted(r for r in runs if times[r[:2]] == 1)
                counts["groups"] += 1
                if len(ordered) < 30:
                    counts["short_groups"] += 1
                    continue
                # Exact duplicate timelines only. Mirror provenance is unavailable.
                key = (event, tuple((t, s) for t, _, s in ordered))
                if key in seen:
                    counts["duplicate_groups"] += 1
                    continue
                seen.add(key)
                yield repo, event, [s for _, _, s in ordered]


def change(current, base):
    return (current - base) / max(30, base / 5)


def features(past):
    base = median(past[:-5])
    recent = median(past[-5:])
    smooth = base
    for value in past[-5:]:
        smooth = 0.7 * smooth + 0.3 * value
    return [
        change(recent, base),
        change(smooth, base),
        np.log(base),
        median(abs(v - base) for v in past[:-5]) / base,
        *(v / base for v in past[-5:]),
    ]


def windows(values):
    start = previous = -5
    for i in range(25, len(values) - 4):
        positive = change(median(values[i : i + 5]), median(values[i - 20 : i])) >= 1
        if positive:
            if i - previous >= 5:
                start = i
            previous = i
        yield features(values[i - 25 : i]), i - start if positive else -1


def dataset(groups):
    x, offsets, boundaries = [], [], []
    for repo, event, values in groups:
        begin = len(x)
        for features_at_i, offset in windows(values):
            x.append(features_at_i)
            offsets.append(offset)
        boundaries.append((repo, event, begin, len(x)))
    return np.asarray(x), np.asarray(offsets), boundaries


def alerts(scores, threshold, boundaries):
    for _, _, begin, end in boundaries:
        ready = begin
        for i in range(begin, end):
            if i >= ready and scores[i] >= threshold:
                yield i
                ready = i + 6


def tune(scores, boundaries, target):
    # Raising the threshold cannot increase greedy, equally spaced alert counts.
    options = np.append(np.unique(scores), np.inf)
    lo, hi = 0, len(options) - 1
    while lo < hi:
        mid = (lo + hi) // 2
        if sum(1 for _ in alerts(scores, options[mid], boundaries)) > target:
            lo = mid + 1
        else:
            hi = mid
    return float(options[lo])


def report(scores, threshold, offsets, boundaries):
    emitted = set(alerts(scores, threshold, boundaries))
    hits, first = 0, {}
    repos, events = defaultdict(Counter), defaultdict(Counter)
    for repo, event, begin, end in boundaries:
        for i in range(begin, end):
            fired = i in emitted
            episode = i - offsets[i]
            detected = fired and offsets[i] >= 0 and episode not in first
            if fired and offsets[i] >= 0:
                hits += 1
                first.setdefault(episode, int(offsets[i]))
            for row in (repos[repo], events[event]):
                row["windows"] += 1
                row["alerts"] += int(fired)
                row["episodes"] += int(offsets[i] == 0)
                row["detected"] += int(detected)
    rate = 100 * len(emitted) / len(scores)
    result = {
        "threshold": threshold if np.isfinite(threshold) else None,
        "alerts": len(emitted),
        "per100": round(rate, 3),
        "within_cap": rate <= 5,
        "detected": len(first),
        "precision": round(hits / len(emitted), 4) if emitted else None,
        "median_delay": median(first.values()) if first else None,
        "by_event": events,
        "repo_windows_p50_p90": np.percentile([r["windows"] for r in repos.values()], [50, 90]).tolist(),
        "repo_alerts_p50_p90": np.percentile([r["alerts"] for r in repos.values()], [50, 90]).tolist(),
    }
    return result, np.array([r["detected"] for r in repos.values()])


def main(path):
    counts, groups = Counter(), defaultdict(list)
    for group in histories(path, counts):
        groups[split(group[0])].append(group)
    print("Exploratory only. Release gate ineligible. Mirror provenance unknown.")
    if counts["legacy_runs"]:
        print("Legacy ordering uses creation time. No stable run IDs or completion times.")
    print(json.dumps(counts))
    data = {}
    for part in ("train", "dev", "test"):
        x, offsets, bounds = data[part] = dataset(groups[part])
        print(
            part,
            json.dumps(
                {
                    "repos": len({b[0] for b in bounds}),
                    "groups": len(bounds),
                    "windows": len(x),
                    "episodes": int(sum(offsets == 0)),
                    "positive_repos": len({r for r, _, a, b in bounds if 0 in offsets[a:b]}),
                }
            ),
        )
        if not len(x):
            raise SystemExit("Insufficient eligible groups for a repository split")
    train, labels, _ = data["train"]
    dev, _, dev_bounds = data["dev"]
    test, offsets, bounds = data["test"]
    methods = {"median": (dev[:, 0], test[:, 0]), "ewma": (dev[:, 1], test[:, 1])}
    for name, model in [
        ("logistic", make_pipeline(StandardScaler(), LogisticRegression(max_iter=500))),
        (
            "boosted",
            HistGradientBoostingClassifier(
                max_iter=60, max_leaf_nodes=7, early_stopping=False, random_state=0
            ),
        ),
    ]:
        model.fit(train, labels >= 0)
        methods[name] = (model.predict_proba(dev)[:, 1], model.predict_proba(test)[:, 1])
    # Match the pilot's development volume, reserving headroom below 5/100.
    target = min(len(dev) * 4 // 100, len(list(alerts(dev[:, 0], 1, dev_bounds))))
    print("dev alert target", target)
    thresholds = {k: tune(d, dev_bounds, target) for k, (d, _) in methods.items()}
    methods["pilot"] = methods["median"]
    thresholds["pilot"] = 1
    detected = {}
    for name, (d, scores) in methods.items():
        result, detected[name] = report(scores, thresholds[name], offsets, bounds)
        result["dev_alerts"] = len(list(alerts(d, thresholds[name], dev_bounds)))
        print(name, json.dumps(result))
    for learned in ("logistic", "boosted"):
        for baseline in ("median", "ewma"):
            delta = detected[learned] - detected[baseline]
            draws = np.random.default_rng(0).choice(delta, (2000, len(delta))).sum(axis=1)
            print(
                learned,
                "minus",
                baseline,
                "episodes",
                delta.sum(),
                "paired repo bootstrap 95% CI",
                np.percentile(draws, [2.5, 97.5]),
            )


if __name__ == "__main__":
    main(sys.argv[1])
