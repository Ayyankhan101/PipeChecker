"""Extract every (key, value) pair that PC006 could look at from the scraped real workflows.

Covers `env:` at workflow, job and step level and the `with:` inputs of steps (where credentials such as
`password:` for a login action usually sit). Values are third-party content, so the output stays under the
gitignored ml/data/. Values longer than 300 characters are cut.

    python3 ml/secrets/extract_real.py   ->  ml/data/secrets/real.jsonl
"""
import json
import pathlib

import yaml

REPO = pathlib.Path(__file__).resolve().parents[2]
RAW = REPO / "ml" / "data" / "raw"
OUT = REPO / "ml" / "data" / "secrets" / "real.jsonl"


def scalars(mapping, where, repo, file, out, seen):
    if not isinstance(mapping, dict):
        return
    for k, v in mapping.items():
        if isinstance(v, bool):
            v = "true" if v else "false"
        if isinstance(v, (int, float)):
            v = str(v)
        if not isinstance(v, str) or not v.strip():
            continue
        key = (str(k), v[:300], repo)
        if key in seen:
            continue
        seen.add(key)
        out.append(dict(key=str(k), value=v[:300], where=where, repo=repo, file=file))


def main():
    out, seen = [], set()
    for path in sorted(RAW.glob("*.yml")):
        parts = path.name.split("__", 2)
        repo = "/".join(parts[:2])
        try:
            doc = yaml.safe_load(path.read_text())
        except Exception:
            continue
        if not isinstance(doc, dict):
            continue
        scalars(doc.get("env"), "env-workflow", repo, path.name, out, seen)
        for job in (doc.get("jobs") or {}).values():
            if not isinstance(job, dict):
                continue
            scalars(job.get("env"), "env-job", repo, path.name, out, seen)
            for step in job.get("steps") or []:
                if isinstance(step, dict):
                    scalars(step.get("env"), "env-step", repo, path.name, out, seen)
                    scalars(step.get("with"), "with", repo, path.name, out, seen)
    OUT.parent.mkdir(parents=True, exist_ok=True)
    with open(OUT, "w") as f:
        for r in out:
            f.write(json.dumps(r) + "\n")
    by = {}
    for r in out:
        by[r["where"]] = by.get(r["where"], 0) + 1
    print(len(out), "pairs from", len({r["repo"] for r in out}), "repositories;", by)


if __name__ == "__main__":
    main()
