"""Scrape public GitHub Actions workflows via the gh CLI.

Usage: python3 ml/scrape.py --repos 60 --out ml/data/raw
Saves <owner>__<repo>__<file>.yml. Raw YAML is third-party content: kept gitignored.
"""
import argparse, json, subprocess, sys, pathlib, time

LANGS = ["python", "javascript", "typescript", "go", "rust", "java", "c++", "ruby", "php", "c#"]


def gh(*args):
    r = subprocess.run(["gh", *args], capture_output=True, text=True)
    if r.returncode != 0:
        return None
    return r.stdout


def list_repos(n, offset):
    repos = []
    per_lang = max(1, n // len(LANGS))
    for lang in LANGS:
        out = gh("search", "repos", "--language", lang, "--sort", "stars",
                 "--limit", str(per_lang + offset), "--json", "fullName")
        if out:
            repos += [x["fullName"] for x in json.loads(out)][offset:]
    return list(dict.fromkeys(repos))


def workflow_paths(repo):
    out = gh("api", f"repos/{repo}/git/trees/HEAD?recursive=1", "--jq",
             '.tree[] | select(.type=="blob") | .path')
    if not out:
        return []
    return [p for p in out.splitlines()
            if p.startswith(".github/workflows/") and p.endswith((".yml", ".yaml"))
            and p.count("/") == 2]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--repos", type=int, default=60)
    ap.add_argument("--offset", type=int, default=0, help="skip top-N per language")
    ap.add_argument("--out", default="ml/data/raw")
    a = ap.parse_args()
    out = pathlib.Path(a.out)
    out.mkdir(parents=True, exist_ok=True)
    saved = 0
    for repo in list_repos(a.repos, a.offset):
        for p in workflow_paths(repo):
            dest = out / f"{repo.replace('/', '__')}__{p.split('/')[-1]}"
            if dest.exists():
                continue
            body = gh("api", f"repos/{repo}/contents/{p}", "-H", "Accept: application/vnd.github.raw")
            if body:
                dest.write_text(body)
                saved += 1
        print(f"{repo}: total saved {saved}", file=sys.stderr)
        time.sleep(0.2)
    print(saved)


if __name__ == "__main__":
    main()
