"""The fresh test set for the distillation experiment. Frozen before any teacher or student run.

Formats in `UNSEEN` and `NEW_PROVIDERS` are in neither gen_data.py nor the gitleaks samples. Every value is random,
built to a format; none is a real credential.

    python3 ml/secrets/fresh_test.py   ->  ml/data/secrets/fresh_test.jsonl, and prints its SHA-256
"""
import base64
import hashlib
import json
import os
import pathlib
import random
import re
import string
import sys

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import gen_data as G  # noqa: E402

SEED = 20261224
OUT = G.DATA / "fresh_test.jsonl"

LOW = string.ascii_lowercase + string.digits
UPPER = string.ascii_uppercase + string.digits
rs, digits, ALNUM, HEX, B64, B64URL = G.rs, G.digits, G.ALNUM, G.HEX, G.B64, G.B64URL

# name -> generator, all with a provider prefix
UNSEEN = {
    "supabase": lambda: "sbp_" + rs(HEX, 40),
    "groq": lambda: "gsk_" + rs(ALNUM, 52),
    "xai": lambda: "xai-" + rs(ALNUM, 80),
    "replicate": lambda: "r8_" + rs(ALNUM, 37),
    "resend": lambda: "re_" + rs(ALNUM, 8) + "_" + rs(ALNUM, 24),
    "render": lambda: "rnd_" + rs(ALNUM, 28),
    "neon": lambda: "napi_" + rs(LOW, 64),
    "cerebras": lambda: "csk-" + rs(LOW, 48),
    "tavily": lambda: "tvly-" + rs(ALNUM, 32),
    "firecrawl": lambda: "fc-" + rs(HEX, 32),
    "pinecone": lambda: "pcsk_" + rs(ALNUM, 6) + "_" + rs(ALNUM, 63),
    "langsmith": lambda: "lsv2_pt_" + rs(HEX, 32) + "_" + rs(HEX, 10),
    "modal": lambda: "as-" + rs(ALNUM, 22),
    "figma": lambda: "figd_" + rs(B64URL, 40),
    "paddle": lambda: "pdl_live_apikey_" + rs(LOW, 26) + "_" + rs(ALNUM, 22),
    "tailscale": lambda: "tskey-auth-" + rs(ALNUM, 12) + "CNTRL-" + rs(ALNUM, 32),
    "buildkite": lambda: "bkua_" + rs(HEX, 40),
    "circleci": lambda: "CCIPAT_" + rs(ALNUM, 22) + "_" + rs(HEX, 40),
    "fireworks": lambda: "fw_" + rs(ALNUM, 24),
    "posthog": lambda: "phx_" + rs(ALNUM, 43),
    "voyage": lambda: "pa-" + rs(B64URL, 43),
    "crates": lambda: "cio" + rs(ALNUM, 32),
    "stytch": lambda: "secret-live-" + rs(B64URL, 36),
    "inngest": lambda: "signkey-prod-" + rs(HEX, 64),
    "trigger": lambda: "tr_prod_" + rs(ALNUM, 24),
    "unkey": lambda: "unkey_" + rs(ALNUM, 24),
    "svix": lambda: "whsec_" + rs(B64, 32),
    "nvidia": lambda: "nvapi-" + rs(B64URL, 64),
    "anyscale": lambda: "esecret_" + rs(ALNUM, 24),
    "vercel_blob": lambda: "vercel_blob_rw_" + rs(ALNUM, 16) + "_" + rs(ALNUM, 32),
}
# random strings with no prefix, placed under a key that names a provider training never saw
NEW_PROVIDERS = ["mistral", "together", "upstash", "weaviate", "qdrant", "zilliz", "axiom", "tinybird", "convex", "knock"]


def word(r, lo=3, hi=9):
    return "".join(r.choice(string.ascii_lowercase) for _ in range(r.randint(lo, hi)))


def b64text(words):
    return base64.b64encode(" ".join(words).encode()).decode()


# non-secrets of kinds gen_data.hardneg() never produces
LOOKALIKES = {
    "aws_arn": lambda r: f"arn:aws:iam::{digits(12)}:role/{word(r)}-{word(r)}-role",
    "aws_region": lambda r: r.choice(["us", "eu", "ap"]) + "-" + r.choice(["east", "west", "central", "south"])
    + f"-{r.randint(1, 3)}",
    "account_id": lambda r: digits(12),
    "bucket": lambda r: f"s3://{word(r)}-{word(r)}-artifacts/{word(r)}",
    "k8s_name": lambda r: f"{word(r)}-{word(r)}-{rs(LOW, 10)}-{rs(LOW, 5)}",
    "semver_range": lambda r: r.choice(["^", "~", ">="]) + f"{r.randint(0, 30)}.{r.randint(0, 30)}.{r.randint(0, 30)}",
    "ssh_public": lambda r: "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAI" + rs(B64, 43),
    "analytics_id": lambda r: r.choice(["G-" + rs(UPPER, 10), "GTM-" + rs(UPPER, 7), "UA-" + digits(8) + "-1"]),
    "oauth_client": lambda r: f"{digits(12)}-{rs(LOW, 32)}.apps.googleusercontent.com",
    "publishable": lambda r: r.choice(["pk_live_", "pk_test_"]) + rs(ALNUM, 24),
    "short_sha": lambda r: rs(HEX, r.randint(7, 12)),
    "tf_address": lambda r: f"module.{word(r)}.aws_{word(r)}.{word(r)}[{r.randint(0, 9)}]",
    "maven": lambda r: f"com.{word(r)}.{word(r)}:{word(r)}-{word(r)}:{r.randint(0, 9)}.{r.randint(0, 20)}.0",
    "url_query": lambda r: f"https://{word(r)}.example.com/{word(r)}?{word(r)}={word(r)}&page={r.randint(1, 99)}",
    "quantity": lambda r: r.choice([f"{r.randint(1, 999)}m", f"{r.randint(1, 64)}Gi", f"{r.randint(64, 4096)}Mi"]),
    "flag_name": lambda r: "ENABLE_" + word(r).upper() + "_" + word(r).upper(),
    "hostname": lambda r: f"{word(r)}.{word(r)}.svc.cluster.local",
    "ip": lambda r: f"10.{r.randint(0, 255)}.{r.randint(0, 255)}.{r.randint(1, 254)}",
    "timezone": lambda r: r.choice(["America/New_York", "Europe/Berlin", "Asia/Karachi", "Australia/Sydney", "UTC"]),
    "locale": lambda r: r.choice(["en_US.UTF-8", "de_DE.UTF-8", "C.UTF-8", "ja_JP.UTF-8"]),
    "base64_text": lambda r: b64text([word(r) for _ in range(r.randint(2, 6))]),
    "package_spec": lambda r: f"@{word(r)}/{word(r)}@{r.randint(0, 20)}.{r.randint(0, 20)}.{r.randint(0, 20)}",
    "git_ref": lambda r: f"refs/heads/{r.choice(['feature', 'release', 'fix'])}/{word(r)}-{word(r)}",
    "class_name": lambda r: "".join(word(r).title() for _ in range(r.randint(3, 5))),
    "braced_uuid": lambda r: "{" + "-".join(rs("0123456789ABCDEF", k) for k in (8, 4, 4, 4, 12)) + "}",
    "image_digest": lambda r: f"ghcr.io/{word(r)}/{word(r)}@sha256:{rs(HEX, 64)}",
}


def dataset():
    with open(G.DATA / "dataset.jsonl") as f:
        return [json.loads(line) for line in f]


def build():
    known = {r["value"] for r in dataset()}  # nothing in F may appear anywhere in training or development
    rng = random.Random(SEED)
    G.rng = rng  # gen_data's generators draw from this
    real = [json.loads(line) for line in open(G.DATA / "real.jsonl")]
    held = [r for r in real if G.repo_split(r["repo"]) != "train"]
    keys = {"env": [r["key"] for r in held if r["where"] != "with"],
            "with": [r["key"] for r in held if r["where"] == "with"]}
    secretish = {w: [k for k in ks if G.SECRETISH.search(k)] for w, ks in keys.items()}
    id_keys = sorted({r["key"] for r in held if re.search(r"(^|[_-])ids?$", r["key"], re.I)})

    def sample_key(secret_share, credential=False):
        w = "with" if rng.random() < 0.3 else "env"
        pool = secretish[w] if rng.random() < secret_share and secretish[w] else keys[w]
        while True:
            k = rng.choice(pool)
            if not credential or not G.NONCRED_KEY.search(k):
                return k, ("with" if w == "with" else "env-step")

    def provider_key(provider):
        name = rng.choice(["API_KEY", "TOKEN", "SECRET", "KEY", "ACCESS_TOKEN", "CLIENT_SECRET", "PASSWORD"])
        if rng.random() < 0.3:
            return f"{provider}-{name}".lower().replace("_", "-"), "with"
        return f"{provider}_{name}".upper(), "env-step"

    out = []

    def add(part, kind, label, value, key, where):
        out.append(dict(part=part, kind=kind, label=label, key=key, value=value, where=where))

    for name, make in UNSEEN.items():
        for _ in range(32):
            add("unseen", name, 1, make(), *sample_key(0.6, credential=True))
    for name in NEW_PROVIDERS:
        for _ in range(20):
            value = rs(rng.choice([ALNUM, HEX, B64URL]), rng.choice([32, 40, 48]))
            add("unseen", "unprefixed:" + name, 1, value, *provider_key(name))

    held_out = set(json.load(open(G.DATA / "held_out_providers.json")))
    seen = [n for n in G.FORMATS if G.PROVIDER.get(n, "generic") not in held_out]
    for i in range(500):
        name = seen[i % len(seen)]
        add("seen", name, 1, G.FORMATS[name](), *sample_key(0.6, credential=True))

    look = 0
    while look < 3000:
        value = G.hardneg()
        if value in known:
            continue
        look += 1
        if re.fullmatch(r"(Iv1\.|Iv23li|Ov23li|client_)?[A-Za-z0-9]{14,20}|\d{5,10}", value) and rng.random() < 0.7:
            key, where = rng.choice(id_keys), "env-step"
        else:
            key, where = sample_key(0.4)
        add("look", "hardneg", 0, value, key, where)
    for name, make in LOOKALIKES.items():
        for _ in range(40):
            value = make(rng)
            if value not in known:
                add("look", name, 0, value, *sample_key(0.4))
    assert not any(r["value"] in known for r in out)
    return out


def check():
    """No unseen format may share a literal prefix with a format seen in training or development."""
    formats = {}
    for r in dataset():
        if r["label"] == 1:
            formats.setdefault(r["src"], []).append(r["value"])
    prefixes = {p for p in map(os.path.commonprefix, formats.values()) if len(p) >= 3}
    for name, make in UNSEEN.items():
        prefix = os.path.commonprefix([make() for _ in range(50)])
        clash = sorted(p for p in prefixes if p.startswith(prefix) or prefix.startswith(p))
        assert not clash, f"{name}: prefix {prefix!r} shares {clash} with a known format"
        assert not any(v.startswith(prefix) for vs in formats.values() for v in vs), f"{name}: {prefix!r} is known"


if __name__ == "__main__":
    rows = build()
    check()
    OUT.write_text("".join(json.dumps(r) + "\n" for r in rows))
    counts = {p: sum(r["part"] == p for r in rows) for p in ("unseen", "seen", "look")}
    print(counts, "sha256", hashlib.sha256(OUT.read_bytes()).hexdigest())
