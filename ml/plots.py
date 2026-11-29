"""Figures for the report: per-rule F1 by model, and numpy-vs-torch gradient-descent curves."""
import json
import sys
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np

path = sys.argv[1] if len(sys.argv) > 1 else "results/results.json"
res = json.load(open(path))
rules = [r for r in res["rules"] if res["models"]["MLP (no edges)"][r]["support"] >= 10]
fig, ax = plt.subplots(1, 2, figsize=(14, 4))
w = 0.8 / len(res["models"])
for i, (name, m) in enumerate(res["models"].items()):
    ax[0].bar(np.arange(len(rules)) + i * w, [m[r]["f1"] for r in rules], w, label=name)
ax[0].set_xticks(np.arange(len(rules)) + 0.4 - w / 2, rules, rotation=45)
ax[0].set_ylabel("test F1"); ax[0].set_title("Per-rule F1 on held-out repositories"); ax[0].legend(fontsize=7)
c = res["curves"]
ax[1].plot(c["numpy_gd"], label="numpy (hand backprop)")
ax[1].plot(c["torch_gd"], "--", label="PyTorch autograd")
ax[1].set_xlabel("epoch"); ax[1].set_ylabel("train loss"); ax[1].set_title("Gradient descent, same init"); ax[1].legend()
plt.tight_layout(); plt.savefig("results/results.png", dpi=130)
print("wrote results/results.png")
