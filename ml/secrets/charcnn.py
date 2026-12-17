"""A third voter that did not ship: a small convolution network over the raw characters of the key and the value.

It missed the bar fixed beforehand (one of five seeds found fewer secrets of never-seen providers than the shipped
detector), so nothing in the binary uses it. See ml/results/char_model.json.

    cargo build --release --example secret_eval
    python3 ml/secrets/charcnn.py       -> ml/results/char_model.json (weights under ml/data/, gitignored)

The other two models see hashed pieces of 2 to 4 characters; this one learns its own patterns from the characters, so
it can generalise to token shapes the hashes never met. Five seeds are trained; seed 0 is exported, whatever its rank.
The three votes are the plain mean of the logits, with the policy thresholds (0.2 / 0.5) unchanged, so nothing is
tuned on the data it is judged on. Training stops on half of the validation split; the other half is left for
conformal calibration. Seed 0 is judged from its exported (rounded) weights.
"""
import json
import pathlib
import sys

import numpy as np
import torch
from sklearn.metrics import average_precision_score

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import judge

REPO = pathlib.Path(__file__).resolve().parents[2]
OUT = REPO / "ml" / "data" / "secrets" / "secret_chars.json"
DEVICE = "mps" if torch.backends.mps.is_available() else "cpu"  # about 8x faster here; weights are committed
VALUE_LEN, KEY_LEN = 128, 64
VOCAB = 97  # 0 padding, 1..95 printable ASCII, 96 everything else
EMB, VALUE_WIDTHS, VALUE_CHANNELS, KEY_WIDTH, KEY_CHANNELS, HIDDEN = 16, (3, 4, 5), 32, 3, 24, 48


def ids(text, length):
    out = [ord(c) - 31 if " " <= c <= "~" else VOCAB - 1 for c in text[:length]]
    return out + [0] * (length - len(out))


def encode(rows):
    value = np.array([ids(r["value"], VALUE_LEN) for r in rows], dtype=np.int64)
    key = np.array([ids(r["key"], KEY_LEN) for r in rows], dtype=np.int64)
    flag = np.array([r["where"] == "with" for r in rows], dtype=np.float32)
    return value, key, flag


class Net(torch.nn.Module):
    def __init__(self):
        super().__init__()
        self.emb = torch.nn.Embedding(VOCAB, EMB, padding_idx=0)
        self.value = torch.nn.ModuleList(torch.nn.Conv1d(EMB, VALUE_CHANNELS, w) for w in VALUE_WIDTHS)
        self.key = torch.nn.Conv1d(EMB, KEY_CHANNELS, KEY_WIDTH)
        self.hidden = torch.nn.Linear(len(VALUE_WIDTHS) * VALUE_CHANNELS + KEY_CHANNELS + 1, HIDDEN)
        self.out = torch.nn.Linear(HIDDEN, 1)
        self.drop = torch.nn.Dropout(0.2)

    def pool(self, conv, text):
        """Largest ReLU response over the windows that start inside the text; zero for an empty text."""
        width = conv.kernel_size[0]
        x = torch.nn.functional.pad(self.emb(text).transpose(1, 2), (0, width - 1))
        return (torch.relu(conv(x)) * (text != 0).unsqueeze(1)).amax(2)

    def forward(self, value, key, flag):
        x = torch.cat([self.pool(c, value) for c in self.value] + [self.pool(self.key, key), flag[:, None]], 1)
        return self.out(self.drop(torch.relu(self.hidden(x))))[:, 0]


def logits(net, data):
    net.eval()
    with torch.no_grad():
        return torch.cat([net(*(torch.from_numpy(a[i:i + 2048]).to(DEVICE) for a in data))
                          for i in range(0, len(data[0]), 2048)]).cpu().numpy()


def fit(train, y, weight, stop, y_stop, seed, epochs=14):
    torch.manual_seed(seed)
    net = Net().to(DEVICE)
    opt = torch.optim.AdamW(net.parameters(), lr=3e-3, weight_decay=1e-4)
    loss = torch.nn.BCEWithLogitsLoss(reduction="none")
    tensors = [torch.from_numpy(a).to(DEVICE) for a in train]
    y, weight = torch.from_numpy(y.astype(np.float32)).to(DEVICE), torch.from_numpy(weight).to(DEVICE)
    best, state = -1.0, None
    for epoch in range(epochs):
        net.train()
        order = torch.from_numpy(np.random.default_rng(seed * 1000 + epoch).permutation(len(y))).to(DEVICE)
        for i in range(0, len(y), 256):
            pick = order[i:i + 256]
            opt.zero_grad()
            (loss(net(*(t[pick] for t in tensors)), y[pick]) * weight[pick]).mean().backward()
            opt.step()
        ap = average_precision_score(y_stop, logits(net, stop))
        if ap > best:
            best, state = ap, {k: v.clone() for k, v in net.state_dict().items()}
    net.load_state_dict(state)
    return net


def train_one(train_rows, stop_rows, seed):
    """Two passes, as for the first network: negatives the first pass scores at 0.1 or more then count six times."""
    train, stop = encode(train_rows), encode(stop_rows)
    y = np.array([r["label"] for r in train_rows])
    y_stop = np.array([r["label"] for r in stop_rows])
    weight = np.array([3.0 if r["src"] == "real" else 1.0 for r in train_rows], dtype=np.float32)
    net = fit(train, y, weight.copy(), stop, y_stop, seed)
    hard = (y == 0) & (judge.sigmoid(logits(net, train)) >= 0.1)
    weight[hard] *= 6.0
    return fit(train, y, weight, stop, y_stop, seed + 100)


def export(net):
    net = net.cpu()
    r = lambda t: [round(float(x), 4) for x in t.detach().numpy().reshape(-1)]
    conv = lambda c: dict(width=c.kernel_size[0], channels=c.out_channels,
                          w=r(c.weight.permute(0, 2, 1)), b=r(c.bias))  # per channel: width rows of EMB
    return dict(version=1, vocab=VOCAB, emb=EMB, table=r(net.emb.weight), value=[conv(c) for c in net.value],
                key=conv(net.key), hidden=HIDDEN, w1=r(net.hidden.weight), b1=r(net.hidden.bias),
                w2=r(net.out.weight), b2=round(float(net.out.bias[0]), 4))


class Exported:
    """The network as written to disk, evaluated with numpy."""

    def __init__(self, d):
        a = lambda x: np.array(x, dtype=np.float32)
        self.table = a(d["table"]).reshape(d["vocab"], d["emb"])
        conv = lambda c: (c["width"], a(c["w"]).reshape(c["channels"], c["width"] * d["emb"]), a(c["b"]))
        self.value, self.key = [conv(c) for c in d["value"]], conv(d["key"])
        self.w1, self.b1 = a(d["w1"]).reshape(d["hidden"], -1), a(d["b1"])
        self.w2, self.b2 = a(d["w2"]), np.float32(d["b2"])

    def pool(self, conv, text):
        width, w, b = conv
        if not text:
            return np.zeros(len(b), dtype=np.float32)
        rows = np.concatenate([self.table[text], np.zeros((width - 1, self.table.shape[1]), dtype=np.float32)])
        windows = np.stack([rows[i:i + width].reshape(-1) for i in range(len(text))])
        return np.maximum(windows @ w.T + b, 0).max(0)

    def logit(self, key, value, where):
        v = [i for i in ids(value, VALUE_LEN) if i]
        k = [i for i in ids(key, KEY_LEN) if i]
        x = np.concatenate([self.pool(c, v) for c in self.value] + [self.pool(self.key, k), [float(where == "with")]])
        return float(np.maximum(self.w1 @ x.astype(np.float32) + self.b1, 0) @ self.w2 + self.b2)


def three_votes(rows, char_logits):
    """Mean of the three logits. `rust` is the mean of the first two, so it counts twice."""
    return judge.sigmoid((2 * judge.logit([r["rust"] for r in rows]) + char_logits) / 3)


def main():
    rows, real = judge.load()
    train = [r for r in rows if r["split"] == "train"]
    stop = [r for r in rows if r["split"] == "val" and not judge.calibration_half(r)]
    data, real_data = encode(rows), encode(real)
    baseline = judge.metrics(rows, [r["rust"] for r in rows], real, [r["rust"] for r in real])

    seeds, shipped = [], None
    for seed in range(5):
        net = train_one(train, stop, seed)
        if seed == 0:
            doc = export(net)
            model = Exported(doc)
            z = np.array([model.logit(r["key"], r["value"], r["where"]) for r in rows])
            z_real = np.array([model.logit(r["key"], r["value"], r["where"]) for r in real])
            shipped = (doc, model)
            OUT.write_text(json.dumps(doc, separators=(",", ":")))
        else:
            z, z_real = logits(net, data), logits(net, real_data)
        m = judge.metrics(rows, three_votes(rows, z), real, three_votes(real, z_real))
        m["alone"] = judge.metrics(rows, judge.sigmoid(z), real, judge.sigmoid(z_real))
        seeds.append(m)
        print(seed, json.dumps(m), flush=True)

    gains = [m["unseen_provider_recall"] - baseline["unseen_provider_recall"] for m in seeds]
    bars = {
        "mean_unseen_gain_at_least_0.01": float(np.mean(gains)) >= 0.01,
        "no_seed_below_baseline": min(gains) >= 0,
        "seed0_real_flags_not_above_baseline": seeds[0]["real_held_out_flags"] <= baseline["real_held_out_flags"],
        "seed0_f1_within_0.005": seeds[0]["f1"] >= baseline["f1"] - 0.005,
    }
    result = dict(baseline=baseline, seeds=seeds, unseen_gain_mean=float(np.mean(gains)), bars=bars,
                  passes=all(bars.values()))
    (REPO / "ml" / "results" / "char_model.json").write_text(json.dumps(result, indent=1) + "\n")

    doc, model = shipped
    cases = [("API_KEY", "abc123", "env-step"), ("token", "ghp_" + "aB3dE" * 7 + "x", "with"), ("PASSWORD", "", "env-job"),
             ("camelCaseKey", "Wörld-ünïcode-値", "with"), ("K", "x" * 300, "env-step"), ("", "v", "env-step"),
             ("A" * 90, "ab", "env-workflow")]
    cases += [(r["key"], r["value"], r["where"]) for r in rows if r["split"] == "test"][:25]
    golden = [dict(key=k, value=v, where=w, logit=model.logit(k, v, w)) for k, v, w in cases]
    (OUT.parent / "chars_golden.json").write_text(json.dumps(golden, indent=1) + "\n")
    print(json.dumps(result["bars"]), "gain", result["unseen_gain_mean"], "passes", result["passes"])


if __name__ == "__main__":
    main()
