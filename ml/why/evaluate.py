"""The four models and no-teacher ablation on held-out logs. python3 -I ml/why/evaluate.py

Refuses to run before the label audit passes.
"""
import argparse
import json
import os
import sys

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from audit import AI_ANSWERS, BAR, kappa  # noqa: E402
from batches import excerpt as labelling_excerpt  # noqa: E402
from keywords import KINDS, kind  # noqa: E402
from train_small import (ABLATION, LINEAR, STUDENT, TEACHER, examples, matrix, predict_linear,  # noqa: E402
                         predict_student)

RESULT = os.path.join(HERE, "..", "results", "why_eval.txt")
SCORED = os.path.join(HERE, "scored.json")
NAMES = ["keyword table", "word counts + linear", "teacher (CodeBERT)", "student", "no-teacher ablation"]


def counts(y, p, groups, scored):
    """Per project and scored category: true positives, false positives, false negatives."""
    names = sorted(set(groups))
    at = {g: i for i, g in enumerate(names)}
    out = np.zeros((len(names), len(scored), 3))
    for truth, said, g in zip(y, p, groups):
        for j, k in enumerate(scored):
            if said == k:
                out[at[g], j, 0 if truth == k else 1] += 1
            elif truth == k:
                out[at[g], j, 2] += 1
    return out


def macro_f1(c):
    """From counts summed over projects (any leading axes)."""
    tp, fp, fn = c[..., 0], c[..., 1], c[..., 2]
    return (2 * tp / np.maximum(2 * tp + fp + fn, 1)).mean(-1)


def student_predictions(x, weights):
    return [predict_student(x, {k: weights[f"{k}_{s}"] for k in ("q1", "s1", "b1", "q2", "s2", "b2")}).argmax(1)
            for s in range(3)]


def predictions(records, texts, teacher_ids, teacher_probs):
    """Per model, one array of predicted categories per seed."""
    x = matrix([{"excerpt": t} for t in texts])
    with np.load(LINEAR) as f:
        linear = [predict_linear(x, f).argmax(1)]
    with np.load(STUDENT) as f:
        selected_seed = int(f["shipped"])
        student = student_predictions(x, f)
    with np.load(ABLATION) as f:
        ablation = student_predictions(x, f)
    at = {i: n for n, i in enumerate(teacher_ids)}
    rows = [at[r["id"]] for r in records]
    teacher = [teacher_probs[s][rows].argmax(1) for s in range(len(teacher_probs))]
    table = [np.array([KINDS.index(kind(t)) for t in texts])]
    return [table, linear, teacher, student, ablation], selected_seed


def measure(records, texts, teacher_ids, teacher_probs, scored):
    """(lines of the report, per model the score and the bootstrap samples of the score)."""
    y = [KINDS.index(r["kind"]) for r in records]
    groups = [r["project"] for r in records]
    models, selected_seed = predictions(records, texts, teacher_ids, teacher_probs)
    n = len(set(groups))
    picks = np.random.default_rng(0).integers(n, size=(5000, n))
    lines, results = [], []
    for name, runs in zip(NAMES, models):
        c = [counts(y, p, groups, scored) for p in runs]
        each = [macro_f1(x.sum(0)) for x in c]
        samples = np.mean([macro_f1(x[picks].sum(1)) for x in c], 0)
        results.append((np.mean(each), samples))
        accuracy = np.mean([np.mean(p == np.array(y)) for p in runs])
        spread = f" (seeds {' '.join(f'{v:.3f}' for v in each)})" if len(each) > 1 else ""
        if name == "student":
            spread = spread[:-1] + f"; seed {selected_seed} chosen on validation scored {each[selected_seed]:.3f})"
        lines.append(f"  {name:<22} macro-F1 {np.mean(each):.3f}  accuracy {accuracy:.3f}{spread}")
    return lines, results


def difference(results, a, b):
    gain = results[a][0] - results[b][0]
    low, high = np.percentile(results[a][1] - results[b][1], [2.5, 97.5])
    return gain, low, high, f"{NAMES[a]} minus {NAMES[b]}: {gain:+.3f} (95% {low:+.3f} to {high:+.3f})"


def gates(results):
    """The bars of the design doc, on the GitHub test set."""
    teacher_gain, low, _, text = difference(results, 2, 1)
    teacher = teacher_gain >= 0.05 and low > 0
    lines = [text, f"teacher gate (at least +0.050, interval above zero): {'PASS' if teacher else 'FAIL'}"]
    over_table, _, _, text0 = difference(results, 3, 0)
    over_linear, _, _, text1 = difference(results, 3, 1)
    student = over_table > 0 and over_linear >= 0.03 and (not teacher or over_linear >= teacher_gain / 2)
    best = 1 if results[1][0] >= results[0][0] else 0
    lines += [text0, text1,
              "student gate (beats both, +0.030 over linear" + (", half the teacher's gain" if teacher else "")
              + f"): {'PASS' if student else 'FAIL'}",
              f"ships: {NAMES[3] if student else NAMES[best]}"]
    over_ablation, _, _, text2 = difference(results, 3, 4)
    lines += [text2, f"distillation credited under the fixed rule: {'yes' if over_ablation > 0 else 'no'}"]
    return lines


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ai-audit", action="store_true", help="use the independent AI labels in ai_answers.csv")
    args = parser.parse_args()
    audit_source = "AI-to-AI" if args.ai_audit else "human-to-AI"
    agreement, k, _ = kappa(path=AI_ANSWERS if args.ai_audit else None)
    if not np.isfinite(k) or k < BAR:
        sys.exit(f"label audit: kappa {k:.2f} did not meet the {BAR:.2f} threshold; review the labels first")
    with open(SCORED) as f:
        scored = [KINDS.index(c) for c in json.load(f)]
    ex = examples()
    with np.load(TEACHER) as f:
        normal = f["ids"].tolist(), f["probs"]
        labelled = f["labelling_ids"].tolist(), f["labelling_probs"]
    report = [f"pipechecker why, cause of failure. {audit_source} label audit: "
              f"agreement {agreement:.0%}, kappa {k:.3f} (required {BAR:.2f}).",
              "Scored categories: " + ", ".join(KINDS[i] for i in scored) + "."]
    for source, title in (("gha", "GitHub test logs"), ("lc", "held-out LogChunks projects")):
        records = [r for r in ex if r["split"] == "test" and r["source"] == source]
        per_kind = ", ".join(f"{c} {sum(r['kind'] == c for r in records)}" for c in KINDS)
        report += ["", f"{title}: {len(records)} logs, {len({r['project'] for r in records})} projects ({per_kind})"]
        lines, results = measure(records, [r["excerpt"] for r in records], *normal, scored)
        report += lines
        if source == "gha":
            report += gates(results)
        report += ["", f"{title}, labelling excerpt instead of the picked lines:"]
        report += measure(records, [labelling_excerpt(r) for r in records], *labelled, scored)[0]
    text = "\n".join(report) + "\n"
    with open(RESULT, "w", encoding="utf-8") as f:
        f.write(text)
    print(text)


if __name__ == "__main__":
    main()
