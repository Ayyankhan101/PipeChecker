"""Key-aware labels for bare UUID and hex secrets: dataset v2, the retrain arms, and the scoring of exam G.
Rules: docs/superpowers/plans/2026-12-26-secret-key-aware-labels.md

    python3 ml/secrets/keyaware.py data            # dataset_v2.jsonl (arm A) and dataset_v2b.jsonl (arm B)
    python3 ml/secrets/keyaware.py train A 0       # candidates2/A-s0/ (seed pair 0 to 4 of seeds.py)
    python3 ml/secrets/keyaware.py dev             # A against B on development data
    python3 ml/secrets/keyaware.py hashes          # SHA-256 of every candidate file
    python3 ml/secrets/keyaware.py exam name=dir.. # score G and the real values with prebuilt Rust tools
    python3 ml/secrets/keyaware.py spread A        # bars 1 to 4 for the extra seed pairs, scored in Python

Nothing here writes to src/ml. Candidates are written beside the shipped weights, never over them.
"""
import hashlib
import json
import pathlib
import random
import subprocess
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import features as F  # noqa: E402
import gen_data as G  # noqa: E402
from fresh_test2 import CREDENTIAL_WORDS, ambiguous, credential_named  # noqa: E402

REPO = G.REPO
DATA = G.DATA
OTHER = REPO / "ml" / "data" / "other"
CANDIDATES = DATA / "candidates2"
RESULTS = REPO / "ml" / "results"
SHIPPED = REPO / "src" / "ml"
SEEDS = [(0, 1), (100, 101), (200, 201), (300, 301), (400, 401)]  # seeds.py; (0, 1) is the shipped recipe's pair
CONFIRM, SURE = 0.2, 0.5
G_PARTS = ("policy_secret", "policy_plain", "unseen", "seen", "look_new", "look_known")


def read(path):
    with open(path) as f:
        return [json.loads(line) for line in f]


def write(path, rows):
    path.write_text("".join(json.dumps(r) + "\n" for r in rows))


def sha(path):
    return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()


def key_pools(real):
    keys = {"env": [r["key"] for r in real if r["where"] != "with"], "with": [r["key"] for r in real if r["where"] == "with"]}
    return keys, {w: [k for k in ks if credential_named(k)] for w, ks in keys.items()}, \
        {w: [k for k in ks if not G.SECRETISH.search(k)] for w, ks in keys.items()}


# ---- dataset v2 ----------------------------------------------------------------------------------------------
def rekey(rows, real):
    """Draw the key again for generated ambiguous rows, so that the key decides their label. Everything else stays."""
    rng = random.Random(13)
    _, credential, plain = key_pools(real)
    out, n = [], dict(secret_rekeyed=0, secret_upper=0, plain_rekeyed=0, ambiguous_secret=0, ambiguous_plain=0)
    for r in rows:
        r = dict(r)
        if r["src"] != "real" and ambiguous(r["value"]):
            w = "with" if r["where"] == "with" else "env"
            if r["label"] == 1:
                n["ambiguous_secret"] += 1
                if not credential_named(r["key"]):
                    provider = r.get("provider", "generic")
                    key = None
                    if provider != "generic" and rng.random() < 0.7:
                        name = rng.choice(CREDENTIAL_WORDS)
                        key, where = ((f"{provider}-{name}".lower().replace("_", "-"), "with") if rng.random() < 0.3
                                      else (f"{provider}_{name}".upper(), "env-step"))
                        if not credential_named(key):  # a provider such as `hashicorp` trips the non-credential list
                            key = None
                    if key is None:
                        key, where = rng.choice(credential[w]), r["where"]
                    r["key"], r["where"] = key, where
                    n["secret_rekeyed"] += 1
                if rng.random() < 0.25:
                    r["value"] = r["value"].upper()
                    n["secret_upper"] += 1
            else:
                n["ambiguous_plain"] += 1
                if G.SECRETISH.search(r["key"]):
                    r["key"] = rng.choice(plain[w])
                    n["plain_rekeyed"] += 1
        out.append(r)
    return out, n


def extras(real):
    """Arm B: look-alikes of the five kinds the first exam showed are flagged."""
    from fresh_test import LOOKALIKES
    rng = random.Random(17)
    G.rng = rng
    keys, _, plain = key_pools(real)
    secretish = {w: [k for k in ks if G.SECRETISH.search(k)] for w, ks in keys.items()}

    def sample_key(secret_share=0.4):
        w = "with" if rng.random() < 0.3 else "env"
        pool = secretish[w] if rng.random() < secret_share and secretish[w] else keys[w]
        return rng.choice(pool), ("with" if w == "with" else "env-step")

    def upper_uuid():
        value = "-".join(G.rs("0123456789ABCDEF", k) for k in (8, 4, 4, 4, 12))
        return "{" + value + "}" if rng.random() < 0.5 else value

    out = []
    for kind in ("publishable", "oauth_client", "analytics_id", "k8s_name", "upper_uuid"):
        for _ in range(240):
            if kind == "upper_uuid":
                w = "with" if rng.random() < 0.3 else "env"
                value, key, where = upper_uuid(), rng.choice(plain[w]), ("with" if w == "with" else "env-step")
            else:
                value = LOOKALIKES[kind](rng)
                key, where = sample_key()
            out.append(dict(key=key, value=value, where=where, label=0, src="hardneg2", kind=kind,
                            split=rng.choices(["train", "val", "test"], [70, 15, 15])[0]))
    return out


def data():
    rows, real = read(DATA / "dataset.jsonl"), read(DATA / "real.jsonl")
    forbidden = {r["value"] for r in read(DATA / "fresh_test2.jsonl")}
    v2, n = rekey(rows, real)
    more = extras(real)
    assert not any(r["value"] in forbidden for r in v2 + more), "an exam value is in the training data"
    assert len(v2) == len(rows) and all(a["label"] == b["label"] and a["split"] == b["split"] for a, b in zip(rows, v2))
    write(DATA / "dataset_v2.jsonl", v2)
    write(DATA / "dataset_v2b.jsonl", v2 + more)
    print(n, "| arm B adds", len(more), "| sha v2", sha(DATA / "dataset_v2.jsonl")[:16], "v2b", sha(DATA / "dataset_v2b.jsonl")[:16])


# ---- training ------------------------------------------------------------------------------------------------
def train(arm, index):
    import torch  # noqa: F401  (before lightgbm: the other order segfaults on macOS)
    from train import HIDDEN, fit, matrix, predict
    from ensemble import fit_forest
    from export_forest import flatten

    first, second = SEEDS[index]
    rows = read(DATA / ("dataset_v2b.jsonl" if arm == "B" else "dataset_v2.jsonl"))
    by = {s: [r for r in rows if r["split"] == s] for s in ("train", "val")}
    y = {s: np.array([r["label"] for r in by[s]]) for s in by}
    X = {s: matrix(by[s]) for s in by}
    w = np.array([3.0 if r["src"] == "real" else 1.0 for r in by["train"]], dtype=np.float32)
    net = fit(X["train"], y["train"], X["val"], y["val"], seed=first, wtr=w)
    hard = (y["train"] == 0) & (predict(net, X["train"]) >= 0.1)
    w2 = w.copy()
    w2[hard] *= 6.0
    net = fit(X["train"], y["train"], X["val"], y["val"], seed=second, wtr=w2)
    p_val = predict(net, X["val"])
    grid = np.linspace(0.05, 0.95, 91)
    f1s = [2 * ((p_val >= t) & (y["val"] == 1)).sum() / max((p_val >= t).sum() + y["val"].sum(), 1) for t in grid]
    sd = {k: v.detach().numpy() for k, v in net.state_dict().items()}
    model = dict(
        version=2, hidden=HIDDEN, confirm_threshold=CONFIRM, sure_threshold=SURE, n_sparse=F.N_SPARSE, n_dense=F.N_DENSE,
        threshold=float(grid[int(np.argmax(f1s))]),
        w1=[float(f"{x:.4f}") for x in sd["l1.weight"].T.reshape(-1)], b1=[float(f"{x:.4f}") for x in sd["l1.bias"]],
        w2=[float(f"{x:.4f}") for x in sd["l2.weight"].reshape(-1)], b2=float(f"{sd['l2.bias'][0]:.4f}"))
    forest = fit_forest(X, y, w, seed=first)
    dump = forest.booster_.dump_model()
    assert dump["objective"].startswith("binary") and dump["num_class"] == 1
    old = json.loads((SHIPPED / "secret_trees.json").read_text())
    trees = dict(version=1, n_features=F.N_INPUT, feature_version=1, threshold=old["threshold"], confirm_threshold=CONFIRM,
                 sure_threshold=SURE, trees=[flatten(t["tree_structure"]) for t in dump["tree_info"]],
                 unsure_low=old["unsure_low"], unsure_high=old["unsure_high"])  # the band is stale until conformal.py runs
    out = CANDIDATES / f"{arm}-s{first}"
    out.mkdir(parents=True, exist_ok=True)
    (out / "secret_model.json").write_text(json.dumps(model, separators=(",", ":")))
    (out / "secret_trees.json").write_text(json.dumps(trees, separators=(",", ":")))
    print(f"{arm}-s{first}: mined {int(hard.sum())} hard negatives; wrote {out}", flush=True)


# ---- scoring -------------------------------------------------------------------------------------------------
def rust(binary, rows):
    """The Rust check on (key, value, where) rows: heuristic, exact_skip, ml and flagged for each."""
    lines = "\n".join(json.dumps(dict(key=r["key"], value=r["value"], where=r["where"])) for r in rows) + "\n"
    out = subprocess.run([str(binary)], input=lines, capture_output=True, text=True, check=True).stdout.splitlines()
    return [json.loads(line) for line in out]


class Detector:
    """A candidate's two files, scored in Python (no looking inside wrapped values)."""

    def __init__(self, folder):
        from evaluate import Model
        from forest import Forest
        self.net, self.forest = Model(pathlib.Path(folder) / "secret_model.json"), Forest(pathlib.Path(folder) / "secret_trees.json")

    def score(self, r):
        from forest import logit, sigmoid
        sparse, dense = F.featurize(r["key"], r["value"], r["where"])
        return sigmoid((logit(self.net.score_features(sparse, dense)) + self.forest.z_features(sparse, dense, F.N_SPARSE)) / 2)


def python_flags(folder, rows, base, rule):
    """Flags of a candidate on `rows`; `base` holds the Rust check's key-name and exact-rule answers for them."""
    d = Detector(folder)
    out = []
    for r, b in zip(rows, base):
        if b["exact_skip"]:
            out.append(False)
            continue
        s = d.score(r)
        out.append((b["heuristic"] and s >= CONFIRM) or s >= SURE or (rule and ambiguous(r["value"]) and credential_named(r["key"])))
    return out


def exam_table(rows, flags):
    """Recall or flag counts per part of an exam, plus recall per unseen format."""
    out = {}
    for part in sorted({r["part"] for r in rows}):
        idx = [i for i, r in enumerate(rows) if r["part"] == part]
        hits = sum(bool(flags[i]) for i in idx)
        out[part] = dict(n=len(idx), flagged=hits, rate=hits / len(idx))
    formats = {}
    for i, r in enumerate(rows):
        if r["part"] == "unseen":
            formats.setdefault(r["kind"], []).append(bool(flags[i]))
    out["unseen_formats"] = {k: float(np.mean(v)) for k, v in sorted(formats.items())}
    return out


def base_binary():
    return pathlib.Path(sys.argv[sys.argv.index("--base") + 1]) / "secret_eval"


def dev():
    """A against B on development data (v2 val and the first exam), with the key rule on, scored in Python."""
    val = [r for r in read(DATA / "dataset_v2.jsonl") if r["split"] == "val"]
    first = read(DATA / "fresh_test.jsonl")
    base_val, base_first = rust(base_binary(), val), rust(base_binary(), first)
    out = {}
    for arm in ("A", "B"):
        folder = CANDIDATES / f"{arm}-s0"
        fv, ff = python_flags(folder, val, base_val, True), python_flags(folder, first, base_first, True)
        pos = [i for i, r in enumerate(val) if r["label"] == 1]
        new = [i for i, r in enumerate(first) if r["part"] == "look" and r["kind"] != "hardneg"]
        known = [i for i, r in enumerate(first) if r["part"] == "look" and r["kind"] == "hardneg"]
        out[arm] = dict(val_recall=sum(fv[i] for i in pos) / len(pos),
                        val_negatives_flagged=sum(fv[i] for i, r in enumerate(val) if r["label"] == 0),
                        first_exam_new_lookalikes_flagged=sum(ff[i] for i in new), first_exam_known_lookalikes_flagged=sum(ff[i] for i in known),
                        first_exam_secret_recall=float(np.mean([ff[i] for i, r in enumerate(first) if r["label"] == 1])))
        print(arm, out[arm], flush=True)
    fewer = out["A"]["first_exam_new_lookalikes_flagged"] - out["B"]["first_exam_new_lookalikes_flagged"]
    out["choice"] = "B" if fewer >= 50 and out["B"]["val_recall"] >= out["A"]["val_recall"] - 0.005 else "A"
    out["rule"] = "B if it flags at least 50 fewer of the first exam's new look-alike kinds and its val recall is within 0.005"
    (RESULTS / "secret_keyaware_dev.json").write_text(json.dumps(out, indent=1) + "\n")
    print("the retrain is arm", out["choice"])


def hashes():
    for folder in sorted(CANDIDATES.glob("*")):
        print(folder.name, sha(folder / "secret_model.json"), sha(folder / "secret_trees.json"))


def file_flags(binary):
    """Every flagged value in the GitLab and CircleCI files, as (provider, file, key, length, preview)."""
    found = {}
    for provider in ("gitlab", "circleci"):
        paths = sorted(str(p) for p in (OTHER / provider).glob("*") if p.is_file())
        for s in range(0, len(paths), 200):
            out = subprocess.run([str(binary), *paths[s:s + 200]], capture_output=True, text=True, check=True).stdout
            for line in out.splitlines():
                d = json.loads(line)
                for v in d.get("values", []):
                    if v["flagged"]:
                        k = (provider, pathlib.Path(d["file"]).name, v["key"], v["length"], v["preview"])
                        found[k] = dict(zip(("provider", "file", "key", "length", "preview"), k))
    return found


def exam():
    """Score G, the real GitHub values and the real files with each prebuilt tool folder given as name=dir."""
    from evaluate import mask
    tools = dict(a.split("=", 1) for a in sys.argv[2:] if "=" in a)
    g = read(DATA / "fresh_test2.jsonl")
    assert sha(DATA / "fresh_test2.jsonl") == "a673fcd8dd413b136d32f01cb9e43441d598134d91c2c2efb73a915ecd5b79ad"
    real = [r for r in read(DATA / "dataset.jsonl") if r["src"] == "real" and r["split"] in ("val", "test")]
    row_key = lambda x: tuple(x[k] for k in ("provider", "file", "key", "length", "preview"))  # noqa: E731
    place = lambda x: tuple(x[k] for k in ("provider", "file", "key", "length"))  # noqa: E731
    keep = {place(x) for x in json.load(open(OTHER / "f_real_must_keep.json"))}
    should = {row_key(x) for x in json.load(open(OTHER / "g_real_should_flag.json"))}
    labels = {row_key(x): x["credential"] for x in json.load(open(OTHER / "f_real_labels.json"))}
    out, review = {}, {}
    for name, folder in tools.items():
        folder = pathlib.Path(folder)
        flags = [s["flagged"] for s in rust(folder / "secret_eval", g)]
        real_hits = [r for r, s in zip(real, rust(folder / "secret_eval", real)) if s["flagged"]]
        files = file_flags(folder / "values_report")
        out[name] = dict(
            exam=exam_table(g, flags),
            real_github=dict(n=len(real), flagged=len(real_hits),
                             # `mask` leaves a value of 8 characters or fewer whole, so those show their length only
                             values=sorted([r["key"], mask(r["value"]) if len(r["value"]) > 8 else "…", len(r["value"])] for r in real_hits)),
            real_files=dict(flagged=len(files), must_keep_flagged=len(keep & {place(v) for v in files.values()}), must_keep=len(keep),
                            should_flag_flagged=len(should & set(files)), should_flag=len(should),
                            labelled_credential=sum(1 for k in files if labels.get(k) is True),
                            labelled_not_credential=sum(1 for k in files if labels.get(k) is False),
                            unlabelled=sum(1 for k in files if k not in labels)))
        for k, v in files.items():
            if k not in labels:
                review[k] = v
        e = out[name]["exam"]
        print(name, {p: (round(e[p]["rate"], 4) if p in ("policy_secret", "unseen", "seen") else e[p]["flagged"]) for p in G_PARTS},
              "| real GitHub", out[name]["real_github"]["flagged"], "| real files", out[name]["real_files"], flush=True)
    (RESULTS / "secret_keyaware.json").write_text(json.dumps(out, indent=1) + "\n")
    rows = list(review.values())
    random.Random(0).shuffle(rows)
    (OTHER / "g_real_review.json").write_text(json.dumps(rows, indent=1) + "\n")
    print(len(rows), "flagged values in the real files have no label yet (model names left out): ml/data/other/g_real_review.json")


def spread(arm):
    """Bars 1 to 4 for every seed pair of the retrain, in Python, with and without the key rule."""
    g = read(DATA / "fresh_test2.jsonl")
    base = rust(base_binary(), g)
    out = {}
    for first, _ in SEEDS:
        folder = CANDIDATES / f"{arm}-s{first}"
        out[f"s{first}"] = {("rule" if rule else "alone"): exam_table(g, python_flags(folder, g, base, rule)) for rule in (False, True)}
        e = out[f"s{first}"]
        print(f"s{first}", {k: {p: (round(e[k][p]["rate"], 4) if p in ("policy_secret", "unseen", "seen") else e[k][p]["flagged"]) for p in G_PARTS} for k in e}, flush=True)
    out["shipped_weights"] = {("rule" if rule else "alone"): exam_table(g, python_flags(SHIPPED, g, base, rule)) for rule in (False, True)}
    (RESULTS / "secret_keyaware_spread.json").write_text(json.dumps(out, indent=1) + "\n")


if __name__ == "__main__":
    command = sys.argv[1]
    if command == "data":
        data()
    elif command == "train":
        train(sys.argv[2], int(sys.argv[3]))
    elif command == "dev":
        dev()
    elif command == "hashes":
        hashes()
    elif command == "exam":
        exam()
    elif command == "spread":
        spread(sys.argv[2])
    else:
        sys.exit(__doc__)
