"""Sample credential-shaped strings from the community-written rules of gitleaks (MIT licence).

gitleaks ships ~220 regular expressions describing real credential formats. For each rule this script
  1. parses the regex (Python's regex parser) and generates random strings that match it,
  2. extracts the secret part (the rule's capture group),
  3. re-checks every sample against the ORIGINAL regex and drops rules whose samples do not match,
  4. labels the rule "structured" (a fixed prefix or layout, e.g. `glc_...`) or "keyword" (a bare character
     class such as `[a-z0-9]{32}` that gitleaks only trusts next to a provider keyword),
  5. groups rules by provider (`github-pat`, `github-oauth` -> github) so whole providers can be held out.

The samples are generated, not leaked: no real credentials are involved.

    python3 ml/secrets/gitleaks_samples.py   ->  ml/data/secrets/gitleaks_samples.json
"""
import json
import pathlib
import random
import re
import string
import tomllib
from re import _parser as sre

REPO = pathlib.Path(__file__).resolve().parents[2]
SRC = REPO / "ml" / "data" / "secrets" / "ext" / "gitleaks" / "config" / "gitleaks.toml"
OUT = REPO / "ml" / "data" / "secrets" / "gitleaks_samples.json"
rng = random.Random(11)
ALNUM = string.ascii_letters + string.digits
SAMPLES_PER_RULE = 40
SKIP = {"generic-api-key"}  # a catch-all: its "format" is any random-looking word


def class_chars(cat):
    return {sre.CATEGORY_DIGIT: string.digits, sre.CATEGORY_WORD: ALNUM + "_",
            sre.CATEGORY_SPACE: " ", sre.CATEGORY_NOT_DIGIT: string.ascii_letters,
            sre.CATEGORY_NOT_WORD: "-.", sre.CATEGORY_NOT_SPACE: ALNUM}.get(cat, ALNUM)


def in_set(items):
    chars, negate = [], False
    for op, av in items:
        if op == sre.NEGATE:
            negate = True
        elif op == sre.LITERAL:
            chars.append(chr(av))
        elif op == sre.RANGE:
            chars.extend(chr(c) for c in range(av[0], av[1] + 1))
        elif op == sre.CATEGORY:
            chars.extend(class_chars(av))
    if negate:
        chars = [c for c in ALNUM if c not in set(chars)] or ["x"]
    return rng.choice(chars or ["x"])


def gen(parsed, groups):
    out = []
    for op, av in parsed:
        if op == sre.LITERAL:
            out.append(chr(av))
        elif op == sre.NOT_LITERAL:
            out.append(rng.choice([c for c in ALNUM if ord(c) != av]))
        elif op == sre.ANY:
            out.append(rng.choice(ALNUM))
        elif op == sre.IN:
            out.append(in_set(av))
        elif op in (sre.MAX_REPEAT, sre.MIN_REPEAT):
            lo, hi, sub = av
            hi = lo + 6 if hi == sre.MAXREPEAT else min(hi, lo + 10)
            for _ in range(rng.randint(lo, max(lo, hi))):
                out.append(gen(sub, groups))
        elif op == sre.SUBPATTERN:
            gid, _, _, sub = av
            text = gen(sub, groups)
            if gid:
                groups[gid] = text
            out.append(text)
        elif op == sre.BRANCH:
            out.append(gen(rng.choice(av[1]), groups))
        elif op == sre.GROUPREF:
            out.append(groups.get(av, ""))
        # anchors (AT) and look-arounds (ASSERT, ASSERT_NOT) generate nothing
    return "".join(out)


def literal_count(parsed):
    n = 0
    for op, av in parsed:
        if op == sre.LITERAL:
            n += 1
        elif op in (sre.MAX_REPEAT, sre.MIN_REPEAT):
            n += literal_count(av[2]) if av[0] == av[1] == 1 else 0
        elif op == sre.SUBPATTERN:
            n += literal_count(av[3])
        elif op == sre.BRANCH:
            n += min(literal_count(b) for b in av[1])
    return n


def secret_subpattern(parsed):
    """The first capture group of the rule, or None."""
    for op, av in parsed:
        if op == sre.SUBPATTERN and av[0]:
            return av[3]
        if op in (sre.MAX_REPEAT, sre.MIN_REPEAT):
            found = secret_subpattern(av[2])
            if found:
                return found
        if op == sre.SUBPATTERN:
            found = secret_subpattern(av[3])
            if found:
                return found
        if op == sre.BRANCH:
            for b in av[1]:
                found = secret_subpattern(b)
                if found:
                    return found
    return None


def main():
    rules = tomllib.load(open(SRC, "rb"))["rules"]
    out, dropped = {}, []
    for r in rules:
        rid, pattern = r["id"], r.get("regex")
        if not pattern or rid in SKIP:
            continue
        py = pattern.replace("\\z", "\\Z").replace("\\x60", "`")
        if "(?i)" in py:  # Python wants global flags first; gitleaks sometimes puts (?i) inside the pattern
            py = "(?i)" + py.replace("(?i)", "")
        try:
            compiled = re.compile(py)
            parsed = sre.parse(py)
        except Exception as e:
            dropped.append((rid, f"parse: {str(e)[:40]}"))
            continue
        sub = secret_subpattern(parsed)
        samples, tries = [], 0
        while len(samples) < SAMPLES_PER_RULE and tries < 400:
            tries += 1
            groups = {}
            whole = gen(parsed, groups)
            m = compiled.search(whole)
            if not m:
                continue
            secret = m.group(1) if compiled.groups else m.group(0)
            if secret and len(secret) >= 8 and secret not in samples:
                samples.append(secret)
        if len(samples) < 10:
            dropped.append((rid, f"only {len(samples)} valid samples"))
            continue
        target = sub if sub is not None else parsed
        provider = rid.split("-")[0]
        out[rid] = dict(provider=provider, kind="structured" if literal_count(target) >= 3 else "keyword",
                        keywords=r.get("keywords", []), samples=samples)
    OUT.write_text(json.dumps(out))
    kinds = {k: sum(1 for v in out.values() if v["kind"] == k) for k in ("structured", "keyword")}
    print(f"{len(out)} of {len(rules)} rules usable ({kinds}); {len({v['provider'] for v in out.values()})} providers; dropped {len(dropped)}")
    print("dropped:", dropped[:8])


if __name__ == "__main__":
    main()
