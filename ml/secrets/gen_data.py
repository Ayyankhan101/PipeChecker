"""Build the secret-detector dataset.

Negatives (label 0)
  real      every (key, value) pair from the scraped real workflows, split by repository
  hardneg   generated look-alikes that are NOT secrets: commit SHAs, digests, UUIDs, versions, URLs, paths,
            placeholders, default test passwords, booleans, numbers, timestamps, image references
Positives (label 1)
  generated from the public layouts of ~30 credential formats (GitHub, AWS, Slack, Stripe, Google, JWT, ...).
  They are fake values built by construction, not leaked credentials. Each is placed under a KEY SAMPLED FROM THE
  REAL KEY DISTRIBUTION (60 % secret-sounding keys), so the key alone cannot reveal the label.

Six whole formats are held out for the `test_unseen` split to measure generalisation to formats the model never saw.
Labelling policy: positive = looks like a real credential (token format, random high-entropy string, URL with an
embedded password, private key). Negative = a reference (`${{ ... }}`), placeholder, well-known default test
password, hash/digest/version/URL/path, or any ordinary configuration value.

    python3 ml/secrets/gen_data.py   ->  ml/data/secrets/dataset.jsonl
"""
import hashlib
import json
import pathlib
import random
import re
import string
from collections import Counter

REPO = pathlib.Path(__file__).resolve().parents[2]
DATA = REPO / "ml" / "data" / "secrets"
rng = random.Random(7)

ALNUM = string.ascii_letters + string.digits
HEX = "0123456789abcdef"
B64 = ALNUM + "+/"
B64URL = ALNUM + "-_"
SYMBOLS = "!@#$%^&*()-_=+[]{}:,.?"


def rs(alpha, n):
    return "".join(rng.choice(alpha) for _ in range(n))


def digits(n):
    return rs(string.digits, n)


# ---- positive formats: name -> generator --------------------------------------------------------------
FORMATS = {
    "github_pat": lambda: "ghp_" + rs(ALNUM, 36),
    "github_fine": lambda: "github_pat_" + rs(ALNUM + "_", 82),
    "github_app": lambda: rng.choice(["gho_", "ghu_", "ghs_", "ghr_"]) + rs(ALNUM, 36),
    "aws_access": lambda: rng.choice(["AKIA", "ASIA", "AIDA"]) + rs(string.ascii_uppercase + string.digits, 16),
    "aws_secret": lambda: rs(B64, 40),
    "slack_bot": lambda: f"xoxb-{digits(11)}-{digits(12)}-{rs(ALNUM, 24)}",
    "slack_webhook": lambda: f"https://hooks.slack.com/services/T{rs(string.ascii_uppercase + string.digits, 8)}/B{rs(string.ascii_uppercase + string.digits, 10)}/{rs(ALNUM, 24)}",
    "stripe": lambda: rng.choice(["sk_live_", "rk_live_", "sk_test_"]) + rs(ALNUM, rng.choice([24, 99])),
    "google_api": lambda: "AIza" + rs(B64URL, 35),
    "sendgrid": lambda: f"SG.{rs(B64URL, 22)}.{rs(B64URL, 43)}",
    "twilio": lambda: "SK" + rs(HEX, 32),
    "npm": lambda: "npm_" + rs(ALNUM, 36),
    "pypi": lambda: "pypi-AgEIcHlwaS5vcmc" + rs(B64URL, rng.randint(60, 120)),
    "jwt": lambda: f"eyJ{rs(B64URL, 34)}.eyJ{rs(B64URL, rng.randint(40, 120))}.{rs(B64URL, 43)}",
    "pem": lambda: "-----BEGIN " + rng.choice(["RSA ", "EC ", "OPENSSH ", ""]) + "PRIVATE KEY-----\n" + rs(B64, 64),
    "discord_bot": lambda: rng.choice("MN") + rs(ALNUM, 23) + "." + rs(B64URL, 6) + "." + rs(B64URL, 27),
    "heroku_uuid": lambda: "-".join(rs(HEX, k) for k in (8, 4, 4, 4, 12)),
    "mailgun": lambda: "key-" + rs(HEX, 32),
    "digitalocean": lambda: "dop_v1_" + rs(HEX, 64),
    "gitlab_pat": lambda: "glpat-" + rs(B64URL, 20),
    "docker_pat": lambda: "dckr_pat_" + rs(B64URL, 27),
    "hex_key": lambda: rs(HEX, rng.choice([32, 40, 48, 64])),
    "base64_key": lambda: rs(B64, rng.choice([32, 44, 64])) + rng.choice(["", "=", "=="]),
    "password_mixed": lambda: rs(ALNUM + SYMBOLS, rng.randint(10, 24)),
    "password_word": lambda: rng.choice(["Summer", "Winter", "Admin", "Welcome", "Dragon", "Monkey"]) + digits(rng.randint(2, 4)) + rng.choice("!@#$"),
    "db_url": lambda: f"{rng.choice(['postgres', 'mysql', 'mongodb+srv', 'redis'])}://{rs(string.ascii_lowercase, 6)}:{rs(ALNUM, 14)}@{rs(string.ascii_lowercase, 8)}.example.com:{rng.choice([5432, 3306, 27017, 6379])}/{rs(string.ascii_lowercase, 6)}",
    "basic_auth": lambda: "Basic " + rs(B64, 24) + "==",
    "bearer": lambda: "Bearer " + rs(B64URL, rng.randint(30, 60)),
    "azure_sas": lambda: f"sv=2022-11-02&ss=b&srt=sco&sp=rwdlac&se=2027-01-01T00:00:00Z&sig={rs(B64, 43)}%3D",
    "openai": lambda: "sk-" + rs(ALNUM, 48),
    "anthropic": lambda: "sk-ant-api03-" + rs(B64URL, 93),
    "huggingface": lambda: "hf_" + rs(string.ascii_letters, 34),
    "sentry_dsn": lambda: f"https://{rs(HEX, 32)}@o{digits(6)}.ingest.sentry.io/{digits(7)}",
}
UNSEEN = {"slack_webhook", "digitalocean", "mailgun", "azure_sas", "discord_bot", "docker_pat"}

# ---- hard negatives: values that look credential-like but are not --------------------------------------
PLACEHOLDERS = ["changeme", "your-token-here", "xxxxxxxxxxxxxxxx", "<TOKEN>", "REPLACE_ME", "dummy", "example",
                "none", "null", "TODO", "{{ token }}", "<your-api-key>", "***", "redacted", "test", "sample",
                "your_password_here", "INSERT_KEY_HERE", "xxxx-xxxx-xxxx"]
DEFAULT_PASSWORDS = ["postgres", "password", "root", "admin", "test", "mysql", "guest", "letmein", "secret",
                     "pass", "123456", "changeme", "testpass", "ci", "devpassword"]


def hardneg():
    kind = rng.choice(["sha1", "sha256", "uuid", "version", "url", "path", "placeholder", "default_pw", "bool",
                       "number", "timestamp", "image", "digest", "short_word", "csv", "integrity", "expr", "json_list", "jvm_opts", "regex", "size",
                       "author", "refname", "sentence", "flags"])
    if kind == "sha1":
        return rs(HEX, 40)
    if kind == "sha256":
        return rs(HEX, 64)
    if kind == "uuid":
        return "-".join(rs(HEX, k) for k in (8, 4, 4, 4, 12))
    if kind == "version":
        return rng.choice(["v", ""]) + ".".join(str(rng.randint(0, 30)) for _ in range(rng.randint(2, 3))) + rng.choice(["", "-beta.1", "-rc2", "+build5"])
    if kind == "url":
        return "https://" + rs(string.ascii_lowercase, 8) + rng.choice([".com", ".io", ".org"]) + "/" + rs(string.ascii_lowercase, 6) + "/" + rs(string.ascii_lowercase, 5)
    if kind == "path":
        return rng.choice(["./", "/usr/local/", "~/.cache/", "dist/", "src/"]) + rs(string.ascii_lowercase, 6) + "/" + rs(string.ascii_lowercase, 5) + rng.choice([".json", ".yml", "", "/"])
    if kind == "placeholder":
        return rng.choice(PLACEHOLDERS)
    if kind == "default_pw":
        return rng.choice(DEFAULT_PASSWORDS)
    if kind == "bool":
        return rng.choice(["true", "false", "True", "False", "yes", "no", "1", "0"])
    if kind == "number":
        return str(rng.randint(0, 99999))
    if kind == "timestamp":
        return f"20{rng.randint(20, 27)}-{rng.randint(1, 12):02d}-{rng.randint(1, 28):02d}T{rng.randint(0, 23):02d}:{rng.randint(0, 59):02d}:00Z"
    if kind == "image":
        return f"ghcr.io/{rs(string.ascii_lowercase, 6)}/{rs(string.ascii_lowercase, 8)}:{rng.choice(['latest', '1.2.3', 'main'])}"
    if kind == "digest":
        return "sha256:" + rs(HEX, 64)
    if kind == "short_word":
        return rs(string.ascii_lowercase, rng.randint(3, 10))
    if kind == "csv":
        return ",".join(rs(string.ascii_lowercase, 5) for _ in range(rng.randint(2, 4)))
    if kind == "integrity":
        return "sha512-" + rs(B64, 86) + "=="
    if kind == "json_list":
        return "[" + ",".join('"' + rs(string.ascii_uppercase + "_", rng.randint(8, 24)) + '"' for _ in range(rng.randint(2, 8))) + "]"
    if kind == "jvm_opts":
        return " ".join(rng.choice(["-Xmx2g", "-Xms512m", "-XX:+UseG1GC", "-Dfile.encoding=UTF-8", "-XX:MaxMetaspaceSize=256m", "--add-opens=java.base/java.lang=ALL-UNNAMED"]) for _ in range(rng.randint(1, 4)))
    if kind == "regex":
        return rng.choice(["^", "", "_"]) + rng.choice(["Win", "linux", "mac", "src/.*"]) + rng.choice([r"\.(zip|tar\.gz)$", r"-\d+\.\d+$", ".*$"])
    if kind == "size":
        return str(rng.randint(1, 64)) + rng.choice(["GiB", "MiB", "GB", "MB", "s", "m", "h", "ms", "m0s"])
    if kind == "author":
        return rng.choice(["github-actions[bot]", "dependabot[bot]", "CI Bot", "Release Team"]) + rng.choice(["", " <noreply@github.com>", " <" + rs(string.ascii_lowercase, 6) + "@users.noreply.github.com>"])
    if kind == "refname":
        return rng.choice(["feature/", "release/", "fix-", "chore/", ""]) + rs(string.ascii_lowercase, 5) + "-" + rs(string.ascii_lowercase, 6)
    if kind == "sentence":
        return " ".join(rs(string.ascii_lowercase, rng.randint(2, 9)) for _ in range(rng.randint(3, 9)))
    if kind == "flags":
        return " ".join("--" + rs(string.ascii_lowercase, rng.randint(3, 9)) + rng.choice(["", "=" + rs(string.ascii_lowercase, 4)]) for _ in range(rng.randint(1, 4)))
    return "${{ " + rng.choice(["github.token", "github.sha", "steps.x.outputs.token", "env.TOKEN", "inputs.password", "vars.KEY", "needs.a.outputs.t"]) + " }}"


NONCRED_KEY = re.compile(r"sha|commit|hash|digest|checksum|\bref\b|_ref|rev|tree|version|name|path|dir|url|uri|host|branch|tag|label|id$|_id|-id|flags|opts|options|regex|pattern|limit|memory|size|timeout|email|author|description|title|message|username|login|user$", re.I)
SECRETISH = re.compile(r"token|secret|password|passwd|api[_-]?key|private[_-]?key|credential|auth|apikey|pat\b", re.I)


def repo_split(repo):
    h = int(hashlib.md5(f"secrets:{repo}".encode()).hexdigest(), 16) % 100
    return "train" if h < 70 else ("val" if h < 85 else "test")


def main():
    real = [json.loads(l) for l in open(DATA / "real.jsonl")]
    keys = {"env": [r["key"] for r in real if r["where"] != "with"], "with": [r["key"] for r in real if r["where"] == "with"]}
    secretish = {w: [k for k in ks if SECRETISH.search(k)] for w, ks in keys.items()}
    out = []
    for r in real:
        out.append(dict(key=r["key"], value=r["value"], where=r["where"], label=0, src="real", split=repo_split(r["repo"])))

    def sample_key(secret_share, credential=False):
        w = "with" if rng.random() < 0.3 else "env"
        pool = secretish[w] if rng.random() < secret_share and secretish[w] else keys[w]
        while True:
            k = rng.choice(pool)
            if not credential or not NONCRED_KEY.search(k):
                return k, ("with" if w == "with" else "env-step")

    def split_for_index():
        return rng.choices(["train", "val", "test"], [70, 15, 15])[0]

    for _ in range(24000):  # hard negatives, 40 % under secret-sounding keys
        k, w = sample_key(0.4)
        out.append(dict(key=k, value=hardneg(), where=w, label=0, src="hardneg", split=split_for_index()))
    for name, gen in FORMATS.items():
        for _ in range(500):
            k, w = sample_key(0.6, credential=True)
            split = "test_unseen" if name in UNSEEN else split_for_index()
            out.append(dict(key=k, value=gen(), where=w, label=1, src=name, split=split))
    rng.shuffle(out)
    with open(DATA / "dataset.jsonl", "w") as f:
        for r in out:
            f.write(json.dumps(r) + "\n")
    c = Counter((r["split"], r["label"]) for r in out)
    print(dict(sorted(c.items())))


if __name__ == "__main__":
    main()
