# Demo script: 10 minutes

**Goal:** show that a small neural network inside a real tool catches secrets better than the old rule, and prove it with live numbers.

## Before you start (2 minutes)
- Terminal window maximized (at least 100×34). Browser ready. Slides open.
- `pipechecker --version` prints a version. (If not: `npm install -g pipechecker`.)
- Double-click **`Run dashboard.command`** in the Desktop folder `PipeChecker-training-workflows`. The dashboard opens in your browser (press any key to skip the boot screen).
- Backup if the laptop misbehaves: the slides, plus the replay page https://claude.ai/artifact/Rcpk8buaSr6etu5TPVtGms

## 1. Slides: the story (3 minutes)
Cover → Problem → Secret detector → How the brain works → Measured proof → Shipped.
Say: "PipeChecker is a Rust tool that finds mistakes in CI/CD pipelines. Its secret check used a name-based rule that shouted at harmless things. We replaced the judging part with a 64-neuron network trained on real workflows."

## 2. Live dashboard (5 minutes)
**Proof tab → Brain.** Click **Password**: the characters are chopped, 64 neurons vote (red = secret, green = harmless), the score is 37% and it raises an alarm. Click **Commit hash**: it stays quiet. Click **Reference**: skipped by an exact rule. Type your own value.
**Training.** Two curves: mistakes fall, accuracy on unseen data stays high. The jump in the middle is the second pass where the hardest negatives count six times. The bar shows what it learned from.
**Results.** False alarms per 1,000 look-alikes: 458 → 35. The bottom chart: it reads the value, not just the name.
**Exam.** 31 hand-made cases, old rule vs brain, one dot each. Click the red dot on the brain row: its one miss is a 64-character hex key, which looks exactly like a hash. Say so before they ask.
**Scan tab → library.** Open **Old rule cried wolf**, click a file marked **TEST** (the brain never saw that repository) and press **Run**. Point at the old-rule alarms against the brain's.
**Project tab.** One click on a file shows findings, **Preview fix**, and the console that shows the real command being run.

## 3. Terminal (1 minute)
```bash
pipechecker hack
```
Press `→` to reach `demo:tangled` (a red loop) and `demo:risky` (neurons firing). `q` quits.

## Questions you will get
| Question | Answer |
|---|---|
| How does the brain work? | A multilayer perceptron: 1,792 hashed character pieces plus 14 numbers go in, 64 ReLU neurons vote, one sigmoid gives a score from 0 to 1. Proof tab → Code shows the real Rust. |
| How was it trained? | PyTorch, then exported as JSON and run by plain Rust. About 49,000 negatives (real workflow values plus look-alikes) and 10,000 positives from community credential formats. A second pass counts the 1,632 hardest negatives six times. Split by repository so it is tested on projects it never saw. |
| How well does it work? | Held-out test: F1 0.63 → 0.94, false alarms 458 → 35 per 1,000. On 31,667 real values: 1,349 alarms → 10, and 6 of those look like real keys. About 20 microseconds per value. |
| What is the real-world problem? | An alarm that is nearly always wrong gets ignored, so a real secret gets ignored too. |
| What are the limits? | The training secrets are generated, not leaked; real-data precision rests on a handful of values; 64-character hex keys look like hashes. |
| Can we check it ourselves? | `cargo test --test ml_secret_test`, `python3 ml/secrets/evaluate.py`, and the exam on the Proof tab. |
| Where is the code? | `src/auditors/secret_model.rs` (runs it), `ml/secrets/train.py` (trains it), `ml/secrets/training_curve.py` (training history). |
