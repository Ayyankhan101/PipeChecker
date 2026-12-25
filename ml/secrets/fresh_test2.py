"""Fresh exam G for the key-aware label experiment. Frozen before dataset v2 or any candidate exists.
Rules: docs/superpowers/plans/2026-12-26-secret-key-aware-labels.md

Every value is random, built to a format; none is a real credential. The providers in `UNSEEN` are invented, so
their prefixes are in neither gen_data.py, the gitleaks samples nor the first exam (fresh_test.py).

    python3 ml/secrets/fresh_test2.py   ->  ml/data/secrets/fresh_test2.jsonl, and prints its SHA-256
"""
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
from fresh_test import LOOKALIKES as F_LOOKALIKES, word  # noqa: E402

SEED = 20261226
OUT = G.DATA / "fresh_test2.jsonl"
F_PATH = G.DATA / "fresh_test.jsonl"

LOW = string.ascii_lowercase + string.digits
UPPER = string.ascii_uppercase + string.digits
UPPER_HEX = "0123456789ABCDEF"
rs, digits, ALNUM, HEX, B64URL = G.rs, G.digits, G.ALNUM, G.HEX, G.B64URL

# The policy under test: for a value that is only a UUID or only 32+ hex characters, the key decides.
AMBIGUOUS = re.compile(r"\{?[0-9a-fA-F]{8}(-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}\}?|[0-9a-fA-F]{32,}")
HASH_KEY = re.compile(r"sha|commit|hash|digest|checksum|rev|fingerprint", re.I)


def ambiguous(value):
    return AMBIGUOUS.fullmatch(value) is not None


def credential_named(key):
    return G.SECRETISH.search(key) is not None and G.NONCRED_KEY.search(key) is None


# name -> generator, all with a prefix of an invented provider
UNSEEN = {
    "quillmesh": lambda: "qm_live_" + rs(ALNUM, 32),
    "nordlys": lambda: "nrd-" + rs(B64URL, 40),
    "tessera": lambda: "tsr1." + rs(ALNUM, 36),
    "halcyon": lambda: "hcy_sk_" + rs(HEX, 48),
    "brindle": lambda: "brn-pat-" + rs(ALNUM, 28),
    "oriel": lambda: "orl_" + rs(LOW, 40),
    "kestrelio": lambda: "kst." + rs(B64URL, 22) + "." + rs(B64URL, 32),
    "marrow": lambda: "mrw_prod_" + rs(ALNUM, 30),
    "lumenq": lambda: "lq-" + rs(UPPER, 26),
    "saffron": lambda: "sfn_" + rs(ALNUM, 8) + "_" + rs(ALNUM, 32),
    "vantaq": lambda: "vq1_" + rs(HEX, 56),
    "corbel": lambda: "cbl-key-" + rs(ALNUM, 36),
    "pylon8": lambda: "p8k_" + rs(B64URL, 45),
    "driftwood": lambda: "dwd_" + rs(LOW, 12) + "_" + rs(ALNUM, 24),
    "emberly": lambda: "emb-secret-" + rs(ALNUM, 32),
    "thistle": lambda: "thl_" + rs(ALNUM, 50),
    "junoq": lambda: "jq_tok_" + rs(HEX, 40),
    "wrenly": lambda: "wrn-" + rs(ALNUM, 24) + "-" + rs(ALNUM, 12),
    "fathom9": lambda: "f9_" + rs(UPPER, 32),
    "zephyrine": lambda: "zph_live_" + rs(B64URL, 38),
}
POLICY_PROVIDERS = sorted(UNSEEN)  # the same invented names, as key prefixes for bare UUID and hex secrets
CREDENTIAL_WORDS = ["API_KEY", "TOKEN", "SECRET", "ACCESS_TOKEN", "CLIENT_SECRET", "PASSWORD"]


def uuid(alphabet=HEX):
    return "-".join(rs(alphabet, k) for k in (8, 4, 4, 4, 12))


POLICY_SHAPES = [(200, uuid), (100, lambda: uuid(UPPER_HEX)), (100, lambda: rs(HEX, 32)), (100, lambda: rs(HEX, 40)),
                 (100, lambda: rs(HEX, 64))]

# non-secrets of kinds that neither gen_data.hardneg(), the first exam nor arm B produces
LOOK_NEW = {
    "mac_address": lambda r: ":".join(rs(r.choice([HEX, UPPER_HEX]), 2) for _ in range(6)),
    "ipv6": lambda r: "2001:db8:" + ":".join(rs(HEX, 4) for _ in range(6)),
    "email": lambda r: f"{word(r)}.{word(r)}@{word(r)}.example.com",
    "s3_uri": lambda r: f"s3://{word(r)}-{word(r)}-{digits(6)}/{word(r)}/{word(r)}.tar.gz",
    "gcp_project": lambda r: f"{word(r)}-{word(r)}-{digits(6)}",
    "azure_resource_id": lambda r: f"/subscriptions/{uuid()}/resourceGroups/{word(r)}-rg/providers/Microsoft.Web/sites/{word(r)}",
    "jira_key": lambda r: rs(string.ascii_uppercase, r.randint(2, 5)) + f"-{r.randint(1, 9999)}",
    "slack_channel": lambda r: "C" + rs(UPPER, 10),
    "android_package": lambda r: f"com.{word(r)}.{word(r)}.{word(r)}",
    "apple_team_id": lambda r: rs(UPPER, 10),
    "cidr": lambda r: f"10.{r.randint(0, 255)}.{r.randint(0, 255)}.0/{r.randint(16, 28)}",
    "mime_type": lambda r: f"application/vnd.{word(r)}.{word(r)}+json",
    "git_remote": lambda r: f"git@github.com:{word(r)}/{word(r)}-{word(r)}.git",
    "firebase_app_id": lambda r: f"1:{digits(12)}:web:{rs(HEX, 22)}",
    "stripe_price_id": lambda r: "price_1" + rs(ALNUM, 23),
}
assert not set(LOOK_NEW) & set(F_LOOKALIKES)


def rows_of(path):
    with open(path) as f:
        return [json.loads(line) for line in f]


def build():
    dataset, first = rows_of(G.DATA / "dataset.jsonl"), rows_of(F_PATH)
    known = {r["value"] for r in dataset} | {r["value"] for r in first}
    known_keys = {r["key"].lower() for r in dataset} | {r["key"].lower() for r in first}
    for name in POLICY_PROVIDERS:
        assert not any(name in k for k in known_keys), f"{name} is in a known key"
    rng = random.Random(SEED)
    G.rng = rng  # gen_data's generators draw from this
    real = rows_of(G.DATA / "real.jsonl")
    test = [r for r in real if G.repo_split(r["repo"]) == "test"]
    keys = {"env": [r["key"] for r in test if r["where"] != "with"],
            "with": [r["key"] for r in test if r["where"] == "with"]}
    secretish = {w: [k for k in ks if G.SECRETISH.search(k)] for w, ks in keys.items()}
    credential = sorted({(r["key"], "with" if r["where"] == "with" else "env-step") for r in test
                         if credential_named(r["key"])})
    plain = sorted({(r["key"], "with" if r["where"] == "with" else "env-step") for r in test
                    if not G.SECRETISH.search(r["key"]) and not HASH_KEY.search(r["key"])})
    id_keys = [k for k in plain if re.search(r"(^|[_-])ids?$", k[0], re.I)]
    assert len(credential) >= 30 and len(id_keys) >= 10, (len(credential), len(id_keys))

    def sample_key(secret_share, credential_only=False):
        w = "with" if rng.random() < 0.3 else "env"
        pool = secretish[w] if rng.random() < secret_share and secretish[w] else keys[w]
        while True:
            k = rng.choice(pool)
            if not credential_only or not G.NONCRED_KEY.search(k):
                return k, ("with" if w == "with" else "env-step")

    def provider_key(provider):
        name = rng.choice(CREDENTIAL_WORDS)
        if rng.random() < 0.3:
            return f"{provider}-{name}".lower().replace("_", "-"), "with"
        return f"{provider}_{name}".upper(), "env-step"

    out = []

    def add(part, kind, label, value, key, where):
        out.append(dict(part=part, kind=kind, label=label, key=key, value=value, where=where))

    for count, make in POLICY_SHAPES:
        for i in range(count):
            value = make()
            kind = ("uuid" if "-" in value else f"hex{len(value)}") + ("_upper" if value != value.lower() else "")
            key, where = provider_key(rng.choice(POLICY_PROVIDERS)) if i % 2 == 0 else rng.choice(credential)
            assert ambiguous(value) and credential_named(key), (key, kind)
            add("policy_secret", kind, 1, value, key, where)
            key, where = rng.choice(id_keys) if i % 2 == 0 else rng.choice(plain)
            value = make()
            assert not credential_named(key)
            add("policy_plain", kind, 0, value, key, where)

    for name, make in UNSEEN.items():
        for _ in range(30):
            add("unseen", name, 1, make(), *sample_key(0.6, credential_only=True))

    held_out = set(json.load(open(G.DATA / "held_out_providers.json")))
    seen = [n for n in G.FORMATS if G.PROVIDER.get(n, "generic") not in held_out and n not in ("heroku_uuid", "hex_key")]
    for i in range(500):
        name = seen[i % len(seen)]
        add("seen", name, 1, G.FORMATS[name](), *sample_key(0.6, credential_only=True))

    for name, make in LOOK_NEW.items():
        for _ in range(40):
            add("look_new", name, 0, make(rng), *sample_key(0.4))

    look = dropped = 0
    all_ids = sorted({r["key"] for r in test if re.search(r"(^|[_-])ids?$", r["key"], re.I)})
    while look < 2000:
        value = G.hardneg()
        if value in known:
            continue
        if re.fullmatch(r"(Iv1\.|Iv23li|Ov23li|client_)?[A-Za-z0-9]{14,20}|\d{5,10}", value) and rng.random() < 0.7:
            key, where = rng.choice(all_ids), "env-step"
        else:
            key, where = sample_key(0.4)
        if ambiguous(value) and G.SECRETISH.search(key):
            dropped += 1  # the policy does not call this a look-alike
            continue
        look += 1
        add("look_known", "hardneg", 0, value, key, where)
    assert not any(r["value"] in known for r in out)
    return out, dropped


def check():
    """No unseen format may share a literal prefix with a format seen in training, development or the first exam."""
    formats = {}
    for r in rows_of(G.DATA / "dataset.jsonl"):
        if r["label"] == 1:
            formats.setdefault(r["src"], []).append(r["value"])
    for r in rows_of(F_PATH):
        if r["label"] == 1:
            formats.setdefault("F:" + r["kind"], []).append(r["value"])
    prefixes = {p for p in map(os.path.commonprefix, formats.values()) if len(p) >= 3}
    for name, make in UNSEEN.items():
        prefix = os.path.commonprefix([make() for _ in range(50)])
        clash = sorted(p for p in prefixes if p.startswith(prefix) or prefix.startswith(p))
        assert not clash, f"{name}: prefix {prefix!r} shares {clash} with a known format"
        assert not any(v.startswith(prefix) for vs in formats.values() for v in vs), f"{name}: {prefix!r} is known"


if __name__ == "__main__":
    rows, dropped = build()
    check()
    OUT.write_text("".join(json.dumps(r) + "\n" for r in rows))
    parts = ("policy_secret", "policy_plain", "unseen", "seen", "look_new", "look_known")
    print({p: sum(r["part"] == p for r in rows) for p in parts}, "dropped from look_known:", dropped,
          "sha256", hashlib.sha256(OUT.read_bytes()).hexdigest())
