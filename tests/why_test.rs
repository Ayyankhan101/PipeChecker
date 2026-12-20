//! `pipechecker why` on made-up logs.

use std::io::Write;
use std::process::{Command, Stdio};

use pipechecker::why::{self, clean::clean, Classifier};

const NPM: &str = "\
> demo@1.0.0 install
npm ERR! code ERESOLVE
npm ERR! ERESOLVE unable to resolve dependency tree
##[error]Process completed with exit code 1.
";

fn run(args: &[&str], stdin: &[u8]) -> (i32, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_pipechecker"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn clean_matches_golden() {
    let cases: serde_json::Value =
        serde_json::from_str(include_str!("data/why_clean_golden.json")).unwrap();
    for case in cases.as_array().unwrap() {
        let want: Vec<String> = serde_json::from_value(case["clean"].clone()).unwrap();
        assert_eq!(clean(case["raw"].as_str().unwrap()), want, "{case}");
    }
}

#[test]
fn npm_resolve_uses_the_dependency_diagnostic() {
    let e = why::explain(NPM);
    assert_eq!(e.kind, "dependency");
    assert_eq!(e.confidence, None);
    assert!(!e.unsure);
    assert!(e
        .lines
        .iter()
        .any(|(n, l)| *n == 3 && l.contains("ERESOLVE")));
    assert!(!e.hint.is_empty());
}

#[test]
fn low_confidence_reports_two_kinds() {
    let e = why::explain_with("Build request returned HTTP 429\n", Classifier::Linear);
    assert_eq!(e.kind, "dependency");
    assert!(e.unsure);
    assert_eq!(e.second.as_deref(), Some("lint"));
    assert!(e.to_string().starts_with("why: unsure (dependency"));
}

#[test]
fn transport_error_takes_precedence_over_install_step() {
    let raw = "##[group]Run npm ci\n##[endgroup]\nnpm error code EAI_AGAIN\n\
               ##[error]Process completed with exit code 1.\n";
    let e = why::explain(raw);
    assert_eq!(e.kind, "network");
    assert!(!e.unsure);
}

#[test]
fn transport_error_takes_precedence_over_resolver_wrapper() {
    let raw = "##[group]Run gradle build\n##[endgroup]\n\
               Could not resolve org.example:widget:1.0\n\
               Could not GET resource. Received status code 429 from server: Too Many Requests\n\
               ##[error]Process completed with exit code 1.\n";
    let e = why::explain(raw);
    assert_eq!(e.kind, "network");
    assert!(e.lines.iter().any(|(line, _)| *line == 4));
}

#[test]
fn failed_step_can_identify_test_without_an_assertion_in_the_excerpt() {
    let raw = "##[group]Run go test ./...\n##[endgroup]\nChecking output\n\
               ##[error]Process completed with exit code 1.\n";
    assert_eq!(why::explain(raw).kind, "test");
    let unsupported = why::explain_with("Run go test ./...\nChecking output\n", Classifier::Rules);
    assert!(unsupported.unsure);
}

#[test]
fn classification_uses_step_output_instead_of_echoed_commands() {
    let raw = "\
Complete job name: Integration Tests
##[group]Run bash ci.sh
  echo 'fatal: could not read username'
##[endgroup]
Backend internal error: exception during IR lowering
##[error]Process completed with exit code 1.
##[group]Run report-results
##[endgroup]
AssertionError: status marker missing
##[error]Process completed with exit code 1.
";
    let e = why::explain(raw);
    assert_eq!(e.kind, "build");
    assert!(e.lines.iter().any(|(line, _)| *line == 5));
}

#[test]
fn continued_step_does_not_mask_the_uncaught_failure() {
    let raw = "\
##[group]Run optional-check
##[endgroup]
fatal: could not read username
##[error]Process completed with exit code 1.
##[end-action id=optional;outcome=failure;conclusion=success;duration_ms=12]
##[group]Run validate
##[endgroup]
AssertionError: expected 4 records
##[end-action id=validate;outcome=failure;conclusion=failure;duration_ms=12]
test result: ok. 1 passed; 0 failed
";
    let e = why::explain(raw);
    assert_eq!(e.kind, "test");
    assert!(e.lines.iter().any(|(line, _)| *line == 8));
}

#[test]
fn early_step_cause_is_shown_after_long_output() {
    let raw = format!(
        "##[group]Run cargo test\n##[endgroup]\nerror[E0308]: mismatched types\n{}\
         ##[error]Process completed with exit code 101.\n",
        "error: wrapper output\n".repeat(3000)
    );
    let e = why::explain(&raw);
    assert_eq!(e.kind, "build");
    assert_eq!(e.lines[0].0, 3);
    assert_eq!(e.lines.len(), why::PICKED);
}

#[test]
fn cleanup_noise_does_not_hide_an_early_compiler_error() {
    let raw = format!(
        "error[E0425]: cannot find value `total` in this scope\n\
         error: could not compile `demo`\n{}{}\
         Error: Process completed with exit code 1.\n",
        "Uploading metadata\n".repeat(15),
        "error: could not remove temporary file\n".repeat(12),
    );
    let e = why::explain(&raw);
    assert_eq!(e.kind, "build");
    assert!(!e.unsure);
    assert_eq!(e.lines[0].0, 1);
    assert!(e.lines[0].1.contains("E0425"));
}

#[test]
fn workflow_outcome_explains_policy_failure_without_exit_footer() {
    let raw = "\
Complete job name: Unit Tests
##[group]Run validate-required-checks
  echo 'Could not resolve org.example:widget:1.0'
##[endgroup]
##[error]A required CI job did not pass: abandoned
Post job cleanup.
typo checker found an unrelated spelling error
";
    let result = why::explain(raw);
    assert_eq!(result.kind, "other");
    assert!(!result.unsure);
    assert!(result.lines.iter().any(|(number, _)| *number == 5));
}

#[test]
fn missing_test_container_is_a_dependency_failure() {
    let raw = "\
##[group]Run cargo test
##[endgroup]
Caused by: manifest for registry.example/test-database:99 not found
AssertionError: container setup failed
##[error]Process completed with exit code 1.
";
    let result = why::explain(raw);
    assert_eq!(result.kind, "dependency");
    assert!(!result.unsure);
}

#[test]
fn test_setup_transport_error_is_distinct_from_asserted_text() {
    let step = "##[group]Run pytest\n##[endgroup]\n";
    let exit = "##[error]Process completed with exit code 1.\n";
    let setup = format!("{step}Connection refused\nAssertionError: service setup failed\n{exit}");
    let assertion = format!("{step}AssertionError: expected 'Connection refused'\n{exit}");
    assert_eq!(why::explain(&setup).kind, "network");
    assert_eq!(why::explain(&assertion).kind, "test");
}

#[test]
fn learned_hybrid_can_override_a_job_name_but_keeps_transport_evidence() {
    let label = "Complete job name: Unit Tests\n##[group]Run ./ci/check\n##[endgroup]\n";
    let exit = "##[error]Process completed with exit code 1.\n";
    let approval = format!(
        "{label}Error: deployment gate refused promotion because approval is pending\n{exit}"
    );
    let result = why::explain(&approval);
    assert_eq!(why::explain_with(&approval, Classifier::Rules).kind, "test");
    assert_eq!(result.kind, "other");
    assert!(result.confidence.is_some());
    assert!(!result.unsure);
    let with_cleanup = format!(
        "{approval}Post job cleanup.\n{}",
        "error: cleanup report\n".repeat(16)
    );
    let result = why::explain(&with_cleanup);
    assert_eq!(result.kind, "other");
    assert!(result.lines.iter().any(|(line, _)| *line == 4));
    assert!(result.lines.iter().all(|(line, _)| *line <= 4));

    let download = format!("{label}error: download interrupted by HTTP 503\n{exit}");
    assert_eq!(why::explain(&download).kind, "network");
}

#[test]
fn learned_explanation_keeps_early_evidence_and_uses_the_footer_for_silent_steps() {
    let step = "##[group]Run ./ci/check\n##[endgroup]\n";
    let exit = "##[error]Process completed with exit code 1.\n";
    let wrapped = format!(
        "{step}Error: deployment gate refused promotion because approval is pending\n{}{exit}",
        "error: wrapper reported failure\n".repeat(15)
    );
    assert!(why::explain(&wrapped).lines.iter().any(|(i, _)| *i == 3));

    let silent = format!(
        "{step}{exit}Post job cleanup.\n{}",
        "error: cleanup report\n".repeat(16)
    );
    let result = why::explain(&silent);
    assert_eq!(result.lines.len(), 1);
    assert_eq!(result.lines[0].0, 3);
}

#[test]
fn typescript_eslint_warning_does_not_override_a_failed_test() {
    let step = "##[group]Run npm test\n##[endgroup]\n";
    let exit = "##[error]Process completed with exit code 1.\n";
    let warning = format!(
        "{step}  8:2  warning  Unused variable  @typescript-eslint/no-unused-vars\n\
         AssertionError: expected a result\n{exit}"
    );
    assert_eq!(why::explain(&warning).kind, "test");
    for severity in ["error", "Error:"] {
        let lint_error = format!(
            "{step}  8:2  {severity}  Unused variable  @typescript-eslint/no-unused-vars\n{exit}"
        );
        assert_eq!(why::explain(&lint_error).kind, "lint");
    }
}

#[test]
fn annotated_download_error_identifies_runner_transport() {
    let raw = "\
##[group]Run fetch-fixtures
##[endgroup]
##[error]fatal: unable to access upstream: The requested URL returned error: 503
Post job cleanup.
";
    assert_eq!(why::explain(raw).kind, "network");
}

#[test]
fn provisional_annotation_leaves_test_result_to_confirmed_failed_step() {
    let raw = "\
##[group]Run preflight
##[endgroup]
##[error]A required CI job did not pass: abandoned
##[end-action id=preflight;outcome=success;conclusion=success;duration_ms=4]
##[group]Run cargo test
##[endgroup]
AssertionError: expected one item
##[error]Process completed with exit code 1.
";
    assert_eq!(why::explain(raw).kind, "test");
}

#[test]
fn connection_timeout_is_network() {
    let e = why::explain("pip install x\nERROR: connect timed out while fetching index\n");
    assert_eq!(e.kind, "network");
    assert!(!e.unsure);
}

#[test]
fn gh_prefixed_log_matches_plain_log() {
    let gh: String = NPM
        .lines()
        .map(|l| format!("ci\tInstall\t2026-01-02T03:04:05.000Z {l}\n"))
        .collect();
    let (a, b) = (why::explain(NPM), why::explain(&gh));
    assert_eq!((a.kind, a.lines), (b.kind, b.lines));
}

#[test]
fn ansi_and_cr_are_removed() {
    let e = why::explain("10%\r\u{1b}[31merror: could not compile `demo`\u{1b}[0m\n");
    assert_eq!(e.kind, "build");
    assert_eq!(
        e.lines,
        vec![(1, "error: could not compile `demo`".to_string())]
    );
}

/// `gh run view --log-failed` writes the escape byte as the two characters `^[`.
const GH_CLIPPY: &str = "\
Lint\tRun cargo clippy\t2026-12-19T19:52:47.2766969Z ^[[1m^[[92m  Downloaded^[[0m quick-error v1.2.3
Lint\tRun cargo clippy\t2026-12-19T19:52:47.2960351Z ^[[1m^[[92m  Downloaded^[[0m thiserror v1.0.69
Lint\tRun cargo clippy\t2026-12-19T19:52:57.5494888Z ^[[1m^[[92m   Compiling^[[0m thiserror v1.0.69
Lint\tRun cargo clippy\t2026-12-19T19:52:57.5494888Z ^[[1m^[[92m   Compiling^[[0m thiserror-impl v1.0.69
Lint\tRun cargo clippy\t2026-12-19T19:53:01.9674901Z ^[[1m^[[92m    Checking^[[0m quick-error v1.2.3
Lint\tRun cargo clippy\t2026-12-19T19:53:02.3646069Z ^[[1m^[[92m    Checking^[[0m demo v0.7.0 (/home/runner/work/demo/demo)
Lint\tRun cargo clippy\t2026-12-19T19:53:04.3558489Z ^[[1m^[[91merror^[[0m^[[1m: using `chunks_exact` with a constant chunk size^[[0m
Lint\tRun cargo clippy\t2026-12-19T19:53:04.3558969Z   ^[[1m^[[94m--> ^[[0msrc/model.rs:80:10
Lint\tRun cargo clippy\t2026-12-19T19:53:04.5006983Z ^[[1m^[[91merror^[[0m: could not compile `demo` (lib) due to 1 previous error
Lint\tRun cargo clippy\t2026-12-19T19:53:06.3065809Z ##[error]Process completed with exit code 101.
";

#[test]
fn gh_caret_colour_codes_are_removed() {
    let lines = clean(GH_CLIPPY);
    assert_eq!(lines[0], "  Downloaded quick-error v1.2.3");
    assert_eq!(
        lines[6],
        "error: using `chunks_exact` with a constant chunk size"
    );
    assert!(lines.iter().all(|l| !l.contains("^[[")), "{lines:?}");
}

#[test]
fn package_names_with_error_in_them_are_not_failing_lines() {
    let e = why::explain(GH_CLIPPY);
    let numbers: Vec<usize> = e.lines.iter().map(|(n, _)| *n).collect();
    assert_eq!(numbers, vec![7, 9, 10], "{:?}", e.lines);
    assert_eq!(
        e.lines[0].1,
        "error: using `chunks_exact` with a constant chunk size"
    );
}

#[test]
fn empty_log_is_other_with_no_lines() {
    for raw in ["", "\n\n  \n"] {
        let e = why::explain(raw);
        assert_eq!(e.kind, "other");
        assert!(e.lines.is_empty());
        assert!(e.hint.contains("no failing line"));
    }
}

#[test]
fn passing_log_is_other() {
    let e = why::explain("running 5 tests\ntest result: ok. 5 passed; 0 failed\nDone.\n");
    assert_eq!(e.kind, "other");
    assert_eq!(e.confidence, None);
}

#[test]
fn successful_retry_clears_the_previous_failure() {
    let raw = "Attempt 1: error: connection reset by peer\n\
               Attempt 2: connected\n\
               Build succeeded\n";
    let e = why::explain(raw);
    assert_eq!(e.kind, "other");
    assert_eq!(e.confidence, None);
    assert!(!e.unsure);
    assert!(e.lines.is_empty());
    assert!(e.hint.contains("no failing line"));

    let failed_cleanup = format!(
        "error[E0425]: cannot find value `total` in this scope\n\
         Build succeeded\n{}{}Error: Process completed with exit code 1.\n",
        "Uploading metadata\n".repeat(15),
        "error: could not remove temporary file\n".repeat(12),
    );
    let e = why::explain(&failed_cleanup);
    assert!(e.confidence.is_some());
    assert!(e
        .lines
        .iter()
        .any(|(_, line)| line.contains("temporary file")));
    assert!(e.lines.iter().all(|(n, _)| *n > 2));
}

#[test]
fn maven_build_success_with_its_footer_has_no_failure_diagnosis() {
    let raw = "[INFO] Tests run: 5, Failures: 0, Errors: 0, Skipped: 0\n\
               [INFO] ------------------------------------------------------------------------\n\
               [INFO] BUILD SUCCESS\n\
               [INFO] ------------------------------------------------------------------------\n\
               [INFO] Total time:  1.042 s\n\
               [INFO] Finished at: 2026-12-20T11:00:00Z\n\
               [INFO] ------------------------------------------------------------------------\n";
    let e = why::explain(raw);
    assert_eq!(e.kind, "other");
    assert_eq!(e.confidence, None);
    assert!(!e.unsure);
    assert!(e.lines.is_empty());
    assert!(e.hint.contains("no failing line"));

    let failed = why::explain(&format!(
        "{raw}[ERROR] compilation failed in a later step\n"
    ));
    assert_eq!(failed.kind, "build");
    assert!(failed.lines.iter().any(|(n, _)| *n == 8));
}

#[test]
fn passing_tests_do_not_hide_a_later_build_failure() {
    let e = why::explain("test result: ok. 5 passed; 0 failed\nerror: could not compile `café`\n");
    assert_eq!(e.kind, "build");
    assert!(!e.unsure);
    assert!(e.lines.iter().any(|(n, _)| *n == 2));
}

#[test]
fn success_marker_does_not_hide_later_output() {
    for suffix in [
        "Segmentation fault (core dumped)",
        "Killed",
        "process vanished",
    ] {
        let e = why::explain(&format!("build succeeded\n{suffix}\nDone.\n"));
        assert!(e.confidence.is_some(), "{suffix}");
        assert!(e.lines.iter().any(|(n, _)| *n == 2), "{suffix}");
    }
}

#[test]
fn no_failure_evidence_marks_a_result_unsure() {
    let e = why::explain("collected 5 tests\nchecking reported performance\n");
    assert!(e.unsure);
    assert!(e.second.is_some());
}

#[test]
fn non_utf8_and_huge_line_finish() {
    let mut log = vec![0xff, 0xfe, b'\n'];
    log.extend(std::iter::repeat_n(b'x', 1 << 20));
    log.extend(b" error: could not compile\nerror: could not compile `x`\n");
    let (code, out) = run(&["why", "-"], &log);
    assert_eq!(code, 0);
    assert!(out.starts_with("why: build"), "{out}");
    assert!(out.len() < 4000, "printed lines must be cut: {}", out.len());
}

#[test]
fn cli_reads_stdin_and_prints_json() {
    let (code, out) = run(&["why", "-", "--format", "json"], NPM.as_bytes());
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["kind"], "dependency");
    assert!(v["confidence"].is_null());
    assert_eq!(v["unsure"], false);
    assert_eq!(v["lines"][0][0], 2);
}

#[test]
fn cli_missing_file_exits_2() {
    let (code, _) = run(&["why", "/no/such/log"], b"");
    assert_eq!(code, 2);
}
