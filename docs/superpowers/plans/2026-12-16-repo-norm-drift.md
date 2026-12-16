# Repo-norm drift (PC030): gate first, then the rule

**Goal.** Flag a workflow that differs from its own folder in a way the folder's other workflows agree on, for example `actions/checkout@v3` in one file while eleven others use `@v4`. Fixed rules say the same thing to every repository. This rule learns each repository's own convention and reports only the exception.

**Why this is not the failed anomaly study.** `ml/anomaly.py` scored whole workflows against thousands of unrelated ones and measured size and rare words (see `ml/README.md`, "Anomaly detection"). This plan compares a workflow with its siblings in the same folder, on a short list of named policy attributes. It does not look at tokens, and it never compares across repositories.

**Note.** The code PC030 named in this document was never used for folder drift; PC030 shipped in 0.6.7 as a different, opt-in rule (checkout keeps the job token). A folder-drift rule would need a new code.

**Status.** Round 2 (A1 and A4, development half) met the pooled G2 bar (93.8% accidental) but A1 has 19 flagged findings against the minimum of 20, the controls were 100% accidental, and the review was one reviewer with disclosed deviations from the rubric; nothing ships, see `ml/README.md`. Round 1: gate G2 failed on 2026-12-16 (28.8% of flagged findings accidental against a 65% bar; near-miss controls 46%). The flat rule does not ship and no Rust was written; results in `ml/README.md` ("Does a workflow's own folder tell us which differences are mistakes?"). The gate below was committed before any result was computed.

## What is not new

Existing rules already catch the absolute version of several attributes, so a repo-norm version of them would only change ranking, not detection:

| Attribute | Existing rule |
| --- | --- |
| action not pinned | PC009 |
| missing `timeout-minutes` | PC011, PC025 |
| missing `permissions:` | PC014 |
| missing `concurrency:` | PC016, PC021 |
| deprecated action | PC019 |

PC030 therefore covers only drift that no fixed rule can see, because the right answer depends on the folder.

## Attributes (all must be policy, not role)

Each attribute is read from a workflow as a small set of (key, value) facts. A fact is compared only with the same key in sibling workflows.

| Id | Key | Value | Notes |
| --- | --- | --- | --- |
| A1 | `uses:` action name (`owner/name`) | major version, else the raw ref | local (`./`) and `docker://` uses are skipped |
| A2 | `setup-node`, `setup-python`, `setup-go`, `setup-java`, `setup-dotnet` input (`node-version` and so on) | literal value | skipped when the value is an expression or comes from a matrix |
| A3 | `runs-on` family (`ubuntu`, `windows`, `macos`) | literal label | compared only within one family; `*-latest` against a pinned image is the drift; matrix and expression values are skipped |
| A4 | `actions/checkout` input `persist-credentials` | `false` or absent | one direction only: flag a checkout that lacks `false` when the norm is `false`; never flag a file for being stricter than its folder |

Deliberately left out because they differ legitimately between CI, release and bot workflows: cache use, step counts, triggers, `environment:`, secrets used.

Role handling: a workflow whose only trigger is `workflow_call` is neither counted as a sibling for A3 nor flagged. A schedule-only workflow is counted and flagged like any other.

## The rule (baseline, written before any result)

For one workflow `w` and one (attribute, key) fact:

- Siblings are the other workflow files in the same directory. `w` never votes on itself.
- At least **4 distinct sibling files** must carry the same key.
- One value must be used by at least **80%** of those sibling files, and `w` must carry a different value.
- Then report one Info finding, PC030, at the line of the differing fact: "`actions/checkout` is `v3` here; 11 of 12 other workflows in this folder use `v4`".

Info level, GitHub Actions only, so the exit code never changes. Single-file audits and `audit_content` stay silent because they have no siblings. The multi-file entry points (CLI folder and `--all`, TUI, dashboard) call one library function over all files, so the three cannot drift apart.

## Gate

All numbers are fixed here, before any run.

**Data.** `ml/data/raw`: 3,413 workflows from 230 repositories. `ml/scrape.py` lists every workflow in each repository tree with no per-repository cap, so folder norms are the real ones. Repositories with fewer than 5 workflows stay silent by construction (4 siblings needed) and are excluded from every denominator below. The split is by repository, and no threshold is tuned on the evaluation half.

**G1, volume.** At most 8% of eligible workflows get any PC030 finding, and at most 12 findings per 100 eligible workflows. Counted separately per attribute; an attribute that alone breaks the budget is dropped, not tuned.

**G2, precision by blind hand review.** 80 flagged findings, sampled evenly across attributes and shuffled together with 80 unflagged facts from the same repositories that match the norm. The reviewer sees the workflow, the sibling values and nothing else, and marks "accidental drift worth a one-line fix", "deliberate", or "cannot tell". Amended before any run: a fact that matches the norm cannot be shown as a deviation, so the control is instead a **near miss**: a fact where the workflow differs from the plurality of at least 4 sibling files, but the plurality share is between 50% and 80%, so the rule stays silent. Pass: at least 65% of flagged findings are "accidental" and at most 35% of near-miss controls are marked "accidental" (the threshold has to separate the two groups, not only look plausible). Ties and "cannot tell" count against the rule. The labeller is the author, so a reviewer who did not write the rule should repeat 20 of them before release.

**G3, sanity only.** Replace one fact's value with a value taken from another repository's workflow, versus from a sibling of the same repository. The scorer must rank the other-repository value above the same-repository one at 0.9 or better. This passes by construction for any drift scorer, so it cannot count as evidence; it only catches bugs. It is the same shape of test the old anomaly study failed at about 0.5.

**G4, independent label (needs a crawl, ask first).** For flagged files, check the file's later commits in its own repository: did a later commit set the fact to the norm? That is a label the rule never saw. Pass: flagged facts converge at a clearly higher rate than unflagged facts that match the norm drifting the other way (same repository, same window), with a 95% interval that excludes equal rates. This is the only gate that can justify any model. It costs one commits-history request per flagged file, roughly a few hundred requests.

**ML step, only if G4 exists and the baseline passes.** A per-attribute prior: how often a deviation turns out to be deliberate, learned from G4 labels, used to raise the 80% bar for attributes where deviations are common. It ships only if it beats the flat 80% rule on held-out repositories by at least 5 points of precision at equal volume, over 5 seeds. If it does not, the flat rule ships and the study is written up as such.

**What counts as a failure.** If G1 or G2 fails, nothing ships and the result is written up in `ml/README.md` and `docs/ML_ROADMAP.md` like the earlier failed stages. If only G4 is unavailable, the flat rule can ship at Info with the claim limited to what G1 and G2 show.

## Plumbing the rule needs

- **Library:** one function over `&[(path, content)]` returning findings per file, not tied to `audit_file`. `audit_file` and `audit_content` are unchanged.
- **Baseline keys:** the finding message carries sibling counts. The baseline key must not include them, or adding one workflow invalidates every baselined PC030. Check `baseline::key` and test it.
- **Suppression:** `# pipechecker: ignore PC030` and the `.pipecheckerrc.yml` level work as for any rule.
- **TUI:** `S`, `s` and `f` re-audit one file and cannot reproduce a cross-file finding. On a PC030 finding they refuse with a clear message, as hidden findings already do, unless validation is made cross-file.
- **Docs:** `explain.rs`, the README rule table, the TUI guide, the changelog.

## Order of work

1. Commit this document (the gate).
2. `ml/norms.py`: extract the facts, apply the baseline rule leave-one-out, write `ml/results/repo_norms.json` with the G1 numbers and the review sample for G2.
3. Hand review (G2) and the sanity test (G3).
4. Stop and decide: ship the flat rule, ask for the G4 crawl, or write up the failure.
5. Only then Rust: library function, PC030, CLI/TUI/dashboard wiring, tests, docs. Release as 0.6.7.

## Round 2 (pre-registered 2026-12-16, after round 1 failed G2)

Round 1 result: 28.8% of flagged findings accidental against a 65% bar (`ml/README.md`). The evaluation half is spent, so round 2 runs on the **development half only** (87 eligible repositories, 1,866 eligible workflows, none of whose findings were reviewed). It keeps two attributes, A1 and A4, and changes the rule to remove the failure causes found in round 1. **One run, no edits to the rule or the numbers after seeing any result.** A bug found afterwards is disclosed and the run repeated, with both runs reported.

### Rule v2

Common to both attributes:
- Generated workflows are neither flagged nor counted as siblings: a file name ending in `.lock.yml` or `.generated.yml`, or a header (first 10 lines) matching `auto-generated`, `generated by` or `do not edit` (case-insensitive).
- Still at least 4 sibling files and an 80% share; repositories with fewer than 5 workflows stay silent.

**A1, action version (behind only).**
- A `uses: owner/name@ref` fact is a major version. `v4`, `4.1.0` and `v4.4.0` are major 4.
- A 40-hex SHA ref takes its major from a same-line comment such as `# v4.4.0`, else from the same repository's other lines that pin the same action at the same SHA with such a comment. A SHA with no resolvable comment is skipped.
- Branch or other non-version refs (`main`, `stable`, `master`) are skipped. Local and reusable-workflow uses are skipped. `dtolnay/rust-toolchain` is skipped as well: its ref names a toolchain (`1.100.1`), not an action version, which round 1 misread as major 1. (Added before any round-2 run.)
- The norm is the highest major carried by at least 80% of the siblings that use the action. The file is flagged only if the highest major it uses is **below** the norm. A file that is ahead of its siblings, or equal, is never flagged.

**A4, `persist-credentials`.**
- A file *needs credentials*, and is exempt as subject and as sibling, if it contains any of: `git push`, `git commit`, `git tag`, `git merge`, `git rebase`, `git cherry-pick`, `git am`, `gh pr create`, `gh release`, `git-auto-commit`, `create-pull-request`, `stefanzweifel`, `peter-evans`, `EndBug/add-and-commit`; a checkout with a `token:` or `ssh-key:` input or `persist-credentials: true`; or a `contents: write` or `write-all` permission.
- A non-exempt file's value is `false` if every checkout step sets `persist-credentials: false`, else `default`.
- The norm is `false` carried by at least 80% of at least 4 non-exempt, non-generated siblings. A non-exempt file with value `default` is flagged.

### Gate 2 (all numbers fixed here)

- **G1.** On the development half, at most 5% of eligible workflows flagged and at most 8 findings per 100, counted per attribute; an attribute that alone breaks the budget is dropped, not tuned.
- **G2.** Blind review of up to 30 flagged findings per attribute (all of them if fewer) plus the same number of near-miss controls per attribute (same logic, plurality share 50 to 80%), shuffled; the reviewer sees the file's values, the sibling value list and number of siblings, and a six-line excerpt, not the share and not the group. The rubric is `ml/results/repo_norms2_rubric.txt`, written and committed before the sample exists. Pass: at least 65% of all flagged findings accidental, pooled. An attribute with under 50% accidental, or with fewer than 20 flagged findings, does not ship. "Cannot tell" counts against the rule. The control rate is reported; if it is within 10 points of the flagged rate, the claim that the 80% bar matters is not made, but that does not block shipping on precision.
- **Not done in this round:** G4 (needs a crawl) and an independent second reviewer. A second reviewer must repeat 20 items before any release.
- **Fails:** if G1 or the pooled G2 fails, nothing ships, and the result is written up as round 1 was.
