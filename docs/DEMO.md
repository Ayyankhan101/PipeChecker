# Demo script: 10 minutes

**Goal:** show that a small neural network inside a real tool catches secrets better than the old rule, and prove it with live numbers.

## Before you start (2 minutes)
- Terminal window maximized (at least 100×34). Browser ready. Slides open.
- `pipechecker --version` prints a version. (If not: `npm install -g pipechecker`.)
- Double-click **`Run dashboard.command`** in the Desktop folder `PipeChecker-training-workflows`. The dashboard opens in your browser (press any key to skip the boot screen). If another dashboard is still running, this one picks the next free port and says so.
- Theme picker, top right of the dashboard: **Hacker** (default, green with rain, good for the opening), **Amber terminal**, **Projector (light)** if the room is bright or the projector washes out dark colours, and **Night**. The choice is remembered; the moon button (rain and scanlines) only shows in the two terminal themes.
- Backup if the laptop misbehaves: the slides, plus the replay page https://claude.ai/artifact/Rcpk8buaSr6etu5TPVtGms

## 1. Slides: the story (3 minutes)
Cover → Problem → Secret detector → How the brain works → Measured proof → Shipped.
Say: "PipeChecker is a Rust tool that finds mistakes in CI/CD pipelines. Its secret check used a name-based rule that shouted at harmless things. We replaced the judging part with a 64-neuron network trained on real workflows."

## 2. Live dashboard (5 minutes)
The dashboard follows the same story as the slides: **1 Why → 2 Try it → 3 Brain → 4 Proof**. Each screen starts with a short "in plain words" box you can read aloud. **Press ← and → to move between screens** (it also steps through the four Proof pages); you never need the mouse to move on. Anything technical is folded behind a **+** line: open it only if someone asks.

**1 Why.** Show the leak example, then the two numbers: the old alarm 1,349, the brain 10. Read the box.
**2 Try it.** Click **Choose a folder…**, pick any project on the Mac (it finds every YAML file under it) and the scan runs by itself: a beam over the file, then the findings and the brain's verdict on each value. Click a finding for the explanation. If asked about the job order or the 11 checks, open **Technical details**. Then open **one of the 3,302 real pipelines** (the fold under the file) and pick one marked **TEST**: the brain never saw that project while learning. Other examples are under **More examples**.
**3 Brain.** Click **Password**: 64 neurons vote (red = secret, green = harmless), 37%, alarm. Click **Commit hash**: quiet. **Reference**: skipped by an exact rule. Type your own value. **Show the maths** has the sum behind the score.
**4 Proof.** *It learned*: mistakes fall, accuracy on unseen data stays high; the jump is the second pass with the hardest cases counted six times. *It beats the old rule*: wrong alarms per 1,000 look-alikes 458 → 35; keys caught 85% → 93% (the test keys are built from public key formats, not leaked ones). F1 0.63 → 0.94 and ROC-AUC are under **More scores**. *Live exam*: 31 cases, old rule vs brain, one dot each; click the red dot on the brain row (its one miss is a 64-character hex key, which looks exactly like a hash: say so before they ask). *Code*: the real Rust and Python.
**Workbench** (optional): one click on a file shows findings and **Preview fix**; **Console** (folded) shows the real command being run, **Settings** has the options and rules.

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
| Why a neural network and not a simpler model? | We ran them on the same data (`python3 ml/secrets/baselines.py`). One number (entropy) gives F1 0.62. A linear model is close on F1 (0.94) but has twice the false alarms on look-alikes and misses more formats it never saw (0.82 against 0.89). Gradient-boosted trees do as well or slightly better (F1 0.97), so the network is not shown to beat every alternative: the hidden layer's non-linearity is what helps. We use the network because it is the concept the project studies, and it ships as a short dependency-free function and one small JSON file. |
| Why not a graph network for secrets? | A secret is one string, so there is no graph to use. The graph helped only on a rule that needs other jobs (F1 0.22 to 0.44); on single-job rules a plain MLP was best. |
| What is the real-world problem? | An alarm that is nearly always wrong gets ignored, so a real secret gets ignored too. |
| What are the limits? | The training secrets are generated, not leaked; real-data precision rests on a handful of values; 64-character hex keys look like hashes. |
| Can we check it ourselves? | `cargo test --test ml_secret_test`, `python3 ml/secrets/evaluate.py`, and the exam on the Proof tab. |
| Where is the code? | `src/auditors/secret_model.rs` (runs it), `ml/secrets/train.py` (trains it), `ml/secrets/training_curve.py` (training history). |
