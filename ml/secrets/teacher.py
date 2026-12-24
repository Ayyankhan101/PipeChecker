"""Fine-tune ModernBERT-base to answer "is this (key, value) a secret?". It never ships.

    python3 ml/secrets/teacher.py train --fold 0 [--lr 2e-5] [--epochs 2] [--seed 0]
        -> ml/data/secrets/teacher/<name>/ (weights); progress on stdout
    python3 ml/secrets/teacher.py predict <name> <file.jsonl>...
        -> <file>.<name>.npy next to each file: one logit per line

Two teachers are cross-fitted: each trains on half of the training values (`fold_of`), so a training value
is graded by a teacher that never saw it. The student never reads these numbers at run time.
"""
import argparse
import hashlib
import json
import math
import pathlib
import random
import time

import numpy as np
import torch
from sklearn.metrics import average_precision_score
from transformers import AutoModelForSequenceClassification, AutoTokenizer

REPO = pathlib.Path(__file__).resolve().parents[2]
DATA = REPO / "ml" / "data" / "secrets"
OUT = DATA / "teacher"
MODEL = "answerdotai/ModernBERT-base"  # Apache-2.0
MAX_CHARS = 128  # the cut the student's features use
WIDTHS = (64, 96, 160)  # few fixed shapes: MPS compiles and keeps one graph per shape
BATCH = {64: 8, 96: 8, 160: 4}
ACCUMULATE = 2
FOLD_REAL = 6000  # of the ~13,000 real training values in one fold
REAL_WEIGHT = 3.0  # the weight the student's recipe gives a real negative


def read(path):
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f]


def fold_of(value):
    return int(hashlib.md5(value.encode()).hexdigest(), 16) % 2


def encode(tokenizer, rows):
    ids = tokenizer([f"{r['where']} {r['key']}" for r in rows], [r["value"][:MAX_CHARS] for r in rows],
                    truncation=True, max_length=WIDTHS[-1])["input_ids"]
    return ids, [next(w for w in WIDTHS if len(x) <= w) for x in ids]


def batches(widths, rng=None):
    """(width, row numbers) pairs, one width per batch. Shuffled, at training batch sizes, when `rng` is given."""
    out = []
    for width in WIDTHS:
        rows = [i for i, w in enumerate(widths) if w == width]
        if rng:
            rng.shuffle(rows)
        size = BATCH[width] if rng else 32 if width < WIDTHS[-1] else 16
        out += [(width, rows[s:s + size]) for s in range(0, len(rows), size)]
    if rng:
        rng.shuffle(out)
    return out


def pad(tokenizer, ids, width, rows, device):
    b = tokenizer.pad({"input_ids": [ids[i] for i in rows]}, padding="max_length", max_length=width,
                      return_tensors="pt")
    return {k: v.to(device) for k, v in b.items()}


def logits(model, tokenizer, ids, widths, device):
    model.eval()
    out = np.zeros(len(ids), np.float32)
    with torch.no_grad():
        for width, rows in batches(widths):
            out[rows] = model(**pad(tokenizer, ids, width, rows, device)).logits[:, 0].float().cpu().numpy()
    return out


def dev_sets():
    """Validation positives, then validation negatives, then unseen-provider positives. All read before."""
    rows = read(DATA / "dataset.jsonl")
    rng = random.Random(1)
    val = [r for r in rows if r["split"] == "val"]
    positives = [r for r in val if r["label"] == 1]
    negatives = rng.sample([r for r in val if r["label"] == 0], 3000)
    unseen = rng.sample([r for r in rows if r["split"] == "test_unseen"], 2000)
    return positives + negatives + unseen, len(positives), len(negatives)


def train(args):
    device = "mps" if torch.backends.mps.is_available() else "cpu"
    torch.manual_seed(args.seed)
    rng = random.Random(args.seed)
    name = f"f{args.fold}-lr{args.lr:g}-e{args.epochs}-s{args.seed}"
    rows = [r for r in read(DATA / "dataset.jsonl") if r["split"] == "train" and fold_of(r["value"]) == args.fold]
    real = [r for r in rows if r["src"] == "real"]
    rows = [r for r in rows if r["src"] != "real"] + random.Random(args.seed).sample(real, FOLD_REAL)
    dev, n_pos, n_neg = dev_sets()
    tokenizer = AutoTokenizer.from_pretrained(MODEL, local_files_only=True)
    ids, widths = encode(tokenizer, rows)
    dev_ids, dev_widths = encode(tokenizer, dev)
    model = AutoModelForSequenceClassification.from_pretrained(MODEL, num_labels=1, local_files_only=True).to(device)
    model.gradient_checkpointing_enable()
    optimiser = torch.optim.AdamW(model.parameters(), lr=args.lr, weight_decay=0.01)
    steps = args.epochs * math.ceil(len(batches(widths, random.Random(0))) / ACCUMULATE)
    warmup = max(steps // 10, 1)
    schedule = torch.optim.lr_scheduler.LambdaLR(
        optimiser, lambda s: s / warmup if s < warmup else max(0.0, (steps - s) / max(steps - warmup, 1)))
    print(f"{name}: {len(rows)} training rows, {steps} optimiser steps", flush=True)
    best, started = -1.0, time.time()
    for epoch in range(args.epochs):
        order = batches(widths, rng)
        half = len(order) // 2
        total = 0.0
        model.train()
        optimiser.zero_grad()
        for step, (width, part) in enumerate(order, 1):
            y = torch.tensor([float(rows[i]["label"]) for i in part], device=device)
            w = torch.tensor([REAL_WEIGHT if rows[i]["src"] == "real" else 1.0 for i in part], device=device)
            z = model(**pad(tokenizer, ids, width, part, device)).logits[:, 0]
            loss = torch.nn.functional.binary_cross_entropy_with_logits(z, y, weight=w)
            (loss / ACCUMULATE).backward()
            total += float(loss.detach())
            if step % ACCUMULATE == 0 or step == len(order):
                optimiser.step()
                schedule.step()
                optimiser.zero_grad()
            if step % 200 == 0:
                print(f"  epoch {epoch + 1} step {step}/{len(order)} loss {total / step:.4f} "
                      f"{(time.time() - started) / 60:.0f} min", flush=True)
            if step in (half, len(order)):
                z = logits(model, tokenizer, dev_ids, dev_widths, device)
                model.train()
                seen = average_precision_score([1] * n_pos + [0] * n_neg, z[:n_pos + n_neg])
                unseen = average_precision_score([0] * n_neg + [1] * (len(dev) - n_pos - n_neg), z[n_pos:])
                score = (seen + unseen) / 2
                print(f"{name}: epoch {epoch + step / len(order):.1f} dev AP seen {seen:.4f} unseen {unseen:.4f}",
                      flush=True)
                if score > best:
                    best = score
                    model.save_pretrained(OUT / name)
    print(f"{name}: best dev score {best:.4f}, {(time.time() - started) / 60:.0f} min", flush=True)


def predict(args):
    device = "mps" if torch.backends.mps.is_available() else "cpu"
    tokenizer = AutoTokenizer.from_pretrained(MODEL, local_files_only=True)
    model = AutoModelForSequenceClassification.from_pretrained(OUT / args.name, local_files_only=True).to(device)
    for path in map(pathlib.Path, args.files):
        started = time.time()
        ids, widths = encode(tokenizer, read(path))
        np.save(path.with_suffix(f".{args.name}.npy"), logits(model, tokenizer, ids, widths, device))
        print(f"{path.name}: {len(ids)} rows in {(time.time() - started) / 60:.1f} min", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    t = sub.add_parser("train")
    t.add_argument("--fold", type=int, choices=(0, 1), required=True)
    t.add_argument("--lr", type=float, default=2e-5)
    t.add_argument("--epochs", type=int, default=2)
    t.add_argument("--seed", type=int, default=0)
    p = sub.add_parser("predict")
    p.add_argument("name")
    p.add_argument("files", nargs="+")
    args = parser.parse_args()
    {"train": train, "predict": predict}[args.command](args)
