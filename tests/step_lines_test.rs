//! A finding about one step, or about one `env:` or `with:` entry, carries the line of that step or entry, not the
//! line of its job. GitLab CI and CircleCI findings keep the lines they always had.

#[cfg(feature = "app")]
use pipechecker::gui_report::build_report;
use pipechecker::{audit_content, AuditOptions, Config};
use proptest::prelude::*;

/// Lines (sorted) of the findings with `code`, after the default config's levels are applied the way the command
/// line applies them, so a rule that is off by default is not in the list.
fn at(yaml: &str, code: &str) -> Vec<usize> {
    at_with(yaml, code, &Config::default())
}

fn at_with(yaml: &str, code: &str, config: &Config) -> Vec<usize> {
    let mut result = audit_content(yaml, AuditOptions::default()).unwrap();
    config.apply_levels(&mut result.issues);
    let mut lines: Vec<usize> = result
        .issues
        .iter()
        .filter(|i| i.rule_code == Some(code))
        .map(|i| i.location.as_ref().map_or(0, |l| l.line))
        .collect();
    lines.sort_unstable();
    lines
}

fn config(text: &str) -> Config {
    serde_yaml::from_str(text).unwrap()
}

/// 3 `TOP_PASSWORD`, 8 `JOB_PASSWORD`, 14 the unpinned action, 17 the `with:` password, 22 `STEP_PASSWORD`,
/// 23 an action on `@main`. Line 20 holds text that looks like a step but sits in a `run: |` block.
const WF: &str = "\
on: push
env:
  TOP_PASSWORD: K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge
jobs:
  build:
    runs-on: ubuntu-latest
    env:
      JOB_PASSWORD: K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge
    steps:
      - uses: actions/checkout@v4
      # a comment between steps

      - name: second
        uses: owner/unpinned
        with:
          registry: ghcr.io
          password: K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge
      - run: |
          echo one
          - uses: fake/step
        env:
          STEP_PASSWORD: K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge
      - uses: owner/tool@main
";

#[test]
fn an_unpinned_action_is_on_the_line_of_its_own_uses() {
    assert_eq!(at(WF, "PC009"), [14]);
}

#[test]
fn an_action_on_a_branch_is_on_the_line_of_its_own_step() {
    assert_eq!(at(WF, "PC031"), [23]);
}

#[test]
fn a_hardcoded_secret_is_on_the_line_of_its_own_entry() {
    // workflow env, job env, `with:` input of a step, env of a step
    assert_eq!(at(WF, "PC006"), [3, 8, 17, 22]);
}

// The dashboard report exists only with the `app` feature.
#[cfg(feature = "app")]
#[test]
fn the_dashboard_shows_the_line_of_a_workflow_env_secret_and_not_line_one() {
    let report = build_report(WF, "ci.yml", AuditOptions::default(), &Config::default()).unwrap();
    let line_of = |needle: &str| {
        report
            .issues
            .iter()
            .find(|i| i.code == Some("PC006") && i.message.contains(needle))
            .unwrap_or_else(|| panic!("no PC006 for {needle}"))
            .line
    };
    assert_eq!(line_of("'TOP_PASSWORD'"), 3);
    assert_eq!(line_of("env 'JOB_PASSWORD'"), 8);
    assert_eq!(line_of("input 'password'"), 17);
    assert_eq!(line_of("step env 'STEP_PASSWORD'"), 22);
}

#[test]
fn windows_line_endings_give_the_same_lines() {
    let windows = WF.replace('\n', "\r\n");
    for code in ["PC006", "PC009", "PC031"] {
        assert_eq!(at(&windows, code), at(WF, code), "{code}");
    }
    assert_eq!(at(&windows, "PC006"), [3, 8, 17, 22]);
}

#[test]
fn a_file_with_no_newline_at_the_end_gives_the_same_lines() {
    let trimmed = WF.trim_end_matches('\n');
    assert_eq!(at(trimmed, "PC009"), [14]);
    assert_eq!(at(trimmed, "PC031"), [23]);
}

#[test]
fn a_flow_style_steps_list_is_reported_on_its_job_and_does_not_panic() {
    let yaml = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps: [{uses: owner/unpinned}]\n";
    // no line of its own to give, so the job's line; never outside the file
    assert_eq!(at(yaml, "PC009"), [3]);
}

#[test]
fn a_yaml_alias_step_is_reported_on_its_own_list_item() {
    let yaml = "on: push\njobs:\n  build:\n    steps:\n      - &co\n        uses: owner/unpinned\n      - *co\n";
    // the first step has the action on line 6; the alias has no key of its own, so its item line, 7
    assert_eq!(at(yaml, "PC009"), [6, 7]);
}

#[test]
fn a_job_named_like_a_trigger_gets_its_own_lines() {
    let yaml = "on:\n  release:\n    types: [published]\njobs:\n  release:\n    steps:\n      - uses: owner/a1\n      - uses: owner/a2\n";
    assert_eq!(at(yaml, "PC009"), [7, 8]);
    // job-level findings land on the job (here its `steps:` line), not on the trigger
    assert_eq!(at(yaml, "PC011"), [6]);
}

#[test]
fn a_job_whose_id_starts_another_gets_its_own_lines() {
    let yaml = "on: push\njobs:\n  build-docs:\n    steps:\n      - uses: owner/d1\n  build:\n    steps:\n      - uses: owner/b1\n      - uses: owner/b2\n";
    assert_eq!(at(yaml, "PC009"), [5, 8, 9]);
}

#[test]
fn two_jobs_at_two_indents_each_get_their_own_lines() {
    let yaml = "on: push\njobs:\n  one:\n    steps:\n      - uses: owner/a1\n      - uses: owner/a2\n  two:\n    steps:\n    - uses: owner/b1\n    - uses: owner/b2\n";
    assert_eq!(at(yaml, "PC009"), [5, 6, 9, 10]);
}

#[test]
fn a_step_list_item_of_a_lone_dash_is_reported_on_its_key() {
    let yaml = "on: push\njobs:\n  build:\n    steps:\n      -\n        uses: owner/a1\n      - # note\n        name: second\n        uses: owner/a2\n";
    assert_eq!(at(yaml, "PC009"), [6, 9]);
}

// ---- every call site: the line of the key the finding is about ----

/// One finding of each kind that sits on a step.
const KINDS: &str = "\
on: pull_request_target
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: actions/checkout@v4
        with:
          ref: ${{ github.event.pull_request.head.sha }}
      - name: set output
        run: echo \"::set-output name=x::1\"
      - run: echo \"${{ github.event.issue.title }}\" ${{ env.NOT_DECLARED }}
      - uses: actions/cache@v4
        with:
          path: target
          key: static
      - uses: actions/upload-artifact@v4
        with:
          name: out
      - uses: actions/github-script@v7
        with:
          script: |
            return \"${{ github.event.pull_request.title }}\";
      - uses: actions/checkout@v2
";

#[test]
fn the_other_step_checks_report_the_line_of_their_own_step() {
    // PC023: the checkout of the pull request's code (its `uses:` line)
    assert_eq!(at(KINDS, "PC023"), [7]);
    // PC019: `set-output` (its `run:` line, second key of its step) and the old checkout (its step)
    assert_eq!(at(KINDS, "PC019"), [11, 24]);
    // PC029: the `run:` line, and the `script:` line of github-script
    assert_eq!(at(KINDS, "PC029"), [12, 22]);
    // PC008: undeclared env var in a `run:`
    assert_eq!(at(KINDS, "PC008"), [12]);
    // PC017 and PC018 report the line of the action
    assert_eq!(at(KINDS, "PC017"), [13]);
    assert_eq!(at(KINDS, "PC018"), [17]);
}

#[test]
fn the_checkout_credentials_finding_is_on_the_checkout_that_sets_nothing() {
    let on = config("rules:\n  PC030: info\n");
    let yaml = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: make\n      - name: out\n        uses: actions/checkout@v4\n      - run: make test\n";
    assert_eq!(at_with(yaml, "PC030", &on), [8]);
}

#[test]
fn a_secret_reference_in_a_run_or_a_with_is_on_its_own_line() {
    let on = config("rules:\n  PC007: info\n");
    let yaml = "on: push\njobs:\n  build:\n    steps:\n      - run: echo ${{ secrets.ONE }}\n      - uses: owner/a@v1\n        with:\n          t: ${{ secrets.TWO }}\n";
    assert_eq!(at_with(yaml, "PC007", &on), [5, 7]);
}

// ---- GitLab CI and CircleCI keep the lines they have today ----

fn fixture(path: &str) -> String {
    std::fs::read_to_string(format!("{}/{path}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

fn code_lines(path: &str) -> Vec<(String, usize)> {
    code_lines_of(&fixture(path))
}

fn code_lines_of(yaml: &str) -> Vec<(String, usize)> {
    let mut result = audit_content(yaml, AuditOptions::default()).unwrap();
    Config::default().apply_levels(&mut result.issues);
    let mut found: Vec<(String, usize)> = result
        .issues
        .iter()
        .map(|i| {
            (
                i.rule_code.unwrap_or("").to_string(),
                i.location.as_ref().map_or(0, |l| l.line),
            )
        })
        .collect();
    found.sort();
    found
}

fn expected(list: &[(&str, usize)]) -> Vec<(String, usize)> {
    list.iter().map(|(c, l)| (c.to_string(), *l)).collect()
}

// The lists below were recorded with the 0.7.5 development build before this change (commit 9e4b32a).

#[test]
fn gitlab_findings_keep_their_lines() {
    assert_eq!(
        code_lines("tests/fixtures/gitlab/secrets.yml"),
        expected(&[("PC006", 0), ("PC006", 10), ("PC011", 10)])
    );
    assert_eq!(
        code_lines("tests/fixtures/gitlab/hidden_jobs.yml"),
        expected(&[("PC011", 15), ("PC011", 21)])
    );
    assert_eq!(
        code_lines("tests/fixtures/gitlab/valid.yml"),
        expected(&[("PC011", 6), ("PC011", 11), ("PC011", 17)])
    );
    assert_eq!(
        code_lines("tests/fixtures/gitlab/extends.yml"),
        expected(&[("PC011", 16), ("PC011", 22)])
    );
}

#[test]
fn circleci_findings_keep_their_lines() {
    assert_eq!(
        code_lines("tests/fixtures/circleci/secrets.yml"),
        expected(&[("PC006", 5)])
    );
    assert_eq!(
        code_lines("tests/fixtures/circleci/valid.yml"),
        expected(&[])
    );
}

// ---- ignore comments follow the new line ----

#[test]
fn a_job_level_ignore_comment_silences_every_pc009_of_the_job() {
    let yaml = "on: push\njobs:\n  # pipechecker: ignore PC009\n  build:\n    steps:\n      - uses: owner/a1\n      - uses: owner/a2\n  other:\n    steps:\n      - uses: owner/a3\n";
    assert_eq!(at(yaml, "PC009"), [10]);
}

#[test]
fn a_comment_directly_above_a_step_silences_that_steps_finding_only() {
    let yaml = "on: push\njobs:\n  build:\n    steps:\n      - uses: owner/a1\n      # pipechecker: ignore PC009\n      - uses: owner/a2\n      - uses: owner/a3\n";
    assert_eq!(at(yaml, "PC009"), [5, 8]);
    // a comment further up, with a step in between, does not reach it
    let yaml = "on: push\njobs:\n  build:\n    steps:\n      # pipechecker: ignore PC009\n      - uses: owner/a1\n      - uses: owner/a2\n";
    assert_eq!(at(yaml, "PC009"), [7]);
    // a comment for another code does not silence it
    let yaml = "on: push\njobs:\n  build:\n    steps:\n      # pipechecker: ignore PC011\n      - uses: owner/a1\n";
    assert_eq!(at(yaml, "PC009"), [6]);
}

#[test]
fn a_comment_at_the_end_of_the_line_silences_that_steps_finding() {
    let yaml = "on: push\njobs:\n  build:\n    steps:\n      - uses: owner/a1 # pipechecker: ignore PC009\n      - uses: owner/a2\n";
    assert_eq!(at(yaml, "PC009"), [6]);
}

#[test]
fn for_a_step_that_starts_with_a_name_the_comment_goes_on_the_finding_or_above_the_step() {
    // the finding is on the `uses:` line, so a comment right above that line silences it
    let on_uses = "on: push\njobs:\n  build:\n    steps:\n      - name: first\n        # pipechecker: ignore PC009\n        uses: owner/a1\n";
    assert_eq!(at(on_uses, "PC009"), Vec::<usize>::new());
    // above the `- name:` line, the first line of the step, it silences the step's findings too
    let above_name = "on: push\njobs:\n  build:\n    steps:\n      # pipechecker: ignore PC009\n      - name: first\n        uses: owner/a1\n";
    assert_eq!(at(above_name, "PC009"), Vec::<usize>::new());
}

// ---- an ignore comment on a step's first line, or above it, silences the step ----

const SECRET: &str = "K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge";

/// Job `build` with `steps:` on line 6, so the first line of `steps` is line 7. Every line gets its own `\n`.
fn job(steps: &[&str]) -> String {
    let mut yaml = String::from(
        "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    steps:\n",
    );
    for line in steps {
        yaml.push_str(line);
        yaml.push('\n');
    }
    yaml
}

/// The same text with the comment marker broken: same lines, nothing silenced.
fn muted(yaml: &str) -> String {
    yaml.replace("pipechecker:", "nothing:")
}

/// The findings of `code` without the comment (so the test knows what is there) and with it.
fn before_and_after(yaml: &str, code: &str) -> (Vec<usize>, Vec<usize>) {
    (at(&muted(yaml), code), at(yaml, code))
}

#[test]
fn a_comment_above_a_step_silences_the_finding_on_its_run_line() {
    let yaml = job(&[
        "      # pipechecker: ignore PC008",
        "      - name: build",
        "        run: echo ${{ env.NOT_DECLARED }}",
    ]);
    assert_eq!(before_and_after(&yaml, "PC008"), (vec![9], vec![]));
}

#[test]
fn a_comment_above_a_step_silences_the_finding_on_a_with_entry_and_on_an_env_entry() {
    let with = job(&[
        "      # pipechecker: ignore PC006",
        "      - name: login",
        "        uses: owner/a@v1",
        "        with:",
        &format!("          password: {SECRET}"),
    ]);
    assert_eq!(before_and_after(&with, "PC006"), (vec![11], vec![]));
    let env = job(&[
        "      # pipechecker: ignore PC006",
        "      - name: deploy",
        "        run: echo hi",
        "        env:",
        &format!("          STEP_PASSWORD: {SECRET}"),
    ]);
    assert_eq!(before_and_after(&env, "PC006"), (vec![11], vec![]));
}

#[test]
fn a_comment_above_one_step_does_not_reach_another_step() {
    let first = job(&[
        "      # pipechecker: ignore PC009",
        "      - name: first",
        "        uses: owner/a1",
        "      - name: second",
        "        uses: owner/a2",
    ]);
    assert_eq!(before_and_after(&first, "PC009"), (vec![9, 11], vec![11]));
    // and not the step above it
    let second = job(&[
        "      - name: first",
        "        uses: owner/a1",
        "      # pipechecker: ignore PC009",
        "      - name: second",
        "        uses: owner/a2",
    ]);
    assert_eq!(before_and_after(&second, "PC009"), (vec![8, 11], vec![8]));
    // the `env:` entry of the second step is not covered by a comment above the first
    let env = job(&[
        "      # pipechecker: ignore PC006",
        "      - name: first",
        "        run: echo hi",
        "      - name: second",
        "        run: echo hi",
        "        env:",
        &format!("          STEP_PASSWORD: {SECRET}"),
    ]);
    assert_eq!(before_and_after(&env, "PC006"), (vec![13], vec![13]));
}

#[test]
fn the_comment_is_on_the_first_line_of_the_step_or_in_the_unbroken_comments_above_it() {
    // at the end of the `- name:` line
    let trailing = job(&[
        "      - name: first # pipechecker: ignore PC009",
        "        uses: owner/a1",
    ]);
    assert_eq!(before_and_after(&trailing, "PC009"), (vec![8], vec![]));
    // among several comment lines directly above
    let run = job(&[
        "      # why we do this",
        "      # pipechecker: ignore PC009",
        "      # and who owns it",
        "      - name: first",
        "        uses: owner/a1",
    ]);
    assert_eq!(before_and_after(&run, "PC009"), (vec![11], vec![]));
    // a blank line breaks the run
    let blank = job(&[
        "      # pipechecker: ignore PC009",
        "",
        "      - name: first",
        "        uses: owner/a1",
    ]);
    assert_eq!(before_and_after(&blank, "PC009"), (vec![10], vec![10]));
    // a comment above `steps:` is not above a step
    let above_steps = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    # pipechecker: ignore PC009\n    steps:\n      - name: first\n        uses: owner/a1\n";
    assert_eq!(before_and_after(above_steps, "PC009"), (vec![8], vec![8]));
}

#[test]
fn a_comment_for_another_code_silences_nothing_in_the_step() {
    let other = job(&[
        "      # pipechecker: ignore PC011",
        "      - name: first",
        "        uses: owner/a1",
    ]);
    assert_eq!(before_and_after(&other, "PC009"), (vec![9], vec![9]));
    // PC009 named, PC006 in the same step stays
    let same_step = job(&[
        "      # pipechecker: ignore PC009",
        "      - name: first",
        "        uses: owner/a1",
        "        with:",
        &format!("          password: {SECRET}"),
    ]);
    assert_eq!(before_and_after(&same_step, "PC009"), (vec![9], vec![]));
    assert_eq!(before_and_after(&same_step, "PC006"), (vec![11], vec![11]));
}

#[test]
fn the_older_places_for_a_comment_still_work() {
    // on the finding's own line, at the end of it
    let own = job(&[
        "      - name: first",
        "        uses: owner/a1 # pipechecker: ignore PC009",
        "      - name: second",
        "        uses: owner/a2",
    ]);
    assert_eq!(before_and_after(&own, "PC009"), (vec![8, 10], vec![10]));
    // right above the finding's line, inside the step
    let above = job(&[
        "      - name: first",
        "        # pipechecker: ignore PC009",
        "        uses: owner/a1",
        "      - name: second",
        "        uses: owner/a2",
    ]);
    assert_eq!(before_and_after(&above, "PC009"), (vec![9, 11], vec![11]));
    // above the job: every step of it
    let job_level = "on: push\njobs:\n  # pipechecker: ignore PC009\n  build:\n    steps:\n      - uses: owner/a1\n      - uses: owner/a2\n";
    assert_eq!(before_and_after(job_level, "PC009"), (vec![6, 7], vec![]));
    // the whole file
    let file = format!(
        "# pipechecker: ignore-file PC009\n{}",
        job(&["      - uses: owner/a1"])
    );
    assert_eq!(at(&file, "PC009"), Vec::<usize>::new());
}

#[test]
fn a_step_that_is_only_a_uses_line_is_silenced_with_its_with_entry() {
    let yaml = job(&[
        "      # pipechecker: ignore PC009, PC006",
        "      - uses: owner/a1",
        "        with:",
        &format!("          password: {SECRET}"),
        "      - uses: owner/a2",
    ]);
    // the `uses:` line is the first line of its step (silenced before this change too); the `with:` entry is new
    assert_eq!(before_and_after(&yaml, "PC009"), (vec![8, 11], vec![11]));
    assert_eq!(before_and_after(&yaml, "PC006"), (vec![10], vec![]));
    // one code named: the other finding of the step stays
    let one = yaml.replace("PC009, PC006", "PC006");
    assert_eq!(before_and_after(&one, "PC009"), (vec![8, 11], vec![8, 11]));
    assert_eq!(before_and_after(&one, "PC006"), (vec![10], vec![]));
}

#[test]
fn a_job_whose_steps_cannot_be_matched_to_lines_is_as_it_was() {
    // flow style: the finding is on the job, whatever comment is near
    let flow = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    # pipechecker: ignore PC009\n    steps: [{uses: owner/unpinned}]\n";
    assert_eq!(before_and_after(flow, "PC009"), (vec![3], vec![3]));
    // an alias: its findings are on the job; the written-out list next to it is matched as usual
    let alias = "on: push\njobs:\n  build:\n    steps: &s\n      # pipechecker: ignore PC031\n      - uses: owner/a1@main\n      - uses: owner/a2@main\n  again:\n    # pipechecker: ignore PC031\n    steps: *s\n";
    assert_eq!(
        before_and_after(alias, "PC031"),
        (vec![6, 7, 8, 8], vec![7, 8, 8])
    );
}

#[test]
fn circleci_and_gitlab_files_keep_the_findings_a_comment_above_a_step_does_not_silence() {
    // a checkout on Windows has \r\n line ends; the patterns below have \n
    let original = fixture("tests/fixtures/circleci/secrets.yml").replace("\r\n", "\n");
    let step = "      - run: ./deploy.sh\n";
    assert!(
        original.contains(step),
        "the circleci fixture has no deploy step"
    );
    let circleci = original.replace(
        step,
        "      # pipechecker: ignore PC006\n      - run: ./deploy.sh\n",
    );
    assert_eq!(code_lines_of(&circleci), expected(&[("PC006", 5)]));
    // a CircleCI finding that really is inside a step: PC008 is on the `run:` line, line 9, in the span of the one step.
    // The comment above that step (line 7) is not read as a step comment there, as before.
    let inside = "version: 2.1\njobs:\n  build:\n    docker:\n      - image: cimg/base:stable\n    steps:\n      # pipechecker: ignore PC008\n      -\n        run: echo ${{ env.NOT_DECLARED }}\nworkflows:\n  main:\n    jobs:\n      - build\n";
    assert_eq!(at(&muted(inside), "PC008"), [9]);
    assert_eq!(at(inside, "PC008"), [9]);
    let original = fixture("tests/fixtures/gitlab/secrets.yml").replace("\r\n", "\n");
    let item = "    - ./deploy.sh\n";
    assert!(
        original.contains(item),
        "the gitlab fixture has no script item"
    );
    let gitlab = original.replace(
        item,
        "    # pipechecker: ignore PC006, PC011\n    - ./deploy.sh\n",
    );
    assert_eq!(
        code_lines_of(&gitlab),
        expected(&[("PC006", 0), ("PC006", 10), ("PC011", 10)])
    );
}

#[test]
fn windows_line_endings_silence_the_same_findings() {
    let yaml = job(&[
        "      # pipechecker: ignore PC009",
        "      - name: first",
        "        uses: owner/a1",
        "        with:",
        &format!("          password: {SECRET}"),
        "      - name: second # pipechecker: ignore PC006",
        "        uses: owner/a2",
        "        with:",
        &format!("          password: {SECRET}"),
        "      - name: third",
        "        uses: owner/a3",
    ]);
    let windows = yaml.replace('\n', "\r\n");
    for code in ["PC006", "PC009"] {
        assert_eq!(at(&windows, code), at(&yaml, code), "{code}");
    }
    assert_eq!(at(&yaml, "PC009"), [13, 17]);
    assert_eq!(at(&yaml, "PC006"), [11]);
}

// ---- the lines of a step list are strictly increasing, one per step ----

/// One step of a generated list: does it start with a `name:` before its `uses:`, and what lies after it:
/// 0 nothing, 1 a blank line, 2 a comment, 3 a comment and a blank line.
fn step_text(k: usize, indent: usize, named: bool, gap: u8) -> String {
    let pad = " ".repeat(indent);
    let mut text = if named {
        format!("{pad}- name: step {k}\n{pad}  uses: owner/a{k}\n")
    } else {
        format!("{pad}- uses: owner/a{k}\n")
    };
    if gap == 1 || gap == 3 {
        text.push('\n');
    }
    if gap == 2 || gap == 3 {
        text.push_str(&format!("{pad}# a note after step {k}\n"));
    }
    text
}

proptest! {
    #[test]
    fn each_step_gets_its_own_line_in_order(
        steps in proptest::collection::vec((any::<bool>(), 0u8..4), 1..=8),
        indent in prop_oneof![Just(4usize), Just(6usize), Just(8usize)],
    ) {
        // `steps:` is at 4; the items are at the same indent or deeper
        let mut yaml = String::from("on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n");
        for (k, (named, gap)) in steps.iter().enumerate() {
            yaml.push_str(&step_text(k + 1, indent, *named, *gap));
        }
        let lines = at(&yaml, "PC009");
        prop_assert_eq!(lines.len(), steps.len(), "{}", yaml);
        prop_assert!(lines.windows(2).all(|w| w[0] < w[1]), "{:?}\n{}", lines, yaml);
        let source: Vec<&str> = yaml.lines().collect();
        for (k, line) in lines.iter().enumerate() {
            // the finding is on the `uses:` line of step k + 1, whatever comes before it in the step
            let text = source[line - 1].trim_start().trim_start_matches("- ");
            prop_assert_eq!(text, format!("uses: owner/a{}", k + 1), "{}", yaml);
        }
    }
}

// ---- fix round 1 ----

#[test]
fn a_steps_list_with_an_anchor_gets_the_real_step_lines() {
    let yaml = "on: push\njobs:\n  build:\n    steps: &build-steps\n      - uses: owner/a1@main\n      - uses: owner/a2@main\n  again:\n    steps: *build-steps\n";
    // the anchored list is written out under `steps:`, so both of its steps have a line of their own;
    // the job that only points at it with an alias has none to give, so its findings go to the job
    assert_eq!(at(yaml, "PC031"), [5, 6, 7, 7]);
    let commented = yaml.replace("&build-steps", "&build-steps # shared");
    assert_eq!(at(&commented, "PC031"), [5, 6, 7, 7]);
}

#[test]
fn a_folded_block_holding_a_list_item_does_not_shift_the_steps() {
    let yaml = "on: push\njobs:\n  build:\n    steps:\n      - run: >-\n          echo one\n          - uses: fake/step\n      - uses: owner/a1\n";
    assert_eq!(at(yaml, "PC009"), [8]);
}

#[test]
fn a_step_list_read_one_step_off_is_reported_on_its_job_and_not_on_another_step() {
    // the second `run:` is quoted over two lines and its end is less indented than the items, so the scanner ends the
    // list there and still counts three items: the same number as the parser, but the third is not `owner/real`
    let yaml = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: \"echo a\n      - uses: fake/x\"\n      - run: \"echo b\n    c\"\n      - uses: owner/real\n";
    assert_eq!(at(yaml, "PC009"), [3]);
}

#[test]
fn a_job_env_without_a_line_per_entry_is_reported_on_the_jobs_own_env_and_not_a_steps() {
    // the job's `env:` comes after the steps and is written in flow style
    let yaml = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: x\n        env:\n          OTHER: 1\n    env: {JOB_PASSWORD: K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge}\n";
    assert_eq!(at(yaml, "PC006"), [9]);
}

#[test]
fn a_quoted_env_key_is_reported_on_its_own_line() {
    let yaml = "on: push\nenv:\n  \"TOP_PASSWORD\": K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge\njobs:\n  build:\n    runs-on: ubuntu-latest\n    env:\n      'JOB_PASSWORD': K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge\n    steps:\n      - run: x\n        env:\n          \"STEP_PASSWORD\": K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge\n";
    assert_eq!(at(yaml, "PC006"), [3, 8, 12]);
}

#[test]
fn an_ignore_comment_above_a_job_named_like_a_trigger_reaches_that_job() {
    let above_job = "on:\n  release:\n    types: [published]\njobs:\n  # pipechecker: ignore PC011\n  release:\n    runs-on: ubuntu-latest\n    steps:\n      - run: make\n";
    assert!(at(above_job, "PC011").is_empty());
    // a comment above the trigger of that name is not about the job
    let above_trigger = "on:\n  # pipechecker: ignore PC011\n  release:\n    types: [published]\njobs:\n  release:\n    runs-on: ubuntu-latest\n    steps:\n      - run: make\n";
    assert_eq!(at(above_trigger, "PC011"), [8]);
}

#[test]
fn a_job_level_ignore_comment_behaves_as_before_in_gitlab_and_circleci_files() {
    // recorded with the build of 9e4b32a (before this task): the comment silences the job's findings, the rest stay
    // a checkout on Windows has \r\n line ends; the patterns below have \n
    let original = fixture("tests/fixtures/circleci/secrets.yml").replace("\r\n", "\n");
    let job = "  deploy:\n    docker:";
    assert!(
        original.contains(job),
        "the circleci fixture has no job `deploy`"
    );
    let circleci = original.replace(job, "  # pipechecker: ignore PC006\n  deploy:\n    docker:");
    assert_eq!(code_lines_of(&circleci), expected(&[]));
    let original = fixture("tests/fixtures/gitlab/secrets.yml").replace("\r\n", "\n");
    let job = "deploy_job:\n";
    assert!(
        original.contains(job),
        "the gitlab fixture has no job `deploy_job`"
    );
    let gitlab = original.replace(job, "# pipechecker: ignore PC006, PC011\ndeploy_job:\n");
    assert_eq!(code_lines_of(&gitlab), expected(&[("PC006", 0)]));
}
