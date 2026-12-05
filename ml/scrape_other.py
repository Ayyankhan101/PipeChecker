"""Scrape public GitLab CI and CircleCI configs that live on GitHub, to check the PC006 secret model on them.

    python3 ml/scrape_other.py --per-query 100 --out ml/data/other

Needs `gh` to be logged in (code search requires it) and is rate-limited to 10 searches a minute, so it sleeps
between searches. Saves <out>/<provider>/<owner>__<repo>.yml, one file per repository, only the exact paths
`.gitlab-ci.yml` and `.circleci/config.yml`, no forks. The raw YAML is third-party content: ml/data is gitignored.

Sample bias, stated up front: this finds GitLab and CircleCI files through GitHub. GitLab files here are mostly
mirrors and small projects, and CircleCI files are those of projects that also live on GitHub. Neither is a random
sample of how those systems are used, and the result in ml/README.md says so.
"""
import argparse
import json
import pathlib
import subprocess
import sys
import time

PROVIDERS = {
    "circleci": (".circleci/config.yml", "config.yml", " path:.circleci"),
    "gitlab": (".gitlab-ci.yml", ".gitlab-ci.yml", ""),
}
# Different words pull different files out of the same search, so the sample is not one query's top hits.
QUERIES = ["docker", "deploy", "test", "build", "image", "script", "node", "python", "go", "rust", "java", "environment",
           "variables", "release", "lint", "cache", "aws", "npm", "pip", "make", "ruby", "php", "helm", "kubectl", "token", "password", "registry", "artifacts"]
# A second batch of words for the larger sample (M1b): languages, tools and services, so that more different files come
# out of the search than the first batch's top hits.
QUERIES += ["maven", "gradle", "sbt", "cargo", "dotnet", "swift", "flutter", "android", "terraform", "ansible", "compose",
            "sonar", "codecov", "slack", "sentry", "firebase", "heroku", "gcp", "azure", "pytest", "jest", "eslint", "mypy",
            "sphinx", "mkdocs", "hugo", "jekyll", "vue", "react", "angular", "django", "flask", "rails", "laravel", "spring",
            "kotlin", "scala", "elixir", "haskell", "julia", "latex", "ssh", "rsync", "gpg", "semantic-release", "trivy",
            "snyk", "pages", "coverage", "services", "postgres", "mysql", "redis", "rabbitmq", "selenium", "cypress",
            "playwright", "bazel", "cmake", "meson", "conan", "nix", "pre-commit", "tox", "poetry", "conda", "yarn",
            "pnpm", "bun", "deno", "debian", "alpine", "ubuntu", "windows", "macos", "arm64", "wasm", "fuzz", "benchmark"]


def gh(*args):
    r = subprocess.run(["gh", *args], capture_output=True, text=True)
    return r.stdout if r.returncode == 0 else None


def search(query, filename, per_query):
    out = gh("search", "code", query, "--filename", filename, "--limit", str(per_query), "--json", "repository,path")
    return json.loads(out) if out else []


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--per-query", type=int, default=100)
    ap.add_argument("--out", default="ml/data/other")
    ap.add_argument("--target", type=int, default=250, help="stop a provider after this many repositories")
    a = ap.parse_args()
    for provider, (exact, filename, qualifier) in PROVIDERS.items():
        dest = pathlib.Path(a.out) / provider
        dest.mkdir(parents=True, exist_ok=True)
        seen = {p.stem for p in dest.glob("*.yml")}
        for q in QUERIES:
            if len(seen) >= a.target:
                break
            hits = search(q + qualifier, filename, a.per_query)
            time.sleep(7)  # 10 code searches a minute
            for h in hits:
                repo = h["repository"]
                name = repo["nameWithOwner"]
                if h["path"] != exact or repo.get("isFork") or repo.get("isPrivate"):
                    continue
                stem = name.replace("/", "__")
                if stem in seen or len(seen) >= a.target:
                    continue
                body = gh("api", f"repos/{name}/contents/{h['path']}", "-H", "Accept: application/vnd.github.raw")
                if body:
                    (dest / f"{stem}.yml").write_text(body)
                    seen.add(stem)
            print(f"{provider} query={q!r}: {len(seen)} repositories so far", file=sys.stderr, flush=True)
    for provider in PROVIDERS:
        print(provider, len(list((pathlib.Path(a.out) / provider).glob("*.yml"))))


if __name__ == "__main__":
    main()
