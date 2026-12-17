"""Attack the detector, then defend it two ways, and apply the bars fixed in the design.

    cargo build --release --example secret_eval
    python3 ml/secrets/harden.py        -> ml/results/attack_defend.json

1. The attacker evolves disguises on secrets of training providers, against the detector as built.
2. Defence A: retrain the two voters with those disguises added (on secrets, and on non-secrets so that a wrapper
   alone is not evidence). Defence B: the plain unwrap rule, nothing retrained.
3. Both are judged by evolving again, from scratch, on providers held out from training, and on the false alarm
   conditions. Retrained weights are kept under ml/data/ (gitignored), not shipped by this script.
"""
import json
import pathlib
import random
import sys

import numpy as np
import torch  # before lightgbm, which matters on macOS

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import attacker
import judge
import train as network
from ensemble import fit_forest

REPO = pathlib.Path(__file__).resolve().parents[2]
WORK = REPO / "ml" / "data" / "secrets" / "hardened"
SEEDS = range(5)
ATTACK_SECRETS, HELD_OUT_SECRETS, AUGMENT = 150, 200, 3000


def built(records):
    """The detector compiled into the Rust binary."""
    return [judge.policy(s, s["ml"], judge.CONFIRM, judge.SURE) for s in judge.run_rust(records)]


def shipped(records):
    """The whole check as released: the voters, then whatever is wrapped inside a value."""
    return [s["flagged"] for s in judge.run_rust(records)]


def retrain(train_rows, stop_rows):
    """The voters' own recipes on a new training set. Returns records -> [flagged]."""
    y = np.array([r["label"] for r in train_rows])
    y_stop = np.array([r["label"] for r in stop_rows])
    x, x_stop = network.matrix(train_rows), network.matrix(stop_rows)
    w = np.array([3.0 if r["src"] == "real" else 1.0 for r in train_rows], dtype=np.float32)
    net = network.fit(x, y, x_stop, y_stop, seed=0, wtr=w)
    w2 = w.copy()
    w2[(y == 0) & (network.predict(net, x) >= 0.1)] *= 6.0
    net = network.fit(x, y, x_stop, y_stop, seed=1, wtr=w2)
    forest = fit_forest({"train": x}, {"train": y}, w, seed=0)
    WORK.mkdir(parents=True, exist_ok=True)
    torch.save(net.state_dict(), WORK / "network.pt")
    forest.booster_.save_model(str(WORK / "forest.txt"))

    def detect(records):
        x = network.matrix(records)
        z = judge.logit(network.predict(net, x)) + forest.predict(x.astype(np.float32), raw_score=True)
        return [judge.policy(s, p, judge.CONFIRM, judge.SURE)
                for s, p in zip(judge.run_rust(records), judge.sigmoid(z / 2))]

    return detect


def report(detector, rows, real):
    """The false alarm and accuracy conditions for one detector."""
    flag = {s: np.array(detector([r for r in rows if r["split"] == s])) for s in ("test", "test_unseen")}
    f1, precision, recall = judge.f1_of(flag["test"], [r["label"] for r in rows if r["split"] == "test"])
    return dict(f1=f1, precision=precision, recall=recall, unseen_provider_recall=float(flag["test_unseen"].mean()),
                real_held_out_flags=int(sum(detector(real))))


def strength(tried):
    """Mean miss rate of the 20 worst disguises a search found."""
    return float(np.mean([tried[g] for g in attacker.worst(tried)]))


def attack(detector, secrets):
    """Evolve from scratch once per seed."""
    return [attacker.evolve(detector, secrets, seed) for seed in SEEDS]


def main():
    rows, real = judge.load()
    rng = random.Random(0)
    positives = lambda split: [r for r in rows if r["split"] == split and r["label"] == 1 and len(r["value"]) <= 100]
    attack_set = rng.sample(positives("train"), ATTACK_SECRETS)
    held_out = rng.sample(positives("test_unseen"), HELD_OUT_SECRETS)
    plain = [1 - attacker.miss_rates(built, s, [()])[0] for s in (attack_set, held_out)]

    print("attacking the built detector", flush=True)
    runs = attack(built, attack_set)
    control = [attacker.random_search(built, attack_set, seed, len(runs[seed])) for seed in SEEDS]
    search = dict(evolved=[strength(t) for t in runs], random=[strength(t) for t in control])
    search["evolved_better_in"] = sum(a > b for a, b in zip(search["evolved"], search["random"]))

    found = {}
    for tried in runs:
        found.update(tried)
    genomes = attacker.worst(found, 30)
    scored = judge.run_rust([attacker.record(r, i, g) for g in genomes for i, r in enumerate(attack_set)])
    missed = [s for s in scored if not judge.policy(s, s["ml"], judge.CONFIRM, judge.SURE)]
    exact_share = sum(s["exact_skip"] for s in missed) / max(len(missed), 1)

    train_rows = [r for r in rows if r["split"] == "train"]
    short = lambda label: [r for r in train_rows if r["label"] == label and len(r["value"]) <= 100]
    add = [dict(r, **attacker.record(r, i, rng.choice(genomes)), src="disguised")
           for i, r in enumerate(rng.sample(short(1), AUGMENT))]
    add += [dict(r, value=attacker.disguise(r["value"], rng.choice(genomes)), src="disguised")
            for r in rng.sample(short(0), AUGMENT)]
    stop = [r for r in rows if r["split"] == "val" and not judge.calibration_half(r)]
    print("retraining", flush=True)
    hardened = retrain(train_rows + add, stop)

    detectors = dict(built=built, hardened=hardened, unwrap_rule=attacker.with_unwrap(built),
                     shipped=shipped)
    results = {}
    for name, detector in detectors.items():
        print("judging", name, flush=True)
        catch = [1 - strength(tried) for tried in attack(detector, held_out)]
        results[name] = dict(report(detector, rows, real), catch_rate=float(np.mean(catch)), catch_rate_per_seed=catch)
        print(name, json.dumps(results[name]), flush=True)

    base = json.loads((REPO / "ml" / "results" / "attack_defend_baseline.json").read_text())
    safe = lambda m: (m["unseen_provider_recall"] >= base["unseen_provider_recall"]
                      and m["real_held_out_flags"] <= base["real_held_out_flags"] and m["f1"] >= base["f1"] - 0.005)
    b, h, u = results["built"], results["hardened"], results["unwrap_rule"]
    hardened_ok = h["catch_rate"] >= b["catch_rate"] + 0.05 and safe(h)
    if hardened_ok and h["catch_rate"] >= u["catch_rate"] + 0.02:
        ships = "retrained"
    elif safe(u) and u["catch_rate"] > b["catch_rate"]:
        ships = "unwrap_rule"
    else:
        ships = "neither"
    out = dict(plain_catch_rate=dict(attack_set=plain[0], held_out=plain[1]), search=search,
               share_of_misses_from_exact_skips=exact_share,
               strongest_disguises=[dict(moves=list(g), miss_rate=found[g]) for g in genomes[:10]],
               detectors=results, ships=ships)
    (REPO / "ml" / "results" / "attack_defend.json").write_text(json.dumps(out, indent=1) + "\n")
    print("ships:", ships)


if __name__ == "__main__":
    main()
