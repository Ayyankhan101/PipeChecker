# PipeChecker in plain words

Before software reaches users, it goes down an assembly line of automatic steps: test, build, publish. A short text file describes that line. **PipeChecker reads that file first and points at the mistakes**, the way spell-check points at typos. It never runs your pipeline.

```bash
npm install -g pipechecker       # or: cargo install pipechecker
pipechecker                      # in your project folder
```

## Why it exists

The assembly line is called a *pipeline*. Services such as GitHub Actions, GitLab CI and CircleCI run it for you, and its instructions live in a file such as `.github/workflows/ci.yml`. Nobody reads that file as carefully as the code, so mistakes sit there for months. Three that PipeChecker catches:

| Mistake | Why it hurts |
|---|---|
| A step waits for a job that does not exist | The pipeline fails the moment it starts |
| A password is typed into the file | Anyone who can read the file can log in, and it stays in the history forever |
| A job has no time limit | A stuck step can run for hours on paid machines |

## How it works

1. **It finds and reads the file.** GitHub Actions, GitLab CI and CircleCI files are all understood. Name one file, a folder, or nothing at all, and it looks through the project.
2. **It draws a map of the jobs.** Each job is a box; when one job must wait for another, that is an arrow. The map is how it spots a missing job or a loop.

   ```
   build ──▶ test ──▶ deploy        deploy ──▶ tests (missing)
   a healthy map                    rule PC004: an arrow points at a job that does not exist
   ```

3. **It asks 28 simple questions.** Each is a rule with a code such as `PC004`: "does every job it waits for exist?", "is any action used without a version?". They cover structure, job order, secrets, repeatable builds, time and cost, and safety.
4. **For anything that might be a password, it asks a small neural network.** Simple filters first skip values that cannot be secrets (numbers, versions, references). A network of 64 tiny voters and a forest of 200 small decision trees judge the rest, and their scores are averaged. See below.
5. **It reports what, where and how to fix it.** Every finding has a plain message, a line number, a rule code and a suggested fix. *Errors* break or endanger the pipeline, *warnings* are risks, *info* is advice.

## See it work

This file has three obvious mistakes. The password value is shortened here on purpose:

```yaml
 1 name: Deploy
 2 on:
 3   push:
 4     branches: [main]
 5 jobs:
 6   build:
 7     runs-on: ubuntu-latest
 8     steps:
 9       - uses: actions/checkout@v3
10       - run: npm test
11   deploy:
12     runs-on: ubuntu-latest
13     needs: [build, tests]            # there is no job called "tests"
14     env:
15       DEPLOY_PASSWORD: Zx9Q…R4nT8    # a password written in the file
16     steps:
17       - uses: actions/checkout       # no version
18       - run: ./deploy.sh
```

`pipechecker deploy.yml` prints this, here in plain words (version 0.4.10, the real output ran on the full value):

| Level | Rule, line | What it means | Fix |
|---|---|---|---|
| Error | `PC004`, 13 | `deploy` waits for a job called `tests`, and there is none | Add a job with id `tests` or remove the dependency |
| Warning | `PC006`, 14 | `DEPLOY_PASSWORD` looks like a real password written into the file (the detector scored it 0.49) | Use repository secrets |
| Warning | `PC009`, 11 | `actions/checkout` has no version, so it can change under you | Add a version such as `@v7`, or a commit id |
| Warning | `PC014`, 7 and 12 | Neither job has a `permissions:` block, so each gets more access than it needs | `permissions: read-all` or specific scopes |
| Info | `PC011`, 8 and 16 | Neither job has a time limit | Add `timeout-minutes` |
| Info | `PC021` | No `concurrency` group, so runs can overlap | Add one to cancel outdated runs |

The tool points at the job or block that holds the problem, so a line number can sit one line above the exact word. The command exits with code **1** because there is an error: `0` means clean, `1` means a problem was found (a warning also counts with `--strict`; info never fails a run), and `2` means the tool could not do what you asked, for example a broken config file.

## What the neural network is for

A simple rule says "the name contains PASSWORD, so raise an alarm". That shouts at harmless things and misses real secrets with innocent names. The small network reads the **value** itself: the pieces it is made of, its shape (capitals, digits, symbols) and the words in the key. 64 tiny voters each lean toward "secret" or "harmless", and the votes add up to one score from 0 to 1. A forest of 200 small decision trees reads the same value and its score is averaged with the network's. It raises an alarm at 0.5 or more, or at 0.2 or more when the name also sounds secret.

On the same example file, only `DEPLOY_PASSWORD` raised an alarm. `GITHUB_TOKEN: ${{ github.token }}` is a reference, so an exact filter skips it. `RELEASE_COMMIT: 3f2a9c1d…` is a commit hash, which looks random but is public. `BUILD_NAME: release-candidate-7` scored low.

On 31,667 real values from about 3,300 public workflows the old rule raised 1,349 alarms and the detector raises 9. An alarm that is almost always wrong gets ignored, and then a real secret gets ignored too. Limits: it was trained on generated secrets, not leaked ones, and a 64-character hex key looks exactly like a hash. A password hidden in base64, a URL or a connection string is read too; one that is reversed, split or encrypted is not. Details, data and the comparison with simpler models are in the [secret detector notes](ML_SECRET_DETECTOR.md).

## How to use it

1. **Install it.** `npm install -g pipechecker` or `cargo install pipechecker`, then `pipechecker --version`.
2. **Run it in your project folder.** `pipechecker` checks every pipeline file it finds.
3. **Read what it says.** Start with the errors. `pipechecker --explain PC004` explains any rule.
4. **Fix, then run again.** `pipechecker --fix --fix-dry-run` previews the safe automatic fixes, and `pipechecker --fix` applies them.
5. **Make it automatic.** `pipechecker --install-hook` checks before each commit, or add the GitHub Action so every push and pull request is checked, with findings shown on the changed lines:

   ```yaml
   # .github/workflows/pipecheck.yml
   on: [push, pull_request]
   jobs:
     pipecheck:
       runs-on: ubuntu-latest
       steps:
         - uses: actions/checkout@v7
         - uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@v0.7.7
           with: { strict: "true" }
   ```

   The `@v0.7.7` at the end names a release, and that release is the PipeChecker version the check runs. It changes only when you change that line.

### Four ways to look at the same findings

| Command | What you get |
|---|---|
| `pipechecker` | A text report with line numbers and fixes |
| `pipechecker gui` | A browser dashboard on your own computer: pick a folder, see every pipeline's problems, its jobs as an animated graph, a terminal that runs the real command, and for every value that could be a password the old rule next to the neural network. Light and dark follow your system |
| `pipechecker tui` | A findings browser in the terminal: files, findings and the source around each one. It can preview a fix, silence a finding with a comment, record it in a baseline and open your editor at the line. Press `?` for the keys |
| `pipechecker hack` | An animated terminal scan with the job graph and the 64 neurons firing. It needs a terminal at least 100 by 34 |

### I want to…

| I want to… | Run |
|---|---|
| Check one file or a folder | `pipechecker ci.yml` · `pipechecker .github/workflows` |
| Check only files changed on this branch | `pipechecker --diff` |
| Fail on warnings too | `pipechecker --strict` |
| Run it inside a pipeline | `pipechecker --ci` (strict, quiet, JSON) |
| See findings on a pull request | `pipechecker --format github` |
| Re-check on every save | `pipechecker --watch` |
| Start a new pipeline from a template | `pipechecker --init --template node` |
| Explore a folder in a browser, with a real terminal | `pipechecker gui` |

## When it complains about things you accept

Put a `.pipecheckerrc.yml` in the project root (copy `.pipecheckerrc.example.yml`):

```yaml
ignore:
  - .github/workflows/old-*.yml
rules:
  PC011: warning                 # set one rule by its code: off, info, warning or error
  ml_secret_detection: true      # the learned detector for PC006
```

Silence one finding where it happens with a comment on the job's line or the line above it, `# pipechecker: ignore PC011`. In a GitHub Actions file, a comment on the first line of a step, or directly above it, works for that whole step. To adopt the tool on a project that already has findings, record them once and fail only on new ones:

```bash
pipechecker --all --write-baseline .pipechecker-baseline.json
pipechecker --all --strict --baseline .pipechecker-baseline.json
```

If a workflow has broken YAML when you record the baseline, nothing is written: the run stops with exit code 1 and your old baseline stays as it was. Fix the file and record it again.

A misspelled key in the config stops the run with exit code 2 and names the key, so a typo never hides a setting.

## Good to know

- It reads the file; it cannot know whether a step will pass, or whether a password it finds is real. It says "looks like a secret".
- GitHub Actions gets all 31 checks (PC007, PC030 and PC032 are off until you set them to a level). GitLab CI gets structure, job order, secrets and timeouts; CircleCI the same without timeouts.
- On 3,302 popular public workflows, 46% have at least one warning, mostly missing permissions and missing cancel settings, so a first run on an old project can be long. That is what the baseline is for.
- Supported files: `.github/workflows/*.yml`, `.gitlab-ci.yml`, `.circleci/config.yml`.

More: the [README](../README.md) (every rule, flag and setting; `pipechecker --help` lists all flags) · [Terminal UI](TUI_GUIDE.md) · [Secret detector](ML_SECRET_DETECTOR.md)
