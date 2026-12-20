//! `pipechecker why` on made-up logs.

use std::io::Write;
use std::process::{Command, Stdio};

use pipechecker::why::{self, clean::clean};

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
fn npm_resolve_shows_the_failing_line_with_a_model_score() {
    let e = why::explain(NPM);
    assert_eq!(e.kind, "lint"); // The frozen classifier misclassifies this synthetic log.
    assert!((e.confidence.unwrap() - 0.51446).abs() < 1e-5);
    assert!(e
        .lines
        .iter()
        .any(|(n, l)| *n == 3 && l.contains("ERESOLVE")));
    assert!(!e.hint.is_empty());
}

#[test]
fn low_confidence_reports_two_kinds() {
    let e = why::explain("Build request returned HTTP 429\n");
    assert_eq!(e.kind, "dependency");
    assert!(e.unsure);
    assert_eq!(e.second.as_deref(), Some("lint"));
    assert!(e.to_string().starts_with("why: unsure (dependency"));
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
fn passing_tests_do_not_hide_a_later_build_failure() {
    let e = why::explain("test result: ok. 5 passed; 0 failed\nerror: could not compile `café`\n");
    assert!(e.confidence.is_some());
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
    assert!(out.starts_with("why: unsure (build"), "{out}");
    assert!(out.len() < 4000, "printed lines must be cut: {}", out.len());
}

#[test]
fn cli_reads_stdin_and_prints_json() {
    let (code, out) = run(&["why", "-", "--format", "json"], NPM.as_bytes());
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["kind"], "lint");
    assert!((v["confidence"].as_f64().unwrap() - 0.51446).abs() < 1e-5);
    assert_eq!(v["unsure"], false);
    assert_eq!(v["lines"][0][0], 2);
}

#[test]
fn cli_missing_file_exits_2() {
    let (code, _) = run(&["why", "/no/such/log"], b"");
    assert_eq!(code, 2);
}
