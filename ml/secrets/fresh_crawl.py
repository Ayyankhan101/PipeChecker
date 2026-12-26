"""A fresh crawl of public CI files to test the PC006 key rule on repositories it has never seen.
Rules: docs/superpowers/plans/2026-12-26-secret-key-rule-fresh-crawl.md (committed before any fetch).

    python3 ml/secrets/fresh_crawl.py crawl                           # ml/data/fresh3/<sample>/<kind>/*.yml
    python3 ml/secrets/fresh_crawl.py score before=DIR after=DIR      # DIR holds a built `values_report`
        -> ml/results/secret_fresh_crawl.json (counts), ml/data/fresh3/review.json (git-ignored),
           ml/data/fresh3/view.txt (what the reader sees: no build names, every long word masked)
    python3 ml/secrets/fresh_crawl.py verdict                         # joins ml/data/fresh3/labels.json, checks the bars

Needs `gh` to be signed in. Code search allows 10 searches a minute, so the crawl sleeps between searches.
Real values are never printed: key names, lengths and masked previews only.
"""
import collections
import hashlib
import json
import pathlib
import random
import subprocess
import sys
import time

sys.path.insert(0, str(pathlib.Path(__file__).parent))
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))
from fresh_test2 import ambiguous, credential_named  # noqa: E402
from scrape_other import QUERIES as USED_WORDS  # noqa: E402

REPO = pathlib.Path(__file__).resolve().parents[2]
DATA = REPO / "ml" / "data"
OUT = DATA / "fresh3"
RESULT = REPO / "ml" / "results" / "secret_fresh_crawl.json"
EARLIER = {"github": DATA / "raw", "gitlab": DATA / "other" / "gitlab", "circleci": DATA / "other" / "circleci"}
# kind: (search arguments, the path a hit must have, files per repository)
KINDS = {
    "gitlab": (["--filename", ".gitlab-ci.yml"], lambda p: p == ".gitlab-ci.yml", 1),
    "circleci": (["--filename", "config.yml"], lambda p: p == ".circleci/config.yml", 1),
    "github": (["--extension", "yml"], lambda p: p.startswith(".github/workflows/") and p.count("/") == 2, 2),
}
QUALIFIER = {"gitlab": "", "circleci": " path:.circleci", "github": " path:.github/workflows"}
# Words the earlier crawls did not use, so that the search returns other files.
BROAD = ["stage", "matrix", "checkout", "before_script", "after_script", "needs", "rules", "workflow", "executor",
         "runner", "container", "volumes", "retry", "schedule", "cron", "dependencies", "install", "publish", "upload",
         "download", "notify", "webhook", "database", "mongo", "elasticsearch", "kafka", "nginx", "tomcat", "gcc",
         "clang", "qt", "unity", "godot", "ios", "xcode", "fastlane", "expo", "electron", "tauri", "vercel", "netlify",
         "cloudflare", "digitalocean", "s3", "ecr", "gke", "eks", "lambda", "serverless", "pulumi", "packer", "molecule",
         "robot", "newman", "k6", "locust", "allure", "junit", "phpunit", "rspec", "mocha", "vitest", "webpack", "vite",
         "rollup", "gulp", "grunt", "storybook", "lighthouse", "sonarqube", "nexus", "artifactory", "harbor", "minio"]
TARGETED = ["CODECOV_TOKEN", "API_KEY", "API_TOKEN", "SECRET_KEY", "ACCESS_TOKEN", "AUTH_TOKEN", "DB_PASSWORD",
            "SONAR_TOKEN", "NPM_TOKEN", "HEROKU_API_KEY", "PRIVATE_TOKEN", "CLIENT_SECRET", "DEPLOY_TOKEN",
            "SLACK_TOKEN", "ADMIN_PASSWORD", "ENCRYPTION_KEY", "ACCESS_KEY", "JWT_SECRET", "APP_SECRET", "WEBHOOK_SECRET",
            "REGISTRY_PASSWORD", "DOCKER_PASSWORD", "SENTRY_AUTH_TOKEN", "TELEGRAM_TOKEN", "DISCORD_TOKEN",
            "AWS_SECRET_ACCESS_KEY", "MYSQL_ROOT_PASSWORD", "POSTGRES_PASSWORD", "SECRET_KEY_BASE", "LICENSE_KEY"]
CAPS = {"broad": 600, "targeted": 800}
LABELS = ("credential", "dummy", "not")
assert not set(BROAD) & set(USED_WORDS)
FAILED = collections.Counter()


def gh(*args):
    """Run gh; None on failure. Failures are counted, and too many in a row stop the crawl."""
    r = subprocess.run(["gh", *args], capture_output=True, text=True)
    what = "search" if args[0] == "search" else "fetch"
    if r.returncode == 0:
        FAILED[f"{what} in a row"] = 0
        return r.stdout
    FAILED[what] += 1
    FAILED[f"{what} in a row"] += 1
    if FAILED[f"{what} in a row"] >= (5 if what == "search" else 25):
        sys.exit(f"stopped: {FAILED[what + ' in a row']} failed {what} calls in a row; last error: {r.stderr.strip()[:200]}")
    return None


def wait_for_quota():
    """Sleep until the hourly quota for fetching files is renewed, when little of it is left."""
    r = subprocess.run(["gh", "api", "rate_limit", "--jq", ".resources.core | [.remaining, .reset] | @tsv"], capture_output=True, text=True)
    if r.returncode == 0:
        remaining, reset = map(int, r.stdout.split())
        if remaining < 300:
            pause = max(0, reset - int(time.time())) + 10
            print(f"quota: {remaining} fetches left, waiting {pause // 60} minutes", flush=True)
            time.sleep(pause)


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


def earlier_repos_and_hashes():
    repos, hashes = set(), set()
    for folder in EARLIER.values():
        for p in folder.glob("*"):
            if p.is_file():
                owner, name = p.stem.split("__")[:2]
                repos.add(f"{owner}/{name}".lower())
                hashes.add(sha(p.read_text(errors="replace")))
    return repos, hashes


def crawl():
    seen_repos, seen_hashes = earlier_repos_and_hashes()
    print(len(seen_repos), "earlier repositories are excluded", flush=True)
    log = collections.Counter()
    for sample, words in (("broad", BROAD), ("targeted", TARGETED)):
        for kind, (args, good_path, per_repo) in KINDS.items():
            dest = OUT / sample / kind
            dest.mkdir(parents=True, exist_ok=True)
            have = collections.Counter(p.stem.rsplit("__", 1)[0] for p in dest.glob("*.yml"))
            for p in dest.glob("*.yml"):
                seen_hashes.add(sha(p.read_text(errors="replace")))
            for word in words:
                if len(have) >= CAPS[sample]:
                    break
                wait_for_quota()
                out = gh("search", "code", word + QUALIFIER[kind], *args, "--limit", "100", "--json", "repository,path")
                time.sleep(7)
                for h in json.loads(out) if out else []:
                    repo, name = h["repository"], h["repository"]["nameWithOwner"]
                    stem = name.replace("/", "__")
                    if repo.get("isFork") or repo.get("isPrivate") or not good_path(h["path"]):
                        continue
                    if name.lower() in seen_repos and stem not in have:
                        log["skipped: repository seen before"] += 1
                        continue
                    if have[stem] >= per_repo or (stem not in have and len(have) >= CAPS[sample]):
                        continue
                    target = dest / f"{stem}__{pathlib.PurePosixPath(h['path']).name}"
                    if target.exists():
                        continue
                    body = gh("api", f"repos/{name}/contents/{h['path']}", "-H", "Accept: application/vnd.github.raw")
                    if not body:
                        continue
                    if sha(body) in seen_hashes:
                        log["skipped: same content as another file"] += 1
                        continue
                    seen_hashes.add(sha(body))
                    target.write_text(body)
                    have[stem] += 1
                    seen_repos.add(name.lower())
                print(f"{sample} {kind} {word!r}: {len(have)} repositories", flush=True)
    for k, v in list(log.items()) + [(f"failed {k} calls", v) for k, v in FAILED.items() if "row" not in k]:
        print(k, v)
    for sample in CAPS:
        for kind in KINDS:
            print(sample, kind, len(list((OUT / sample / kind).glob("*.yml"))), "files")


def report(binary, paths):
    """{(key, length, preview): value info} for the files, and how many files parsed."""
    found, parsed = {}, 0
    for s in range(0, len(paths), 200):
        out = subprocess.run([str(binary), *paths[s:s + 200]], capture_output=True, text=True, check=True).stdout
        for line in out.splitlines():
            d = json.loads(line)
            parsed += "values" in d
            for v in d.get("values", []):
                k = (v["key"], v["length"], v["preview"])
                if k not in found or (v["flagged"] and not found[k]["flagged"]):  # flagged anywhere counts as flagged
                    found[k] = dict(v, file=pathlib.Path(d["file"]).name)
    return found, parsed


def bare_ids(paths):
    """(key, length) of every `key: value` line whose value is only a UUID or hex, by reading the text."""
    out = set()
    for p in paths:
        for line in pathlib.Path(p).read_text(errors="replace").splitlines():
            key, sep, value = line.strip().lstrip("- ").partition(":")
            value = value.strip().strip("'\"")
            if sep and ambiguous(value):
                out.add((key.strip().strip("'\""), len(value)))
    return out


def score():
    tools = dict(a.split("=", 1) for a in sys.argv[2:] if "=" in a)
    before, after = (pathlib.Path(tools[k]) / "values_report" for k in ("before", "after"))
    out, review = {}, []
    for kind in KINDS:
        old_paths = sorted(str(p) for p in EARLIER[kind].glob("*") if p.is_file())
        old_values = set(report(after, old_paths)[0])
        for sample in CAPS:
            paths = sorted(str(p) for p in (OUT / sample / kind).glob("*.yml"))
            a, parsed = report(after, paths)
            b, _ = report(before, paths)
            fresh = [k for k in a if k not in old_values]
            ids = bare_ids(paths)
            is_id = lambda k: (k[0], k[1]) in ids  # noqa: E731
            flagged_b = [k for k in fresh if k in b and b[k]["flagged"]]
            added = [k for k in fresh if a[k]["flagged"] and not (k in b and b[k]["flagged"])]
            removed = [k for k in fresh if not a[k]["flagged"] and k in b and b[k]["flagged"]]
            out[f"{sample}/{kind}"] = dict(
                files=len(paths), files_parsed=parsed, distinct_values=len(a), also_in_earlier_sets=len(a) - len(fresh),
                fresh_values=len(fresh), flagged_before=len(flagged_b), flagged_after=sum(a[k]["flagged"] for k in fresh),
                added=len(added), added_by_key_rule=sum(a[k]["path"] == "keyed" for k in added), removed=len(removed),
                bare_ids=sum(map(is_id, fresh)),
                bare_ids_under_credential_names=sum(is_id(k) and credential_named(k[0]) for k in fresh),
                bare_ids_under_other_names_flagged=sum(is_id(k) and not credential_named(k[0]) and a[k]["flagged"] for k in fresh),
                other_names_of_bare_ids=sorted({k[0] for k in fresh if is_id(k) and not credential_named(k[0])}))
            for why, keys in (("added", added), ("removed", removed), ("before", flagged_b)):
                for k in keys:
                    v = a[k]
                    review.append(dict(sample=sample, kind=kind, why=why, key=k[0], length=k[1], preview=k[2], file=v["file"],
                                       path=v["path"], skip_reason=v.get("skip_reason"), score=v.get("score"), label=None))
            print(f"{sample}/{kind}", {k: v for k, v in out[f"{sample}/{kind}"].items() if k != "other_names_of_bare_ids"}, flush=True)
    # one row per value across the two samples (the broad one wins), then a fixed random order
    rows, seen = [], set()
    for r in review:
        k = (r["kind"], r["key"], r["length"], r["preview"], r["why"])
        if k not in seen:
            seen.add(k)
            rows.append(r)
    rng = random.Random(0)
    changed = [r for r in rows if r["why"] != "before"]
    base = [r for r in rows if r["why"] == "before"]
    rng.shuffle(base)
    rows = changed + base[:150]
    rng.shuffle(rows)
    RESULT.write_text(json.dumps(out, indent=1) + "\n")
    (OUT / "review.json").write_text(json.dumps(rows, indent=1) + "\n")
    (OUT / "view.txt").write_text("\n".join(view(n, r) for n, r in enumerate(rows)) + "\n")
    print(len(changed), "changed alarms and", min(len(base), 150), "of", len(base), "alarms of the build before are in ml/data/fresh3/review.json")


def masked(line):
    """A line with every word over 5 characters cut to 3, apart from a plain key name before the first colon."""
    head, sep, tail = line.partition(":")
    name = head.strip().lstrip("- ").strip("'\"")
    plain = sep and name and all(c.isalnum() or c in "_.-" for c in name)
    cut = lambda w: w if len(w) <= 5 or w.startswith(("$", "{{")) else w[:3] + "…"  # noqa: E731
    words = lambda text: " ".join(cut(w) for w in text.split(" "))  # noqa: E731
    return head + sep + words(tail) if plain else words(line)


def view(n, r):
    """What the reader sees for row n: the key, the length, the masked preview and masked lines around the value.
    Not which build flagged it, nor why."""
    lines = (OUT / r["sample"] / r["kind"] / r["file"]).read_text(errors="replace").splitlines()
    at = [i for i, line in enumerate(lines) if line.strip().lstrip("- ").strip("'\"").startswith(r["key"])]
    out = [f"### row {n}: {r['kind']} file, key `{r['key']}`, length {r['length']}, preview {r['preview']}"]
    for i in at[:2]:
        out += ["    " + masked(line) for line in lines[max(0, i - 4):i + 3]] + ["    --"]
    return "\n".join(out)


def verdict():
    rows = json.load(open(OUT / "review.json"))
    labels = {int(k): v for k, v in json.load(open(OUT / "labels.json")).items()}
    assert set(labels) == set(range(len(rows))) and set(labels.values()) <= set(LABELS), "every row needs one of " + str(LABELS)
    counts = json.loads(RESULT.read_text())
    counts = {k: v for k, v in counts.items() if "/" in k}
    for n, r in enumerate(rows):
        r["label"] = labels[n]
    (OUT / "review.json").write_text(json.dumps(rows, indent=1) + "\n")
    tally = lambda keep: dict(collections.Counter(r["label"] for r in rows if keep(r)))  # noqa: E731
    keyed = [r for r in rows if r["why"] == "added" and r["path"] == "keyed"]
    right = sum(r["label"] != "not" for r in keyed)
    broad_files = sum(v["files"] for k, v in counts.items() if k.startswith("broad/"))
    broad_wrong = sum(r["label"] == "not" and r["sample"] == "broad" for r in keyed)
    other = [r for r in rows if r["why"] != "before" and not (r["why"] == "added" and r["path"] == "keyed")]
    wrong_other = sum((r["why"] == "added") == (r["label"] == "not") for r in other)
    result = dict(
        key_rule_alarms=dict(n=len(keyed), labels=tally(lambda r: r in keyed), keys=sorted(r["key"] for r in keyed),
                             share_right=right / len(keyed) if keyed else None),
        bar1="too few to judge" if len(keyed) < 10 else ("pass" if right / len(keyed) >= 0.70 else "fail"),
        bar2=dict(broad_files=broad_files, wrong_rule_alarms=broad_wrong, per_1000_files=1000 * broad_wrong / broad_files,
                  verdict="pass" if 1000 * broad_wrong / broad_files <= 1 else "fail"),
        bar3=dict(other_changes=[dict(why=r["why"], key=r["key"], length=r["length"], path=r["path"], skip_reason=r["skip_reason"], label=r["label"]) for r in other],
                  wrong=wrong_other, verdict="pass" if wrong_other <= 3 else "fail"),
        alarms_of_the_build_before={kind: tally(lambda r, kind=kind: r["why"] == "before" and r["kind"] == kind) for kind in KINDS})
    RESULT.write_text(json.dumps(dict(counts, verdict=result), indent=1) + "\n")
    print(json.dumps(result, indent=1))


if __name__ == "__main__":
    command = sys.argv[1]
    if command == "crawl":
        crawl()
    elif command == "score":
        score()
    elif command == "verdict":
        verdict()
    else:
        sys.exit(__doc__)
