#!/usr/bin/env python3
"""Write the README's chart images (light and dark SVG pairs) from the repo's own result files.

    python3 docs/assets/make_charts.py

Standard library only. Every number comes from src/gui/proof.json or ml/results/*.json, so a retrained model or
a new evaluation changes the pictures on the next run. CI runs this and fails if the committed SVGs differ.
Colours are slots of the validated categorical palette (blue, orange, aqua) plus neutral ink; the status colours
in the hero are the fixed status palette.
"""
import json
from html import escape
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PROOF = json.loads((ROOT / "src/gui/proof.json").read_text())
BASELINES = json.loads((ROOT / "ml/results/secret_baselines.json").read_text())

FONT = 'system-ui, -apple-system, "Segoe UI", Helvetica, Arial, sans-serif'
W = 720

THEMES = {
    "light": dict(surface="#fcfcfb", t1="#0b0b0b", t2="#52514e", muted="#6f6e69", grid="#e1e0d9", axis="#c3c2b7",
                  border="rgba(11,11,11,0.10)", blue="#2a78d6", orange="#eb6834", aqua="#1baf7a", neutral="#a9a8a0",
                  good="#0ca30c", crit="#d03b3b", warn="#fab219", ghost="#898781"),
    "dark": dict(surface="#1a1a19", t1="#f0efec", t2="#c3c2b7", muted="#a3a29a", grid="#2c2c2a", axis="#383835",
                 border="rgba(255,255,255,0.10)", blue="#3987e5", orange="#d95926", aqua="#199e70", neutral="#5f5f5a",
                 good="#0ca30c", crit="#d03b3b", warn="#fab219", ghost="#898781"),
}


def n(x):
    """Short, stable number text for SVG attributes."""
    s = f"{x:.1f}"
    return s[:-2] if s.endswith(".0") else s


def commas(v):
    return f"{int(v):,}"


def text(x, y, s, size=12, fill="t2", weight=400, anchor="start"):
    return (f'<text x="{n(x)}" y="{n(y)}" font-size="{size}" font-weight="{weight}" text-anchor="{anchor}" '
            f'class="{fill}">{escape(s)}</text>')


def halo(x, y, s, size=12, fill="t1", weight=600):
    """A label with a surface-coloured outline, so a line crossing it does not cut the digits."""
    return (f'<text x="{n(x)}" y="{n(y)}" font-size="{size}" font-weight="{weight}" class="{fill} halo">'
            f'{escape(s)}</text>')


def open_svg(h, title, desc, th, extra_css=""):
    css = (f"text{{font-family:{FONT}}} .t1{{fill:{th['t1']}}} .t2{{fill:{th['t2']}}} .mu{{fill:{th['muted']}}}"
           f" .halo{{stroke:{th['surface']};stroke-width:4;paint-order:stroke}}"
           f" .grid{{stroke:{th['grid']};stroke-width:1;fill:none}} .axis{{stroke:{th['axis']};stroke-width:1;fill:none}}"
           + extra_css)
    return (f'<svg xmlns="http://www.w3.org/2000/svg" width="{W}" height="{h}" viewBox="0 0 {W} {h}" role="img" '
            f'aria-labelledby="t d"><title id="t">{escape(title)}</title><desc id="d">{escape(desc)}</desc>'
            f"<style>{css}</style>"
            f'<rect x="0.5" y="0.5" width="{W - 1}" height="{h - 1}" rx="10" fill="{th["surface"]}" '
            f'stroke="{th["border"]}"/>')


def header(title, subtitle):
    return text(24, 34, title, 16, "t1", 600) + text(24, 54, subtitle, 12.5, "t2")


def footer(h, note):
    lines = note.split("\n")
    return "".join(text(24, h - 16 - 15 * (len(lines) - 1 - i), ln, 11, "mu") for i, ln in enumerate(lines))


def legend(items, x, y, th):
    """items: (label, colour key). A swatch beside the text; the text stays in ink."""
    out, cx = [], x
    for label, key in items:
        out.append(f'<rect x="{n(cx)}" y="{n(y - 9)}" width="10" height="10" rx="2" fill="{th[key]}"/>')
        out.append(text(cx + 16, y, label, 12, "t2"))
        cx += 16 + len(label) * 6.6 + 18
    return "".join(out)


def bar_right(x, y, w, h, r=4):
    """Bar growing right from a square baseline, 4px rounded data end."""
    r = min(r, w / 2, h / 2)
    return (f"M{n(x)},{n(y)} h{n(w - r)} a{n(r)},{n(r)} 0 0 1 {n(r)},{n(r)} v{n(h - 2 * r)} "
            f"a{n(r)},{n(r)} 0 0 1 {n(-r)},{n(r)} h{n(-(w - r))} z")


def bar_up(x, y, w, h, r=4):
    """Column growing up from a square baseline, 4px rounded cap."""
    r = min(r, w / 2, h)
    return (f"M{n(x)},{n(y + h)} v{n(-(h - r))} a{n(r)},{n(r)} 0 0 1 {n(r)},{n(-r)} h{n(w - 2 * r)} "
            f"a{n(r)},{n(r)} 0 0 1 {n(r)},{n(r)} v{n(h - r)} z")


def hbars(th, title, subtitle, rows, vmax, note, desc, label_w=214, base=None):
    """rows: (label, value, colour key, value text). Value text sits at the bar tip."""
    top = 80 if base is None else 92
    row_h, bar_h = 34, 18
    h = top + len(rows) * row_h + 40 + 15 * note.count("\n")
    x0 = 24 + label_w
    span = W - 24 - 110 - x0
    o = [open_svg(h, title, desc, th), header(title, subtitle)]
    bottom = top + (len(rows) - 1) * row_h + bar_h
    if base is not None:  # drawn first, so bars and haloed labels sit on top of the reference line
        bx = x0 + span * base[0] / vmax
        o.append(f'<path d="M{n(bx)},{n(top - 8)} V{n(bottom + 6)}" stroke="{th["t2"]}" stroke-width="1" fill="none"/>')
        o.append(text(bx + 6, top - 12, base[1], 11.5, "t2"))
    for i, (label, v, key, vt) in enumerate(rows):
        y = top + i * row_h
        w = max(2.0, span * v / vmax) if v > 0 else 0
        o.append(text(24, y + bar_h / 2 + 4.5, label, 12.5, "t2"))
        if w:
            o.append(f'<path d="{bar_right(x0, y, w, bar_h)}" fill="{th[key]}"/>')
        o.append(halo(x0 + w + 8, y + bar_h / 2 + 4.5, vt, 12.5))
    o.append(f'<path class="axis" d="M{n(x0)},{n(top - 6)} V{n(bottom + 6)}"/>')
    o.append(footer(h, note))
    return "".join(o) + "</svg>\n"


def model_label(r):
    return r["label"].replace("Brain (this version)", "Shipped model").replace("Previous brain", "Previous model")


def false_alarms(th):
    rows = [(model_label(r), r["false_alarms_per_1000"], "blue" if r["id"] == "new model" else "neutral",
             f'{r["false_alarms_per_1000"]:.1f}') for r in PROOF["held_out"]]
    return hbars(th, "False alarms on look-alike values",
                 "Per 1,000 held-out values that look like keys but are not secrets. Lower is better.",
                 rows, 500, "Test values are generated from public key formats, not leaked secrets. "
                 "Source: src/gui/proof.json (held_out).",
                 "Bar chart of false alarms per 1,000 look-alike values for four detectors: "
                 + "; ".join(f"{r[0]} {r[3]}" for r in rows) + ".")


def policies(th):
    groups = [(model_label(r), r) for r in PROOF["held_out"]]
    series = [("F1", "f1", "blue"), ("Precision", "precision", "orange"), ("Recall", "recall", "aqua")]
    h, top, plot_h = 330, 100, 170
    x0, x1 = 64, W - 24
    gw = (x1 - x0) / len(groups)
    col_w, gap = 24, 2
    o = [open_svg(h, "Held-out score of each detector",
                  "F1, precision and recall on held-out repositories and key formats. Higher is better.", th),
         header("Held-out score of each detector", "F1, precision and recall on the held-out test set. Higher is better."),
         legend([(s[0], s[2]) for s in series], 24, 80, th)]
    for t in (0, 0.25, 0.5, 0.75, 1.0):
        y = top + plot_h * (1 - t)
        o.append(f'<path class="{"axis" if t == 0 else "grid"}" d="M{x0},{n(y)} H{x1}"/>')
        o.append(text(x0 - 8, y + 4, f"{t:.2f}", 11, "mu", anchor="end"))
    for gi, (label, r) in enumerate(groups):
        gx = x0 + gi * gw + (gw - (3 * col_w + 2 * gap)) / 2
        for si, (_, k, key) in enumerate(series):
            hh = plot_h * r[k]
            x = gx + si * (col_w + gap)
            o.append(f'<path d="{bar_up(x, top + plot_h - hh, col_w, hh)}" fill="{th[key]}"/>')
            if si == 0:  # label the story series only, never every bar
                o.append(text(x + col_w / 2, top + plot_h - hh - 6, f"{r[k]:.2f}", 11.5, "t1", 600, "middle"))
        o.append(text(x0 + gi * gw + gw / 2, top + plot_h + 22, label, 12, "t2", anchor="middle"))
    o.append(footer(h, "Source: src/gui/proof.json (held_out). Precision and recall values are in docs/ML_SECRET_DETECTOR.md."))
    return "".join(o) + "</svg>\n"


def funnel(th):
    r = PROOF["real"]
    rows = [("Original name rule", r["original"], "neutral", commas(r["original"])),
            ("Rule + exact filters", r["exact_rules"], "neutral", commas(r["exact_rules"])),
            ("Shipped model", r["brain"], "blue", commas(r["brain"])),
            ("of those, look like real keys", r["credential_looking"], "blue", commas(r["credential_looking"]))]
    return hbars(th, f"What gets flagged in {commas(r['workflows'])} real public workflows",
                 f"Values flagged out of {commas(r['values'])} real values in env: and with: blocks. Fewer is better.",
                 rows, r["original"], f"The {r['credential_looking']} were judged by reading them, not verified as leaks. "
                 "Source: src/gui/proof.json (real).",
                 "Bar chart: the original rule flags %s values, exact filters %s, the shipped model %s, "
                 "of which %s look like real keys." % tuple(commas(x[1]) for x in rows))


def baselines(th):
    order = [("entropy only", "Entropy only"), ("logistic regression", "Logistic regression"),
             ("gradient-boosted trees", "Gradient-boosted trees"), ("neural network (shipped)", "Neural network (the shipped half)")]
    rows = [(lab, BASELINES[k]["f1"], "blue" if "shipped" in k else "neutral", f'{BASELINES[k]["f1"]:.3f}')
            for k, lab in order]
    return hbars(th, "Is a neural network the right tool?",
                 "F1 of four models trained on the same data. Trees match or beat the network.",
                 rows, 1.0, "Same data and split; each model alone at its own validation-chosen threshold. "
                 "Blue is the network.\nPipeChecker ships it averaged with a forest of trees. Source: ml/results/secret_baselines.json.",
                 "Bar chart of F1: " + "; ".join(f"{a[0]} {a[3]}" for a in rows) + ". Gradient-boosted trees score highest.")


def fix_rates(th):
    fr = PROOF["tried"]["fix_rank"]
    names = {"PC014": "no permissions:", "PC017": "static cache key", "PC010": "Docker :latest",
             "PC020": "timeout over 60 min", "PC018": "artifact retention", "PC019": "deprecated action",
             "PC008": "undeclared env var", "PC023": "pull_request_target", "PC011": "no timeout",
             "PC021": "no concurrency", "PC016": "no cancel-in-progress"}
    rows = [(f'{r["code"]}  {names.get(r["code"], "")}', r["rate"], "blue",
             f'{r["rate"] * 100:.1f}%  of {commas(r["findings"])}') for r in fr["rules"]]
    return hbars(th, "How often a finding gets fixed",
                 f'Share of {commas(fr["findings"])} findings in {fr["repos"]} public repos gone within about 90 days.',
                 rows, 0.2, "Fixed is not the same as important: bots do many pinning fixes.\n"
                 f'Ranking by fix rate did not beat severity order (AUC {fr["auc_table"]} vs {fr["auc_severity"]}), so it was not shipped.',
                 "Bar chart of fix rate by rule, from PC014 at 18.1 percent down to PC016 at 0 percent; "
                 f'the overall rate is {fr["base_rate"] * 100:.1f} percent.',
                 base=(fr["base_rate"], f'all findings {fr["base_rate"] * 100:.1f}%'))


def scale(v, lo, hi, a, b):
    return a + (v - lo) / (hi - lo) * (b - a)


def line_panel(th, x, y, w, h, title, series, ylo, yhi, ticks, fmt, best=None):
    o = [text(x, y - 14, title, 12.5, "t1", 600)]
    for t in ticks:
        yy = scale(t, ylo, yhi, y + h, y)
        o.append(f'<path class="{"axis" if t == ticks[0] else "grid"}" d="M{n(x)},{n(yy)} H{n(x + w)}"/>')
        o.append(text(x - 8, yy + 4, fmt(t), 11, "mu", anchor="end"))
    for e in (1, 10, 20, 30, 40):
        o.append(text(scale(e, 1, 40, x, x + w), y + h + 18, str(e), 11, "mu", anchor="middle"))
    o.append(text(x + w / 2, y + h + 34, "epoch", 11, "mu", anchor="middle"))
    for _, key, pts in series:
        d = " ".join(("M" if i == 0 else "L")
                     + f"{n(scale(e, 1, 40, x, x + w))},{n(scale(min(max(v, ylo), yhi), ylo, yhi, y + h, y))}"
                     for i, (e, v) in enumerate(pts))
        o.append(f'<path d="{d}" fill="none" stroke="{th[key]}" stroke-width="2" stroke-linecap="round" '
                 f'stroke-linejoin="round"/>')
    if best:
        e, v, key = best
        cx, cy = scale(e, 1, 40, x, x + w), scale(v, ylo, yhi, y + h, y)
        o.append(f'<circle cx="{n(cx)}" cy="{n(cy)}" r="5" fill="{th[key]}" stroke="{th["surface"]}" stroke-width="2"/>')
        o.append(text(cx + 10, cy + 18, f"best: epoch {e}", 11.5, "t1", 600))
    return "".join(o)


def training(th):
    t = PROOF["training"]
    s1, s2, best = t["stage1"], t["stage2"], t["best_epoch"]
    h = 356
    o = [open_svg(h, "Training curves of the network",
                  "Two panels: training loss and validation average precision per epoch, for the first training stage "
                  "and the second stage after hard negatives were mined.", th),
         header("Training curves of the network",
                "The network half only. Stage 2 adds mined hard negatives and is the one shipped."),
         legend([("Stage 1", "orange"), ("Stage 2 (shipped)", "blue")], 24, 80, th)]
    best_ap = next(r[2] for r in s2 if r[0] == best)
    o.append(line_panel(th, 64, 134, 270, 140, "Training loss (lower is better)",
                        [("Stage 1", "orange", [(r[0], r[1]) for r in s1]), ("Stage 2", "blue", [(r[0], r[1]) for r in s2])],
                        0, 0.3, [0, 0.1, 0.2, 0.3], lambda v: f"{v:.1f}"))
    o.append(line_panel(th, 404, 134, 290, 140, "Validation average precision (axis from 0.95)",
                        [("Stage 1", "orange", [(r[0], r[2]) for r in s1]), ("Stage 2", "blue", [(r[0], r[2]) for r in s2])],
                        0.95, 1.0, [0.95, 0.97, 0.99], lambda v: f"{v:.2f}", best=(best, best_ap, "blue")))
    o.append(footer(h, "Source: src/gui/proof.json (training), from ml/results/secret_training_curve.json. One seed."))
    return "".join(o) + "</svg>\n"


def calibration(th):
    cal = PROOF["seeds"]["calibration"]
    ece, ece1 = PROOF["seeds"]["ece"], PROOF["seeds"]["ece_run1"]
    h, size = 476, 280
    x0, y0 = 64, 100
    lo_n, hi_n = cal[0]["n"], cal[-1]["n"]
    mid = [b["n"] for b in cal[1:-1]]
    o = [open_svg(h, "Network alone: does a score of 0.8 mean about 80%?",
                  "Reliability diagram of the network without the forest: mean predicted score against the fraction of values that really are secrets, "
                  "in ten score bins. Points near the diagonal mean the score can be read as a probability.", th),
         header("Network alone: does a score of 0.8 mean about 80%?",
                f"Ten bins from run 1: calibration error {ece1:.3f} ({ece:.3f} averaged over 5 runs).")]
    for t in (0, 0.25, 0.5, 0.75, 1.0):
        gx, gy = scale(t, 0, 1, x0, x0 + size), scale(t, 0, 1, y0 + size, y0)
        o.append(f'<path class="grid" d="M{n(x0)},{n(gy)} H{n(x0 + size)}"/>')
        o.append(f'<path class="grid" d="M{n(gx)},{n(y0)} V{n(y0 + size)}"/>')
        o.append(text(x0 - 8, gy + 4, f"{t:.2f}", 11, "mu", anchor="end"))
        o.append(text(gx, y0 + size + 18, f"{t:.2f}", 11, "mu", anchor="middle"))
    o.append(f'<path class="axis" d="M{x0},{y0 + size} H{x0 + size} M{x0},{y0} V{y0 + size}"/>')
    o.append(f'<path d="M{x0},{y0 + size} L{x0 + size},{y0}" stroke="{th["muted"]}" stroke-width="1" fill="none"/>')
    o.append(text(x0 + 10, y0 + 22, "diagonal = a score that is exactly right", 11, "mu"))
    o.append(text(x0 + size / 2, y0 + size + 38, "mean predicted score in the bin", 11, "mu", anchor="middle"))
    o.append(text(24, y0 - 14, "fraction that were secrets", 11, "mu"))
    pts = [(scale(b["mean_score"], 0, 1, x0, x0 + size), scale(b["fraction_secret"], 0, 1, y0 + size, y0)) for b in cal]
    o.append('<path d="M' + " L".join(f"{n(px)},{n(py)}" for px, py in pts) + f'" fill="none" stroke="{th["blue"]}" '
             'stroke-width="2" stroke-linejoin="round"/>')
    for px, py in pts:
        o.append(f'<circle cx="{n(px)}" cy="{n(py)}" r="4.5" fill="{th["blue"]}" stroke="{th["surface"]}" stroke-width="2"/>')
    nx = x0 + size + 40
    o.append(text(nx, y0 + 18, "How to read it", 12.5, "t1", 600))
    for i, line in enumerate((f"{commas(lo_n)} of the held-out values land",
                              "in the lowest bin and",
                              f"{commas(hi_n)} in the highest.",
                              "",
                              "Each of the 8 bins between",
                              f"holds only {min(mid)} to {max(mid)} values,",
                              "so those points are noisy.",
                              "",
                              "Run 1 of 5 seeds.")):
        o.append(text(nx, y0 + 40 + i * 18, line, 12, "t2"))
    o.append(footer(h, "Source: src/gui/proof.json (seeds.calibration). Held-out values are generated, not leaked keys."))
    return "".join(o) + "</svg>\n"


def hero(th):
    """Three small job graphs, animated: edges flow, the loop pulses, the missing job blinks."""
    h = 250
    css = (".flow{stroke-dasharray:5 5;animation:flow 1.1s linear infinite}@keyframes flow{to{stroke-dashoffset:-10}}"
           ".pulse{animation:pulse 1.6s ease-in-out infinite}@keyframes pulse{50%{opacity:.35}}"
           ".blink{animation:blink 1.8s steps(2,start) infinite}@keyframes blink{50%{opacity:.25}}"
           "@media (prefers-reduced-motion:reduce){.flow,.pulse,.blink{animation:none}}")
    o = [open_svg(h, "PipeChecker reads the job graph",
                  "Three job graphs: build to test to deploy is fine; build and deploy waiting on each other is a "
                  "circular dependency (PC005) and never starts; lint needing a job that does not exist is a "
                  "missing dependency (PC004).", th, css),
         text(24, 34, "PipeChecker reads the job graph", 16, "t1", 600),
         text(24, 54, "Edges are needs:. Two of these three pipelines would fail on the runner; it finds them on your laptop.",
              12.5, "t2")]
    for c in ("muted", "crit", "good"):
        o.append(f'<defs><marker id="a{c}" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="7" markerHeight="7" '
                 f'orient="auto"><path d="M1,1 L9,5 L1,9 z" fill="{th[c]}"/></marker></defs>')
    pw = (W - 48 - 2 * 16) / 3
    panels = [24 + i * (pw + 16) for i in range(3)]
    node_w, node_h = 54, 28
    cy = 100

    def node(x, y, label, stroke, dash=False, cls=""):
        d = ' stroke-dasharray="4 3"' if dash else ""
        return (f'<g class="{cls}"><rect x="{n(x)}" y="{n(y)}" width="{node_w}" height="{node_h}" rx="6" '
                f'fill="{th["surface"]}" stroke="{stroke}" stroke-width="1.6"{d}/>'
                + text(x + node_w / 2, y + 18.5, label, 12, "t1", 500, "middle") + "</g>")

    def edge(x1, y1, x2, y2, key, cls="flow"):
        return (f'<path class="{cls}" d="M{n(x1)},{n(y1)} L{n(x2)},{n(y2)}" stroke="{th[key]}" stroke-width="1.6" '
                f'fill="none" marker-end="url(#a{key})"/>')

    # 1: fine
    px = panels[0]
    xs = [px + 6, px + 6 + (pw - 12 - node_w) / 2, px + pw - 6 - node_w]
    for i, lab in enumerate(("build", "test", "deploy")):
        o.append(node(xs[i], cy, lab, th["good"]))
    o.append(edge(xs[0] + node_w, cy + 14, xs[1] - 2, cy + 14, "good"))
    o.append(edge(xs[1] + node_w, cy + 14, xs[2] - 2, cy + 14, "good"))
    o.append(f'<path d="M{n(px + 8)},{n(cy + 66)} l4,4 l8,-9" stroke="{th["good"]}" stroke-width="2.2" fill="none" '
             'stroke-linecap="round" stroke-linejoin="round"/>')
    o.append(text(px + 28, cy + 71, "fine", 13, "t1", 600))
    o.append(text(px + 8, cy + 92, "build, then test, then deploy", 11.5, "t2"))
    # 2: loop (PC005)
    px = panels[1]
    a, b = px + 6 + 10, px + pw - 6 - node_w - 10
    o.append(node(a, cy, "build", th["crit"], cls="pulse"))
    o.append(node(b, cy, "deploy", th["crit"], cls="pulse"))
    o.append(edge(a + node_w, cy + 8, b - 2, cy + 8, "crit", "flow pulse"))
    o.append(edge(b, cy + 21, a + node_w + 2, cy + 21, "crit", "flow pulse"))
    o.append(f'<path d="M{n(px + 10)},{n(cy + 62)} l10,10 M{n(px + 20)},{n(cy + 62)} l-10,10" stroke="{th["crit"]}" '
             'stroke-width="2.2" fill="none" stroke-linecap="round"/>')
    o.append(text(px + 30, cy + 71, "PC005  circular dependency", 13, "t1", 600))
    o.append(text(px + 8, cy + 92, "each waits for the other, never starts", 11.5, "t2"))
    # 3: missing (PC004)
    px = panels[2]
    a, b = px + 6, px + pw - 6 - node_w
    o.append(node(a, cy, "lint", th["warn"]))
    o.append(node(b, cy, "???", th["ghost"], dash=True, cls="blink"))
    o.append(edge(a + node_w, cy + 14, b - 2, cy + 14, "muted", "flow"))
    o.append(f'<path d="M{n(px + 14)},{n(cy + 61)} l0,8 M{n(px + 14)},{n(cy + 73)} l0,0.1" stroke="{th["warn"]}" '
             'stroke-width="2.6" fill="none" stroke-linecap="round"/>')
    o.append(text(px + 28, cy + 71, "PC004  missing dependency", 13, "t1", 600))
    o.append(text(px + 8, cy + 92, "needs a job that does not exist", 11.5, "t2"))
    o.append(footer(h, "Same graphs the dashboard's Flow view draws. Animation stops if your system asks for reduced motion."))
    return "".join(o) + "</svg>\n"


CHARTS = {"hero": hero, "false-alarms": false_alarms, "policies": policies, "funnel": funnel,
          "baselines": baselines, "training": training, "calibration": calibration, "fix-rates": fix_rates}


def main():
    for name, fn in CHARTS.items():
        for mode, th in THEMES.items():
            (HERE / f"{name}-{mode}.svg").write_text(fn(th), encoding="utf-8")
    print(f"wrote {len(CHARTS) * len(THEMES)} files to {HERE.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
