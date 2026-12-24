"""Write src/gui/distill.json: the recorded teacher and student run of `pipechecker why`, for the dashboard, and
src/ml/why_student.bin: the weights of the student shown, which src/why/student.rs runs.

Run from the repository root with `python3 -I ml/why/export_distill.py` after evaluate.py. Trains nothing. Stops if the
saved arrays no longer reproduce the scores of both test sets in ml/results/why_eval.txt.
"""
import json
import re
import subprocess
import sys
from pathlib import Path

import numpy as np
from transformers import AutoModelForSequenceClassification, AutoTokenizer

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent.parent
sys.path.insert(0, str(HERE))
from evaluate import counts, macro_f1  # noqa: E402
from features import WIDTH  # noqa: E402
from keywords import KINDS  # noqa: E402
from teacher import MODEL  # noqa: E402
from train_small import STUDENT, TEACHER, examples, matrix, predict_student  # noqa: E402

OUT = ROOT / "src" / "gui" / "distill.json"
STUDENT_BIN = ROOT / "src" / "ml" / "why_student.bin"
# Names in the dashboard, names in why_eval.txt.
MODELS = [("keyword table", "keyword table"), ("linear classifier", "word counts + linear"),
          ("teacher", "teacher (CodeBERT)"), ("distilled student", "student"),
          ("student without teacher", "no-teacher ablation")]
# CC BY 4.0 asks for this wherever the excerpts go.
SOURCE = {
    "title": "LogChunks",
    "creators": ["Carolin Brandt", "Annibale Panichella", "Moritz Beller"],
    "doi": "10.5281/zenodo.3632351",
    "url": "https://zenodo.org/records/3632351",
    "license": "CC BY 4.0",
    "license_url": "https://creativecommons.org/licenses/by/4.0/",
    # Everything clean.py and the line picker do to a LogChunks log.
    "changes": "Kept only the picked lines of each log and their neighbours, removed colour and other terminal control "
               "codes, text overwritten by carriage returns, timestamps and Travis fold and timing markers, replaced "
               f"invalid bytes, cut each line to {WIDTH} characters and added a failure-kind label assigned by AI.",
}
# An excerpt with an e-mail address or a token-shaped string is never shown.
PRIVATE = re.compile(
    r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}"
    r"|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_\w{20,}|AKIA[0-9A-Z]{16}|AIza[\w-]{35}"
    r"|xox[abprs]-[\w-]{10,}|sk[-_][\w-]{16,}|npm_[A-Za-z0-9]{36}"
    r"|eyJ[\w-]{10,}\.[\w-]{10,}\.|PRIVATE KEY-----")
LONG = re.compile(r"[A-Za-z0-9_]{32,}")


def safe(text):
    mixed = any(re.search("[0-9]", s) and re.search("[A-Za-z]", s) for s in LONG.findall(text))
    return not mixed and not PRIVATE.search(text)


def found(pattern, text):
    return re.search(pattern, text, re.M).groups()


def rounded(p):
    return [round(float(v), 6) for v in p]


def snippet(title, file, first, last):
    """The lines of `file` from the one starting with `first` to the next one starting with `last`, verbatim."""
    lines = (ROOT / file).read_text(encoding="utf-8").split("\n")
    start = next(i for i, x in enumerate(lines) if x.strip().startswith(first))
    end = next(i for i in range(start, len(lines)) if lines[i].strip().startswith(last))
    return {"title": title, "file": file, "start": start + 1, "text": "\n".join(lines[start:end + 1])}


def main():
    results = HERE.parent / "results"
    evaluation = (results / "why_eval.txt").read_text(encoding="utf-8")
    training = (results / "why_train.txt").read_text(encoding="utf-8")
    log = (HERE.parent / "data" / "why" / "teacher.log").read_text(encoding="utf-8")
    # The blocks that score the picked lines, not the labelling excerpts.
    blocks = {key: next(b for b in evaluation.split("\n\n") if b.startswith(title))
              for key, title in (("github", "GitHub test logs:"), ("logchunks", "held-out LogChunks projects:"))}

    ex = examples()
    with np.load(TEACHER) as f:
        at = {i: n for n, i in enumerate(f["ids"].tolist())}
        seeds = f["probs"][:, [at[r["id"]] for r in ex]]
    teacher = seeds.mean(0)  # what the student was taught from
    with np.load(STUDENT) as f:
        shown = int(f["shipped"])  # "chosen on validation"; the dashboard runs it, `pipechecker why` does not
        threshold = float(f["threshold"])
        m = {k: f[f"{k}_{shown}"] for k in ("q1", "s1", "b1", "q2", "s2", "b2")}
    student = predict_student(matrix(ex), m)

    # Reproduce the recorded scores on both test sets before showing any probability.
    with open(HERE / "scored.json", encoding="utf-8") as f:
        scored = [KINDS.index(c) for c in json.load(f)]
    shown_scores = {}
    for source, key in (("gha", "github"), ("lc", "logchunks")):
        test = [i for i, r in enumerate(ex) if r["split"] == "test" and r["source"] == source]
        y = [KINDS.index(ex[i]["kind"]) for i in test]
        groups = [ex[i]["project"] for i in test]

        def score(p):
            return f"{macro_f1(counts(y, p[test].argmax(1), groups, scored).sum(0)):.3f}"

        student_score, seed_scores = score(student), " ".join(score(p) for p in seeds)
        print(f"{key} test macro-F1: student seed {shown} {student_score}; teacher per seed {seed_scores}")
        assert f"seed {shown} chosen on validation scored {student_score})" in blocks[key], f"student differs, {key}"
        assert f"(seeds {seed_scores})" in blocks[key], f"teacher differs, {key}"
        shown_scores[key] = float(student_score)

    a, dropout, chosen = found(r"a=([\d.]+) dropout=([\d.]+):.*<- chosen, seed (\d+)", training)
    assert int(chosen) == shown, "why_train.txt names another seed"

    table = []
    for name, written in MODELS:
        row = {"model": name}
        for key, block in blocks.items():
            f1, accuracy = found(rf"^  {re.escape(written)} +macro-F1 ([\d.]+)  accuracy ([\d.]+)", block)
            row[key] = {"macro_f1": float(f1), "accuracy": float(accuracy)}
        table.append(row)

    sizes = {}
    for source, key, of in (("gha", "github", "repositories"), ("lc", "logchunks", "projects")):
        part = [r for r in ex if r["split"] == "test" and r["source"] == source]
        sizes[key] = {"logs": len(part), of: len({r["project"] for r in part})}
    gain, low, high = found(r"^student minus no-teacher ablation: (\S+) \(95% (\S+) to (\S+)\)", blocks["github"])
    scored_on = subprocess.run(["git", "log", "-1", "--format=%ad", "--date=short", "--", "ml/results/why_eval.txt"],
                               cwd=ROOT, check=True, capture_output=True, text=True).stdout.strip()
    assert scored_on, "why_eval.txt is not committed"

    labelled = sum(r["split"] == "train" for r in ex)
    unlabelled = sum(r["split"] == "unlabelled" for r in ex)
    big = AutoModelForSequenceClassification.from_pretrained(MODEL, num_labels=len(KINDS), local_files_only=True)

    # Examples: the first LogChunks log by id that fits each case. LogChunks only (CC BY 4.0).
    # The teacher cuts longer excerpts, so only those it read in full are shown.
    code = (HERE / "teacher.py").read_text(encoding="utf-8")
    max_tokens = int(found(r"truncation=True, max_length=(\d+)\)", code)[0])
    tokenizer = AutoTokenizer.from_pretrained(MODEL, local_files_only=True)
    pool = sorted((i for i, r in enumerate(ex)
                   if r["source"] == "lc" and safe(r["excerpt"])
                   and len(tokenizer(r["excerpt"])["input_ids"]) <= max_tokens),
                  key=lambda i: ex[i]["id"])
    label = [KINDS.index(r["kind"]) if r["kind"] else -1 for r in ex]
    teacher_right = teacher.argmax(1) == label
    student_right = student.argmax(1) == label
    cases = [
        ("training", "train", "teacher confident and right", lambda i: teacher[i].max() >= 0.8 and teacher_right[i]),
        ("training", "train", "teacher unsure", lambda i: teacher[i].max() < 0.6),
        ("unseen", "test", "both right", lambda i: teacher_right[i] and student_right[i]),
        ("unseen", "test", "only the student right", lambda i: not teacher_right[i] and student_right[i]),
        ("unseen", "test", "only the teacher right", lambda i: teacher_right[i] and not student_right[i]),
        ("unseen", "test", "both wrong", lambda i: not teacher_right[i] and not student_right[i]),
    ]
    shown_examples = []
    for group, split, case, fits in cases:
        i = next((i for i in pool if ex[i]["split"] == split and fits(i)), None)
        if i is None:
            print(f"no example: {group}, {case}")
            continue
        soft = np.sqrt(teacher[i])
        shown_examples.append({
            "id": ex[i]["id"], "group": group, "case": case, "project": ex[i]["project"],
            "excerpt": ex[i]["excerpt"], "label": ex[i]["kind"], "teacher": rounded(teacher[i]),
            "soft": rounded(soft / soft.sum()), "student": rounded(student[i]),
        })

    doc = {
        "kinds": KINDS,
        "recorded": {"trained": found(r"^Training record .*, (\d{4}-\d{2}-\d{2})\.", training)[0], "scored": scored_on},
        "source": SOURCE,
        "teacher": {
            "name": "CodeBERT base",
            "parameters": sum(p.numel() for p in big.parameters()),
            "seeds": len(seeds),
            "layers": big.config.num_hidden_layers,
            "validation_macro_f1": [float(v) for v in
                                    found(r"best validation macro-F1 per seed (.+)$", log)[0].split()],
            "labelled_train_logs": labelled,
            "max_tokens": max_tokens,
        },
        "student": {
            "layers": [*m["q1"].shape, m["q2"].shape[1]],
            "parameters": sum(m[k].size for k in ("q1", "b1", "q2", "b2")),
            "temperature": 2,
            "a": float(a),
            "dropout": float(dropout),
            "train_logs": labelled + unlabelled,
            "unlabelled_logs": unlabelled,
            "threshold": round(threshold, 6),  # below it the student is unsure; chosen on validation
        },
        "results": table,
        "test": {**sizes, "gain_interval": [float(low), float(high)], "gain": float(gain),
                 "credited": found(r"^distillation credited under the fixed rule: (\w+)$", blocks["github"])[0],
                 "seed_shown": shown, "seed_shown_github_macro_f1": shown_scores["github"],
                 "seed_shown_logchunks_macro_f1": shown_scores["logchunks"]},
        "gates": {name: found(rf"^{name} gate .*: (PASS|FAIL)$", blocks["github"])[0]
                  for name in ("teacher", "student")},
        "ships": found(r"^ships: (.+)$", blocks["github"])[0],
        "examples": shown_examples,
        "code": [
            snippet("Fine-tuning the big model (teacher)", "ml/why/teacher.py",
                    "for seed in range(3):", "scores.append(best[0])"),
            snippet("Softening its answers for the small model", "ml/why/train_small.py",
                    "with np.load(TEACHER) as f:", "soft = torch.from_numpy("),
            snippet("The small model (student) and its loss", "ml/why/train_small.py",
                    "torch.manual_seed(seed)", "optimiser.step()"),
        ],
    }
    OUT.write_text(json.dumps(doc, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    # The arrays scored above, in the order of `m`: int8 weights and little-endian float32.
    STUDENT_BIN.write_bytes(b"".join(
        np.ascontiguousarray(x).astype("int8" if k[0] == "q" else "<f4").tobytes() for k, x in m.items()))
    print(f"wrote {STUDENT_BIN.relative_to(ROOT)}: {STUDENT_BIN.stat().st_size:,} bytes")
    for e in shown_examples:
        print(f"{e['group']}, {e['case']}: {e['id']} label {e['label']}")
    print(f"wrote {OUT.relative_to(ROOT)}: teacher {doc['teacher']['parameters']:,} parameters, "
          f"student {doc['student']['parameters']:,}")


if __name__ == "__main__":
    main()
