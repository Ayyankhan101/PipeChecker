"""CodeBERT fine-tuned on the cause labels; it never ships. python3 -I ml/why/teacher.py [epochs]

Writes each seed's probabilities for every excerpt to ml/data/why/teacher.npz.
"""
import os
import sys

import numpy as np
import torch
from transformers import AutoModelForSequenceClassification, AutoTokenizer

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from batches import excerpt as labelling_excerpt  # noqa: E402
from data import ROOT  # noqa: E402
from keywords import KINDS  # noqa: E402
from train_small import TEACHER, classes, examples, macro_f1  # noqa: E402

MODEL = os.path.join(ROOT, "codebert")
BATCH = 8


def main(epochs):
    device = "mps" if torch.backends.mps.is_available() else "cpu"
    ex = examples()
    tokenizer = AutoTokenizer.from_pretrained(MODEL, local_files_only=True, truncation_side="left")
    test = [r for r in ex if r["split"] == "test"]
    # The labelling excerpts of the test logs are scored too, to show what picking the lines costs.
    texts = [r["excerpt"] for r in ex] + [labelling_excerpt(r) for r in test]
    ids = tokenizer(texts, truncation=True, max_length=512)["input_ids"]
    train = [i for i, r in enumerate(ex) if r["split"] == "train"]
    val = [i for i, r in enumerate(ex) if r["split"] == "val"]
    y = {i: KINDS.index(ex[i]["kind"]) for i in train}
    counts = np.bincount(list(y.values()), minlength=len(KINDS))
    weight = torch.tensor(counts.sum() / (len(KINDS) * np.maximum(counts, 1)), dtype=torch.float32, device=device)

    def pad(rows):
        batch = tokenizer.pad({"input_ids": [ids[i] for i in rows]}, return_tensors="pt")
        return {k: v.to(device) for k, v in batch.items()}

    def predict(model, rows):
        model.eval()
        order = sorted(range(len(rows)), key=lambda n: len(ids[rows[n]]))
        out = np.zeros((len(rows), len(KINDS)), np.float32)
        with torch.no_grad():
            for s in range(0, len(order), 16):
                part = order[s:s + 16]
                z = model(**pad([rows[n] for n in part])).logits
                out[part] = torch.softmax(z, 1).cpu().numpy()
        return out

    probs, scores = [], []
    for seed in range(3):
        torch.manual_seed(seed)
        model = AutoModelForSequenceClassification.from_pretrained(
            MODEL, num_labels=len(KINDS), local_files_only=True).to(device)
        optimiser = torch.optim.AdamW(model.parameters(), lr=2e-5, weight_decay=0.01)
        best = None
        for epoch in range(epochs):
            model.train()
            for part in torch.randperm(len(train)).split(BATCH):
                rows = [train[n] for n in part.tolist()]
                z = model(**pad(rows)).logits
                loss = torch.nn.functional.cross_entropy(
                    z, torch.tensor([y[i] for i in rows], device=device), weight=weight)
                optimiser.zero_grad()
                loss.backward()
                optimiser.step()
            score = macro_f1(classes([ex[i] for i in val]), predict(model, val))
            print(f"seed {seed} epoch {epoch + 1}: validation macro-F1 {score:.3f}", flush=True)
            if best is None or score > best[0]:
                best = score, {k: v.cpu().clone() for k, v in model.state_dict().items()}
        model.load_state_dict(best[1])
        probs.append(predict(model, list(range(len(texts)))))
        scores.append(best[0])
    probs = np.stack(probs)
    np.savez(TEACHER, ids=np.array([r["id"] for r in ex]), probs=probs[:, :len(ex)],
             labelling_ids=np.array([r["id"] for r in test]), labelling_probs=probs[:, len(ex):])
    print("teacher: best validation macro-F1 per seed " + " ".join(f"{s:.3f}" for s in scores))


if __name__ == "__main__":
    main(int(sys.argv[1]) if sys.argv[1:] else 6)
