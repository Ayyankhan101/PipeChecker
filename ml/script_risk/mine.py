"""Mine public fix commits for script-injection labels (ML roadmap stage M4). The gate is written in docs/ML_ROADMAP.md.

Three resumable stages, each appending to a jsonl file under ml/data/script_risk/ (gitignored):

    python3 ml/script_risk/mine.py search     # commits whose message looks like an injection fix   -> candidates.jsonl
    python3 ml/script_risk/mine.py commits    # which workflow files each commit modified           -> commits.jsonl
    python3 ml/script_risk/mine.py label      # before/after expressions of each modified step      -> labels.jsonl

Requests: the GitHub search and commits API through the already-authenticated `gh` CLI (generic search terms only),
and raw file contents from raw.githubusercontent.com with a generic User-Agent. Public repositories only.

Label rule (one row per `${{ expression }}` found in a `run:` or github-script `script:` of the BEFORE version):
  positive  the expression is gone from that step's script after the commit AND present in an `env:` value of the same
            step after it (the author moved it to the environment)
  kept      the expression is still in the script after the commit
  other     anything else (step removed, quoting changed, ...): not auto-labelled
Pool: a commit whose message names a tool (zizmor, actionlint, semgrep, codeql, scorecard, step-security) is "tool";
the rest are "human". Only the human pool may supply gate and test labels.
"""
import hashlib
import json
import pathlib
import re
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

import yaml

REPO = pathlib.Path(__file__).resolve().parents[2]
OUT = REPO / "ml" / "data" / "script_risk"
CANDIDATES, COMMITS, LABELS = OUT / "candidates.jsonl", OUT / "commits.jsonl", OUT / "labels.jsonl"

QUERIES = ['"script injection"', '"command injection" workflow', '"pwn request"', 'GHSL workflow injection',
           '"untrusted input" workflow', '"injection" "github.event"', 'CVE workflow injection', '"code injection" workflow',
           'fix injection "github.head_ref"', '"template injection" workflow']
YEARS = range(2020, 2027)
PAGES = 5
MAX_COMMIT_FETCHES = 1500
TOOL = re.compile(r"zizmor|actionlint|semgrep|codeql|scorecard|step-?security|dependabot|renovate", re.I)
INJECTION = re.compile(r"inject|pwn|untrusted|ghsl|cve-|vulnerab|sanitiz|escap|security|harden", re.I)
WORKFLOWISH = re.compile(r"workflow|github action|actions?\b|\.ya?ml|\bci\b|pipeline|github\.(event|head_ref)|pull_request|run:", re.I)
EXPR = re.compile(r"\$\{\{(.*?)\}\}")
# Same contexts as RISKY_CONTEXTS in src/auditors/injection.rs (PC029). Used only to report PC029's recall.
PC029 = re.compile("|".join([
    r"github\.event\.(issue|pull_request|discussion)\.(title|body)",
    r"github\.event\.pull_request\.head\.(ref|label|repo\.default_branch)",
    r"github\.event\.(comment|review|review_comment)\.body",
    r"github\.event\.pages(\.\*|\[[^\]]*\])\.page_name",
    r"github\.event\.(head_commit|commits(\.\*|\[[^\]]*\]))\.(message|(author|committer)\.(email|name))",
    r"github\.event\.workflow_run\.(head_branch|head_commit\.(message|(author|committer)\.(email|name)))",
    r"github\.head_ref"]))


def gh(path, *args):
    """GET through gh; waits and retries when the rate limit is hit."""
    for attempt in range(6):
        r = subprocess.run(["gh", "api", "-X", "GET", path, *args], capture_output=True, text=True)
        if r.returncode == 0:
            return json.loads(r.stdout)
        err = r.stderr + r.stdout
        if "rate limit" in err.lower() or "403" in err or "429" in err:
            wait = 65 if "search" in path else 120
            print(f"  rate limited, waiting {wait}s", flush=True)
            time.sleep(wait)
            continue
        if "404" in err or "422" in err or "409" in err:
            return None
        time.sleep(5)
    return None


def raw(repo, ref, path):
    url = f"https://raw.githubusercontent.com/{repo}/{ref}/{urllib.parse.quote(path)}"
    req = urllib.request.Request(url, headers={"User-Agent": "research-crawler"})
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            data = r.read()
        return data.decode("utf-8") if len(data) < 400_000 else None
    except (urllib.error.URLError, UnicodeDecodeError, TimeoutError):
        return None


def seen(path, key):
    return {json.loads(line)[key] for line in open(path)} if path.exists() else set()


def stage_search():
    OUT.mkdir(parents=True, exist_ok=True)
    done = seen(CANDIDATES, "sha")
    n = 0
    for q in QUERIES:
        for year in YEARS:
            for page in range(1, PAGES + 1):
                query = f"{q} merge:false committer-date:{year}-01-01..{year}-12-31"
                res = gh("search/commits", "-f", f"q={query}", "-f", "per_page=100", "-f", f"page={page}")
                time.sleep(7)  # well under the search limit: faster calls trip GitHub secondary rate limits
                items = (res or {}).get("items", [])
                with open(CANDIDATES, "a") as f:
                    for it in items:
                        msg = it["commit"]["message"]
                        if it["sha"] in done or not it.get("parents") or not INJECTION.search(msg):
                            continue
                        done.add(it["sha"])
                        n += 1
                        f.write(json.dumps(dict(repo=it["repository"]["full_name"], sha=it["sha"], parent=it["parents"][0]["sha"],
                                                date=it["commit"]["committer"]["date"], message=msg[:500],
                                                pool="tool" if TOOL.search(msg) else "human")) + "\n")
                if len(items) < 100:
                    break
            print(f"{q!r} {year}: {n} new candidates so far", flush=True)


def stage_commits():
    cands = [json.loads(line) for line in open(CANDIDATES)]
    done = seen(COMMITS, "sha")
    # human-pool commits first (the gate can only use those), and within a pool the ones whose message mentions
    # workflows or actions: about 1 in 20 other candidates touches a workflow file at all
    cands.sort(key=lambda c: (c["pool"] != "human", not WORKFLOWISH.search(c["message"])))
    fetched = len(done)
    with open(COMMITS, "a") as f:
        for c in cands:
            if c["sha"] in done:
                continue
            if fetched >= MAX_COMMIT_FETCHES:
                break
            fetched += 1
            info = gh(f"repos/{c['repo']}/commits/{c['sha']}")
            files = [x["filename"] for x in (info or {}).get("files", [])
                     if x.get("status") == "modified" and re.match(r"\.github/workflows/[^/]+\.ya?ml$", x["filename"])]
            f.write(json.dumps({**c, "files": files, "n_files": len((info or {}).get("files", []))}) + "\n")
            if fetched % 100 == 0:
                print(f"commits fetched: {fetched}", flush=True)


def scripts_of(doc):
    """{(job id, step index): (name, script text, [step env values])} for run: and github-script script: steps."""
    out = {}
    jobs = (doc or {}).get("jobs") if isinstance(doc, dict) else None
    for jid, job in (jobs or {}).items():
        if not isinstance(job, dict):
            continue
        job_env = [str(v) for v in (job.get("env") or {}).values()] if isinstance(job.get("env"), dict) else []
        for i, step in enumerate(job.get("steps") or []):
            if not isinstance(step, dict):
                continue
            text = step.get("run")
            if text is None and str(step.get("uses", "")).startswith("actions/github-script"):
                text = (step.get("with") or {}).get("script") if isinstance(step.get("with"), dict) else None
            env = [str(v) for v in (step.get("env") or {}).values()] if isinstance(step.get("env"), dict) else []
            out[(jid, i)] = (step.get("name") or step.get("id") or "", str(text) if text is not None else None, env + job_env)
    return out


def stage_label():
    commits = [json.loads(line) for line in open(COMMITS)]
    done = seen(LABELS, "key")
    with open(LABELS, "a") as f:
        for c in commits:
            for path in c["files"]:
                key = f"{c['sha']}:{path}"
                if key in done:
                    continue
                before, after = raw(c["repo"], c["parent"], path), raw(c["repo"], c["sha"], path)
                if not before or not after:
                    continue
                try:
                    b, a = scripts_of(yaml.safe_load(before)), scripts_of(yaml.safe_load(after))
                except yaml.YAMLError:
                    continue
                rows = []
                for step_key, (name, text, _) in b.items():
                    if not text or step_key not in a or a[step_key][0] != name:
                        continue  # step moved or renamed: not matched, not labelled
                    after_text, after_env = a[step_key][1] or "", " ".join(a[step_key][2])
                    for expr in dict.fromkeys(m.strip() for m in EXPR.findall(text)):
                        in_script = expr in {m.strip() for m in EXPR.findall(after_text)}
                        in_env = expr in {m.strip() for m in EXPR.findall(after_env)}
                        label = "kept" if in_script else ("positive" if in_env else "other")
                        rows.append(dict(job=step_key[0], step=name, expr=expr, label=label, pc029=bool(PC029.search(expr))))
                f.write(json.dumps(dict(key=key, repo=c["repo"], sha=c["sha"], path=path, pool=c["pool"], message=c["message"][:200],
                                        before_hash=hashlib.sha256(before.encode()).hexdigest()[:16], rows=rows)) + "\n")


if __name__ == "__main__":
    stages = {"search": stage_search, "commits": stage_commits, "label": stage_label}
    if len(sys.argv) != 2 or sys.argv[1] not in stages:
        sys.exit(__doc__)
    stages[sys.argv[1]]()
