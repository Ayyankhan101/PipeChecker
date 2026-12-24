# Demo script: 10 minutes

**Goal:** show that a small neural network inside a real tool catches secrets better than the old rule, and prove it with live numbers.

## Before you start (2 minutes)
- Terminal window maximized (at least 100×34). Browser ready. Slides open.
- `pipechecker --version` prints a version. (If not: `npm install -g pipechecker`.)
- Double-click **`Run dashboard.command`** in the folder `PipeChecker-Samples` in your home folder. The dashboard opens in your browser on that folder: 65 real public pipelines sorted by what each shows, plus 14 files we wrote (8 test pipelines and the 6 of `8-alarm-storm`; `README.md` and `INDEX.md` inside say what is where). If another dashboard is still running, this one picks the next free port and says so.
- The dashboard follows the system's light or dark setting; the half-moon button, top right, switches it. Use light if the room is bright.
- Backup if the laptop misbehaves: the slides.

## 1. Slides: the story (3 minutes)
Cover → Problem → Secret detector → How the brain works → Measured proof → Shipped.
Say: "PipeChecker is a Rust tool that finds mistakes in CI/CD pipelines. Its secret check used a name-based rule that shouted at harmless things. We replaced the judging part with a 64-neuron network and a forest of 200 small decision trees, trained on real workflows."

## 2. Live dashboard (5 minutes)
Everything is on one screen: pipelines on the left (worst first), the selected pipeline in the middle, problems and the secret check on the right, and a real terminal along the bottom. The strip on top gives the two numbers for the folder in view: how many values the old rule flags and how many the brain flags.

1. **The two numbers.** Read the strip for the whole folder. Then open **chatwoot · run_mfa_spec**: press `f` and type `run_mfa` to filter the list, then click it (or type `/file run_mfa`). It comes from a repository the brain never saw ("unseen by the brain").
2. **Secret check tab.** For every value that could be a password: the old rule's verdict next to the brain's, with the score and the reason. Here the old rule alarms 5 times and the brain 3, on test keys that look like real keys. Press **Real secret** or **Not a secret** to give your own verdict (kept as model features, never the value).
3. **Cried wolf.** Open a pipeline from `2-old-rule-cried-wolf` (type `/ls cried` to list them, then click one). The old rule alarmed on hashes and references the brain skips, and the reason is written under each value.
4. **Flow.** Open `alibaba · build-async-profiler` (folder `5-errors`): jobs as an animated graph, two dashed red boxes are jobs that do not exist, the badge on each box counts its problems. Click a job to see only its problems. Then `circular.yml` (folder `7-made-up-by-us`): the red arc is a circular wait.
5. **Terminal.** Every `$` line really ran `pipechecker` on the file you clicked. Click `[PC004]` in the output to run `--explain PC004`. Try `/problems`, `/secrets`, `/explain PC006`, or `/` to see all commands.
6. **Test a value.** Click **Password**: 64 neurons vote (red = secret, green = harmless). The network alone says 37%; with the forest the score is 20%, just over the bar for a name that sounds secret: alarm, marked unsure. **Why this score?** shades each character by what changes if it is removed. **Commit hash**: quiet. **Reference**: skipped by an exact rule. Type your own value.
7. **Evidence.** The honest limits first. Then 1,349 → 9 on 31,667 real values; the 31-case live exam (old rule 22 right, brain 30); the network half trained five times (F1 0.954 ± 0.002, so not a lucky run, and recall on unseen formats is the least stable number at 0.884 ± 0.020); a calibration chart; and the held-out table (F1 0.63 → 0.96, false alarms 458 → 18 per 1,000).
8. **Alarm storm (the loud one).** Six made-up pipelines in the folder `8-alarm-storm` (GitHub Actions, GitLab CI and CircleCI) are full of credential-shaped values. Press `f` and type `01-cloud`, `02-leaked`, `04-every`, `05-gitlab` or `06-circle` to open one. Together the brain raises 59 secret alarms, 58 of them scored 0.91 to 1.00 (the lowest is 0.83); every file also holds harmless values (versions, names) that it passes. `04-everything-wrong` adds two errors and a dozen other rule violations. Say plainly that every credential is a random string and that the values were chosen to be loud: short human-style passwords such as `ADMIN_PASSWORD` score only about 0.2 to 0.7, as `risky-password.yml` in `7-made-up-by-us` shows. The same six files sit in `~/Desktop/PipeChecker-alarm-storm`, which has its own `Run dashboard.command`.
9. **Big model → small model (optional, 1 minute).** Click **Experiment: big model → small model** in the header. Say first: "This is an experiment that `pipechecker why` does not use. The big model, the teacher, helped train the small one, and the big model is not in the program." Under **Pick a log**, choose **Teacher confident and right** (Alamofire, a log both trained on) or **Both right** (Nancy, new to both) when the audience should see the error in the excerpt; **Only the teacher right** shows no failure line. Press **▶ Replay**. If asked: this explanation is a recorded run and nothing in it runs live; the small model never reads the teacher's output; the big model's answers entered the training only through the mismatch score; neither model passed its quality check; `pipechecker why` uses fixed rules and simpler models; this big model never fed the secret detector.

   **Try it tab (builds newer than 0.7.3 only).** The released 0.7.3 does not have it, so present it from a `cargo build --release` of this source. That build still shows v0.7.3 in the header; say that the published 0.7.3 does not have this tab. There the small model is in the program, only for this tab. On **Run it**, click an example line: the small model answers it live, and the big model says it cannot read new text. Click a recorded log to see both models' answers. Then switch to **Teach it** and pick **jwilm/alacritty**, where the big model's answer is `build` and the expected answer is `dependency`. Drag the first slider under the table (its ends read **big model** and **expected answer**, and its number is the label weight) to the **big model** end (label weight 0) and press **Teach**: the practice model's bars move to the big model's answer while the mismatch score falls. Drag it to the **expected answer** end (label weight 1) and press **Teach** again: the practice model goes to the expected answer instead. Say plainly that this is a toy, 8 numbers you can watch standing in for the small model, and that training is the only time the big model passes anything to the small one.

## 3. Terminal (1 minute)
```bash
pipechecker hack
```
Press `→` to reach `demo:tangled` (a red loop) and `demo:risky` (neurons firing). `q` quits.

## Questions you will get
| Question | Answer |
|---|---|
| How does the brain work? | A multilayer perceptron: 1,792 hashed character pieces plus 14 numbers go in, 64 ReLU neurons vote, and their score is averaged with a forest of 200 small decision trees into one score from 0 to 1. `src/auditors/secret_model.rs` and `trees.rs` are the real Rust. |
| How was it trained? | The network in PyTorch and the forest in LightGBM, both exported as JSON and run by plain Rust. About 49,000 negatives (real workflow values plus look-alikes) and 10,000 positives from community credential formats. A second pass counts the 1,632 hardest negatives six times. Split by repository so it is tested on projects it never saw. |
| How well does it work? | Held-out test: F1 0.63 → 0.96, false alarms 458 → 18 per 1,000. On 31,667 real values: 1,349 alarms → 9, and 6 of those look like real keys. About 50 microseconds per value. |
| Why a neural network and not a simpler model? | We ran them on the same data (`python3 ml/secrets/baselines.py`). One number (entropy) gives F1 0.62. A linear model is close on F1 (0.94) but has twice the false alarms on look-alikes and misses more formats it never saw (0.82 against 0.89). Gradient-boosted trees do as well or slightly better (F1 0.97), so the network is not shown to beat every alternative: the hidden layer's non-linearity is what helps. We keep the network because it is the concept the project studies, and a forest now votes beside it, which did better on held-out data than the network alone. |
| Why not a graph network for secrets? | A secret is one string, so there is no graph to use. The graph helped only on a rule that needs other jobs (F1 0.22 to 0.44); on single-job rules a plain MLP was best. |
| What is the real-world problem? | An alarm that is nearly always wrong gets ignored, so a real secret gets ignored too. |
| What are the limits? | The training secrets are generated, not leaked; real-data precision rests on a handful of values; 64-character hex keys look like hashes. |
| Can we check it ourselves? | `cargo test --test ml_secret_test`, `python3 ml/secrets/evaluate.py`, and the live exam in the Evidence panel. |
| Where is the code? | `src/auditors/secret_model.rs` (runs it), `ml/secrets/train.py` (trains it), `ml/secrets/training_curve.py` (training history), `ml/secrets/seeds.py` (five runs). |
| Is the score a lucky run? | No. We trained the network five times: F1 0.954 ± 0.002 (range 0.952 to 0.957), and the shipped network ranks 4th of 5. Recall on formats never seen is the least stable number, 0.884 ± 0.020. These are network-alone numbers, not comparable with the policy table. |
| Can it learn from our corrections? | The **Real secret / Not a secret** buttons keep each verdict as model features (never the value) in `~/.pipechecker/feedback.jsonl`; `python3 ml/secrets/feedback.py` measures the brain against them and, with 50 or more, trains a candidate without touching the shipped weights. The public sample files were mostly in the training data, so label unseen files or your own projects for a fair number. |
| Is the dashboard calling the real tool? | Every `$` line in the terminal is a real `pipechecker` run. The folder-wide check uses the same engine inside the dashboard, and the `#` lines say so. |
