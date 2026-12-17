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
fn npm_resolve_is_dependency() {
    let e = why::explain(NPM);
    assert_eq!(e.kind, "dependency");
    assert!(e
        .lines
        .iter()
        .any(|(n, l)| *n == 3 && l.contains("ERESOLVE")));
    assert!(!e.hint.is_empty());
}

#[test]
fn download_timeout_is_network() {
    let e = why::explain("pip install x\nERROR: connect timed out while fetching index\n");
    assert_eq!(e.kind, "network");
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
    assert_eq!(e.lines, vec![(1, "error: could not compile `demo`".to_string())]);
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
    assert_eq!(v["lines"][0][0], 2);
}

#[test]
fn cli_missing_file_exits_2() {
    let (code, _) = run(&["why", "/no/such/log"], b"");
    assert_eq!(code, 2);
}
