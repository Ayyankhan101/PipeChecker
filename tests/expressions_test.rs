//! PC033 (an expression reads a name that does not exist), PC034 (an `if:` that is always true) and the misspelled job
//! and step keys of PC026.

use pipechecker::models::Provider;
use pipechecker::{audit_content, auditors, parsers, AuditOptions, Issue, Severity};

fn issues(yaml: &str, code: &str) -> Vec<Issue> {
    audit_content(yaml, AuditOptions::default())
        .unwrap()
        .issues
        .into_iter()
        .filter(|i| i.rule_code == Some(code))
        .collect()
}

/// `(line, message)` of every finding of this rule.
fn found(yaml: &str, code: &str) -> Vec<(usize, String)> {
    issues(yaml, code)
        .into_iter()
        .map(|i| (i.location.map_or(0, |l| l.line), i.message))
        .collect()
}

/// A workflow with one job `build`, whose lines after `runs-on:` are `rest`. The first line of `rest` is line 5.
fn job(rest: &str) -> String {
    format!("on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n{rest}")
}

#[test]
fn a_step_that_does_not_exist_is_reported_on_the_line_that_reads_it() {
    let yaml = job("    steps:\n      - id: meta\n        run: echo a=b >> $GITHUB_OUTPUT\n      - run: echo ${{ steps.meta.outputs.a }}\n      - run: |\n          echo start\n          echo ${{ steps.mata.outputs.a }}\n");
    let all = issues(&yaml, "PC033");
    assert_eq!(all.len(), 1, "{all:?}");
    assert_eq!(all[0].severity, Severity::Warning);
    assert_eq!(
        all[0].message,
        "Job 'build' reads 'steps.mata', but no step in this job has that id"
    );
    let at = all[0].location.as_ref().unwrap();
    assert_eq!((at.line, at.job.as_deref()), (11, Some("build")));
    let advice = all[0].suggestion.as_deref().unwrap();
    assert!(
        advice.contains("empty") && advice.contains("meta"),
        "{advice}"
    );
}

#[test]
fn a_step_id_matches_in_any_letter_case_and_inside_a_parallel_group() {
    let yaml = job("    outputs:\n      a: ${{ steps.Inner.outputs.a }}\n    steps:\n      - id: Meta\n        run: echo\n      - parallel:\n          - id: inner\n            run: echo\n          - run: echo ${{ steps.META.outcome }}\n");
    assert_eq!(found(&yaml, "PC033"), []);
}

#[test]
fn a_step_of_another_job_does_not_count() {
    let yaml = "on: push\njobs:\n  a:\n    runs-on: x\n    steps:\n      - id: one\n        run: echo\n  b:\n    runs-on: x\n    steps:\n      - run: echo ${{ steps.one.outcome }}\n";
    assert_eq!(
        found(yaml, "PC033"),
        [(
            11,
            "Job 'b' reads 'steps.one', but no step in this job has that id".to_string()
        )]
    );
}

#[test]
fn a_job_can_read_only_the_jobs_it_needs() {
    let yaml = "on: push\njobs:\n  setup:\n    runs-on: x\n    steps:\n      - run: echo\n  mid:\n    needs: setup\n    runs-on: x\n    if: needs.Setup.result == 'success'\n    steps:\n      - run: echo\n  last:\n    needs: [setup]\n    runs-on: x\n    if: ${{ needs.setup.result && needs.mid.outputs.src == 'true' }}\n    steps:\n      - run: echo ${{ needs.gone.result }}\n";
    assert_eq!(
        found(yaml, "PC033"),
        [
            (
                16,
                "Job 'last' reads 'needs.mid', but 'mid' is not in its 'needs:'".to_string()
            ),
            (
                18,
                "Job 'last' reads 'needs.gone', but there is no job with that name".to_string()
            ),
        ]
    );
}

/// GitHub's documentation says that only the jobs in `needs:` itself can be read. Its runs say otherwise: in
/// electron/electron (`build.yml`, run 53014241114) `linux-gn-check` needs only `checkout-linux`, its `if:` reads
/// `needs.setup.outputs.src == 'true'`, and it ran.
#[test]
fn a_job_that_is_needed_by_a_needed_job_can_be_read() {
    let yaml = "on: push\njobs:\n  setup:\n    runs-on: x\n    steps:\n      - run: echo\n  checkout:\n    needs: Setup\n    runs-on: x\n    steps:\n      - run: echo\n  siso:\n    needs: [checkout]\n    runs-on: x\n    steps:\n      - run: echo\n  check:\n    needs: siso\n    runs-on: x\n    if: ${{ needs.setup.outputs.src == 'true' }}\n    steps:\n      - run: echo\n";
    assert_eq!(found(yaml, "PC033"), []);
}

/// The advice lists the jobs in the order they are found: the job's own `needs:` first, then the needs of those, and
/// each once, also in a diamond, in a cycle, and when two ids differ only in letter case.
#[test]
fn the_jobs_a_job_can_read_are_listed_from_near_to_far() {
    let jobs = |needs: &[(&str, &str)]| {
        let mut yaml = "on: push\njobs:\n".to_string();
        for (id, needs) in needs {
            yaml += &format!(
                "  {id}:\n    needs: [{needs}]\n    runs-on: x\n    steps:\n      - run: echo\n"
            );
        }
        yaml + "      - run: echo ${{ needs.gone.result }}\n"
    };
    let listed = |yaml: &str| issues(yaml, "PC033")[0].suggestion.clone().unwrap();

    let diamond = jobs(&[("a", ""), ("c", "a"), ("b", "a"), ("d", "b, c")]);
    let cycle = jobs(&[("a", "c"), ("b", "a"), ("c", "b")]);
    let two_cases = jobs(&[
        ("x", ""),
        ("y", ""),
        ("Mid", "x"),
        ("mid", "y"),
        ("z", "MID"),
    ]);
    assert!(listed(&diamond).ends_with("Jobs it can read: b, c, a."));
    assert!(listed(&cycle).ends_with("Jobs it can read: b, a, c."));
    assert!(listed(&two_cases).ends_with("Jobs it can read: mid, x, y."));
}

/// Looking through all the jobs for every pair of jobs took half a minute here. The limit is far above what is needed
/// now, and only this check is timed.
#[test]
fn a_long_chain_of_needs_is_read_quickly() {
    let mut yaml = "on: push\njobs:\n".to_string();
    for n in 0..1000 {
        let needs = if n == 0 {
            String::new()
        } else {
            format!("    needs: job-{}\n", n - 1)
        };
        yaml += &format!("  job-{n}:\n{needs}    runs-on: x\n    steps:\n      - run: echo\n");
    }
    yaml += "      - run: echo ${{ needs.job-0.result }} ${{ needs.gone.result }}\n";
    let pipeline = parsers::parse(&yaml, Provider::GitHubActions).unwrap();
    let start = std::time::Instant::now();
    assert_eq!(auditors::expressions::audit(&pipeline).unwrap().len(), 1);
    let took = start.elapsed();
    assert!(took.as_secs() < 10, "took {took:?}");
}

#[test]
fn inputs_come_from_both_triggers_that_can_declare_them() {
    let declared = "on:\n  workflow_dispatch:\n    inputs:\n      dry-run:\n        type: boolean\n  workflow_call:\n    inputs:\n      tag:\n        type: string\n";
    let uses = "env:\n  TAG: ${{ inputs.tag }}\njobs:\n  a:\n    runs-on: x\n    steps:\n      - if: ${{ !inputs.DRY-RUN }}\n        run: echo ${{ github.event.inputs.other }} ${{ my-inputs.other }}\n";
    assert_eq!(found(&format!("{declared}{uses}"), "PC033"), []);

    let all = issues(&format!("on: push\n{uses}"), "PC033");
    let seen: Vec<(usize, &str, Option<&str>)> = all
        .iter()
        .map(|i| {
            let at = i.location.as_ref().unwrap();
            (at.line, i.message.as_str(), at.job.as_deref())
        })
        .collect();
    assert_eq!(
        seen,
        [
            (
                3,
                "The workflow reads 'inputs.tag', but declares no input with that name",
                None
            ),
            (
                8,
                "Job 'a' reads 'inputs.dry-run', but the workflow declares no input with that name",
                Some("a")
            ),
        ]
    );
}

#[test]
fn only_a_real_reference_counts() {
    for line in [
        "echo steps.gone.outputs.a needs.gone.result inputs.gone",
        "echo ${{ 'steps.gone.outputs.a' }} ${{ contains('needs.gone and it''s inputs.gone', 'x') }}",
        "echo ${{ steps[matrix.id].outputs.a }} ${{ toJSON(needs.*.result) }} ${{ toJSON(steps) }}",
        "echo ${{ matrix.steps.gone }} ${{ env.inputs }} ${{ github.event.inputs.gone }}",
        "echo ${{ matrix.gone }}",
    ] {
        let yaml = job(&format!("    steps:\n      - run: {line}\n"));
        assert_eq!(found(&yaml, "PC033"), [], "{line}");
    }
}

#[test]
fn a_condition_without_braces_is_read_too() {
    let yaml = job("    steps:\n      - if: steps.gone.outcome == 'success'\n        run: echo\n");
    assert_eq!(
        found(&yaml, "PC033"),
        [(
            6,
            "Job 'build' reads 'steps.gone', but no step in this job has that id".to_string()
        )]
    );
}

#[test]
fn a_name_is_reported_once_per_job() {
    let yaml = job("    steps:\n      - run: echo ${{ steps.gone.outcome }} ${{ steps.Gone.outputs.a }}\n      - run: echo ${{ steps.gone.outputs.b }}\n");
    assert_eq!(
        found(&yaml, "PC033"),
        [(
            6,
            "Job 'build' reads 'steps.gone', but no step in this job has that id".to_string()
        )]
    );
}

/// The same words outside `${{ }}` are text; the finding belongs on the line with the expression.
#[test]
fn a_line_that_only_mentions_the_name_does_not_take_the_finding() {
    let yaml = "on:\n  workflow_call:\n    inputs:\n      other:\n        description: also sets inputs.tag\n        type: string\nenv:\n  TAG: ${{ inputs.tag }}\njobs:\n  a:\n    runs-on: x\n    steps:\n      - run: echo see steps.gone\n      - run: echo ${{ steps.gone.outcome }}\n";
    let lines: Vec<usize> = found(yaml, "PC033").iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [8, 14]);
}

/// Odd files must give an answer, not a crash or an endless loop.
#[test]
fn odd_files_are_read_without_a_crash() {
    let circle = "on: push\njobs:\n  a:\n    needs: b\n    runs-on: x\n    steps:\n      - run: echo ${{ needs.a.result }} ${{ needs.gone.result }}\n  b:\n    needs: a\n    runs-on: x\n    steps:\n      - run: echo\n";
    assert_eq!(
        found(circle, "PC033"),
        [(
            7,
            "Job 'a' reads 'needs.gone', but there is no job with that name".to_string()
        )]
    );
    let odd = "on: push\njobs:\n  empty:\n  text: x\n  a:\n    runs-on: x\n    steps:\n      -\n      - just text\n      - parallel: x\n      - name: \u{e9}\u{4f60}\u{1f600} steps.\u{e9}\n        run: echo '\u{4f60}' ${{ steps.\u{4f60} }} ${{ steps.gone.outcome }}\n";
    assert_eq!(
        found(odd, "PC033"),
        [(
            12,
            "Job 'a' reads 'steps.gone', but no step in this job has that id".to_string()
        )]
    );
}

#[test]
fn text_outside_the_braces_makes_a_condition_always_true() {
    for condition in [
        "${{ github.ref == 'a' }} || ${{ github.ref == 'b' }}",
        "${{ github.ref }} == 'a'",
        "\"!${{ github.ref == 'a' }}\"",
    ] {
        let yaml = job(&format!(
            "    if: {condition}\n    steps:\n      - run: echo\n      - name: x\n        if: {condition}\n        run: echo\n"
        ));
        let all = issues(&yaml, "PC034");
        let lines: Vec<usize> = all
            .iter()
            .map(|i| i.location.as_ref().unwrap().line)
            .collect();
        assert_eq!(lines, [5, 9], "{condition}: {all:?}");
        assert!(all.iter().all(|i| i.severity == Severity::Warning));
        assert_eq!(
            all[0].message,
            "Job 'build' has an 'if:' that is always true: there is text outside '${{ }}'"
        );
        assert_eq!(
            all[1].message,
            "Job 'build' has a step with an 'if:' that is always true: there is text outside '${{ }}'"
        );
    }
}

#[test]
fn a_normal_condition_is_not_called_always_true() {
    for condition in [
        "${{ github.ref == 'a' }}",
        "github.ref == 'a' && always()",
        "${{ contains(github.ref, '}}') || github.ref == '${{' }}",
        "true",
        // no text outside, and empty when both values are
        "${{ github.head_ref }}${{ github.base_ref }}",
        // a line break at the end: three known files have it, and GitHub's answer is not proven
        "|\n      ${{ github.ref == 'a' }}",
    ] {
        let yaml = job(&format!(
            "    if: {condition}\n    steps:\n      - run: echo\n"
        ));
        assert_eq!(found(&yaml, "PC034"), [], "{condition}");
    }
}

#[test]
fn a_step_of_a_parallel_group_is_reported_on_its_own_line() {
    let yaml = job("    steps:\n      - parallel:\n          - if: ${{ github.ref == 'a' }}\n            run: |\n              - if: echo\n          # - a comment\n          - run: echo\n            env:\n              if: x\n            if: ${{ github.ref }} == 'b'\n      - parallel:\n        - if: ${{ github.ref }} == 'c'\n          run: echo\n        - nam: x\n          run: echo\n      - if: ${{ github.ref == 'd' }}\n        run: echo\n");
    let lines = |code| -> Vec<usize> { found(&yaml, code).iter().map(|(line, _)| *line).collect() };
    assert_eq!(lines("PC034"), [14, 16]);
    assert_eq!(lines("PC026"), [18]);
}

/// Written on one line, the steps have no lines of their own: the finding goes to the group, and not to a step or job
/// after it. The list may also start right under the `p` of `parallel:`.
#[test]
fn a_parallel_group_on_one_line_is_reported_on_that_line() {
    let wrong = "if: \"${{ github.ref }} == 'b'\"";
    let next = "      - if: ${{ github.ref == 'd' }}\n        run: echo\n";
    for (rest, line) in [
        (format!("      - parallel: [{{ run: echo, {wrong} }}]\n{next}"), 6),
        (format!("      - name: g\n        parallel: [{{ run: echo, {wrong} }}]\n        env:\n          if: x\n{next}"), 7),
        (format!("      - parallel: [{{ run: echo, {wrong} }}]\n  other:\n    if: true\n    runs-on: x\n    steps:\n{next}"), 6),
        (format!("      - name: g\n        parallel:\n        - {wrong}\n          run: echo\n{next}"), 8),
    ] {
        let yaml = job(&format!("    steps:\n{rest}"));
        let lines: Vec<usize> = found(&yaml, "PC034").iter().map(|(line, _)| *line).collect();
        assert_eq!(lines, [line], "{yaml}");
    }
    let yaml = job("    steps:\n      - parallel: [{ nam: x, run: echo }]\n      - nam: y\n        run: echo\n");
    let lines: Vec<usize> = found(&yaml, "PC026")
        .iter()
        .map(|(line, _)| *line)
        .collect();
    assert_eq!(lines, [6, 7]);
}

#[test]
fn a_key_one_letter_away_from_a_real_one_is_reported() {
    let yaml = job("    timeout-minute: 5\n    steps:\n      - run: echo\n        working_directory: x\n      - parallel:\n          - nam: x\n            run: echo\n");
    let all = issues(&yaml, "PC026");
    let seen: Vec<(usize, &Severity, &str)> = all
        .iter()
        .map(|i| {
            (
                i.location.as_ref().unwrap().line,
                &i.severity,
                i.message.as_str(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (
                5,
                &Severity::Warning,
                "Job 'build' has an unknown key 'timeout-minute': did you mean 'timeout-minutes'?"
            ),
            (
                8,
                &Severity::Warning,
                "Job 'build' has a step with an unknown key 'working_directory': did you mean 'working-directory'?"
            ),
            (
                10,
                &Severity::Warning,
                "Job 'build' has a step with an unknown key 'nam': did you mean 'name'?"
            ),
        ]
    );
}

#[test]
fn every_key_github_lists_is_known_and_a_key_further_away_is_left_alone() {
    let yaml = "on: push\njobs:\n  a:\n    name: x\n    permissions: {}\n    needs: []\n    if: true\n    runs-on: x\n    snapshot: x\n    environment: x\n    concurrency: x\n    cache-mode: read\n    outputs: {}\n    env: {}\n    defaults: {}\n    timeout-minutes: 5\n    strategy: {}\n    continue-on-error: true\n    container: node:20\n    services: {}\n    brand-new: x\n    Name: x\n    steps:\n      - id: a\n        if: true\n        name: x\n        uses: ./x\n        run: echo\n        working-directory: x\n        shell: bash\n        with: {}\n        env: {}\n        continue-on-error: true\n        timeout-minutes: 5\n        background: true\n        brand-new: x\n      - wait: a\n      - wait-all: true\n      - cancel: a\n      - parallel: []\n  b:\n    uses: ./x.yml\n    with: {}\n    secrets: inherit\n";
    assert_eq!(found(yaml, "PC026"), []);
}
