"""Arm C: weight-space programming. Two hidden units of the shipped network are rewritten by hand so that a bare
UUID or hex value under a credential-named key scores higher. No optimiser and no gradient: every number below
was chosen by reading `features.py`. The forest is not touched.
Rules: docs/superpowers/plans/2026-12-26-secret-key-aware-labels.md

    python3 ml/secrets/wsp.py units                 # hidden units that are never active on any row
    python3 ml/secrets/wsp.py build                 # candidates2/C-s0/
    python3 ml/secrets/wsp.py val "note" --base DIR # one logged scoring of dataset v2's val split (at most 50)

How the two units read their inputs (see features.py):
  dense[6]  = 1 when the value is only hex characters and at least 16 long
  dense[7]  = 1 when the value is only letters, digits and `+/=_-`, and at least 16 long
  dense[12] = distinct characters / length (a UUID: 0.33 to 0.47; a random token of 36 characters: about 0.8)
  dense[13] = 1 when the value is at least 32 characters long
  key words are hashed into 256 buckets, each holding log(1 + count)
"""
import json
import math
import pathlib
import shutil
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import features as F  # noqa: E402
import keyaware as K  # noqa: E402
from fresh_test2 import ambiguous, credential_named  # noqa: E402

OUT = K.CANDIDATES / "C-s0"
LOG = K.RESULTS / "secret_wsp_log.json"
KEY = F.V_BUCKETS + F.S_BUCKETS
DENSE = F.N_SPARSE
ONE = math.log(2)  # what one word puts in its bucket

# Words that name a credential, and how much of the evidence each carries. `api`, `private` and `key` count half,
# so that `API_KEY` and `PRIVATE_KEY` reach a whole and `CACHE_KEY` does not. Left out because, on training rows,
# their bucket fired more often for another word than for them: `tokens` (shares a bucket with `artifact`),
# `passwd` (`images`), `pwd`, `apikey` (`core`), `secrets` (`ios`). `auth` was never in: it shares with `ai`.
CREDENTIAL_WORDS = {"token": 1, "password": 1, "pat": 1, "credential": 1, "credentials": 1, "secret": 1,
                    "api": 0.5, "private": 0.5, "key": 0.5}
# Words that say the key names something else. From `NONCRED_KEY` in gen_data.py, as whole words, keeping only
# those whose bucket is not shared with a word that is common in credential-named training keys (`message` shares
# its bucket with `gh`, as in `GH_TOKEN`; `regex` with `google`; `rev` with `bot`; `host` with `cli`).
OTHER_WORDS = ["name", "path", "id", "ids", "url", "ref", "sha", "version", "commit", "branch", "dir", "email", "tag",
               "label", "title", "author", "username", "pattern", "digest"]
EVIDENCE, VETO = 6.0, 12.0  # weight of one credential word; weight against one other word
# (unit, output weight). Units 26 and 27 are two of the 35 hidden units of the shipped network that are never active
# on any data row (`units` lists them), so rewriting them changes nothing else.
UNITS = {"hex": (26, 3.0), "uuid": (27, 8.0)}


def bucket(text):
    return KEY + F.fnv1a(text) % F.K_BUCKETS


def key_program(w):
    """Add the key evidence to an input-weight column: credential words push up, other words push down.

    The word `secret` shares its bucket with the `with:` context marker, so that bucket alone cannot mean
    "secret". The `env` marker's bucket is added too and one word's worth is taken off in the bias: under `env`
    the marker pays for it and `secret` counts, under `with` the marker in the shared bucket pays for it."""
    for word, share in CREDENTIAL_WORDS.items():
        w[bucket(f"k:{word}")] += EVIDENCE * share
    w[bucket("w:env")] += EVIDENCE
    taken = {bucket(f"k:{word}") for word in CREDENTIAL_WORDS} | {bucket("w:env"), bucket("w:with")}
    for word in OTHER_WORDS:
        if bucket(f"k:{word}") not in taken:  # a word that shares a bucket with a marker would veto every row
            w[bucket(f"k:{word}")] -= VETO
    return -EVIDENCE * ONE  # the bias share


def program(units):
    d = json.loads((K.SHIPPED / "secret_model.json").read_text())
    h = d["hidden"]
    w1 = np.array(d["w1"], dtype=np.float64).reshape(F.N_INPUT, h)
    b1, w2 = np.array(d["b1"], dtype=np.float64), np.array(d["w2"], dtype=np.float64)

    # hex: only hex characters, 32 or more of them, and one credential word's worth of key evidence
    u, out = units["hex"]
    col = np.zeros(F.N_INPUT)
    bias = key_program(col)
    col[DENSE + 6] += 20.0
    col[DENSE + 13] += 20.0
    w1[:, u], b1[u], w2[u] = col, bias - 40.0 - 0.5 * EVIDENCE * ONE, out
    # the context marker cancels the bias share; one credential word then gives 6*ln2 - 3*ln2 = 2.08, none -2.08

    # uuid: letters, digits and dashes only, 32 or more, not pure hex, few distinct characters, and the key evidence
    u, out = units["uuid"]
    col = np.zeros(F.N_INPUT)
    bias = key_program(col)
    col[DENSE + 13] += 20.0
    col[DENSE + 7] += 20.0
    col[DENSE + 6] -= 40.0
    col[DENSE + 12] -= 20.0
    col[DENSE + 0] -= 40.0  # dense[0] = log(1 + length) / 5, which is 0.7222 at 36 characters: longer values fall off
    w1[:, u], b1[u], w2[u] = col, bias - 34.0 + 40.0 * math.log(37) / 5.0, out
    # a UUID gives 40 - 20 * (0.33 to 0.47) = 30.6 to 33.3; with one credential word 34.7 to 37.5 against 34

    d.update(w1=[float(f"{x:.4f}") for x in w1.reshape(-1)], b1=[float(f"{x:.4f}") for x in b1],
             w2=[float(f"{x:.4f}") for x in w2])
    return d


def train_rows():
    return [r for r in K.read(K.DATA / "dataset_v2.jsonl") if r["split"] == "train"]


def units():
    """Hidden units of the shipped network that are never active on any row of both datasets and both exams."""
    from evaluate import Model
    net = Model(K.SHIPPED / "secret_model.json")
    rows = [r for name in ("dataset.jsonl", "dataset_v2.jsonl", "fresh_test.jsonl", "fresh_test2.jsonl") for r in K.read(K.DATA / name)]
    active = np.zeros(len(net.b1), dtype=np.int64)
    for r in rows:
        sparse, dense = F.featurize(r["key"], r["value"], r.get("where", "env-job"))
        hid = net.b1.copy()
        for i, w in sparse:
            hid += np.float32(w) * net.w1[i]
        hid += np.array(dense, dtype=np.float32) @ net.w1[F.N_SPARSE:]
        active += hid > 0
    idle = [int(u) for u in np.where(active == 0)[0]]
    print(f"{len(rows)} rows, {len(idle)} of {len(active)} hidden units never active: {idle}")


def build():
    assert all(u is not None for u, _ in UNITS.values()), "choose the units first (python3 ml/secrets/wsp.py units)"
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / "secret_model.json").write_text(json.dumps(program({k: v for k, v in UNITS.items()}), separators=(",", ":")))
    shutil.copy(K.SHIPPED / "secret_trees.json", OUT / "secret_trees.json")
    print("wrote", OUT)


def report(rows, flags):
    amb = [ambiguous(r["value"]) for r in rows]
    cred = [credential_named(r["key"]) for r in rows]
    pick = lambda keep: [f for f, k in zip(flags, keep) if k]  # noqa: E731
    pos = pick([r["label"] == 1 for r in rows])
    return dict(
        recall=sum(pos) / len(pos),
        ambiguous_secret_recall=float(np.mean(pick([a and r["label"] == 1 for a, r in zip(amb, rows)]))),
        ambiguous_plain_flagged=sum(pick([a and r["label"] == 0 for a, r in zip(amb, rows)])),
        other_generated_negatives_flagged=sum(pick([not a and r["label"] == 0 and r["src"] != "real" for a, r in zip(amb, rows)])),
        real_flagged=sum(pick([r["src"] == "real" for r in rows])),
        real_flagged_under_credential_keys=sum(pick([r["src"] == "real" and c for r, c in zip(rows, cred)])))


def val(note):
    log = json.loads(LOG.read_text()) if LOG.exists() else []
    assert len(log) < 50, "the plan allows 50 scorings of val"
    rows = [r for r in K.read(K.DATA / "dataset_v2.jsonl") if r["split"] == "val"]
    base = K.rust(K.base_binary(), rows)
    entry = dict(run=len(log) + 1, note=note, model_sha=K.sha(OUT / "secret_model.json")[:16],
                 candidate=report(rows, K.python_flags(OUT, rows, base, False)))
    if not log:
        entry["shipped"] = report(rows, K.python_flags(K.SHIPPED, rows, base, False))
    log.append(entry)
    LOG.write_text(json.dumps(log, indent=1) + "\n")
    print(json.dumps(entry, indent=1))


if __name__ == "__main__":
    command = sys.argv[1]
    if command == "units":
        units()
    elif command == "build":
        build()
    elif command == "val":
        val(sys.argv[2])
    else:
        sys.exit(__doc__)
