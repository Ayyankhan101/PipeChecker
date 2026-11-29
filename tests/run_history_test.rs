//! End-to-end tests for PC025 (timeout far longer than observed run times) through the real binary.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

const WORKFLOW: &str = "on: push\npermissions: read-all\njobs:\n  build:\n    runs-on: ubuntu-latest\n    timeout-minutes: 360\n    steps:\n      - uses: actions/checkout@v4\n";

/// Cross-compiled test jobs run the test binary under emulation, but the freshly built `pipechecker` is a foreign-
/// architecture executable the host cannot start. These end-to-end tests then have nothing to run, so they skip.
fn binary_runs() -> bool {
    Command::new(env!("CARGO_BIN_EXE_pipechecker"))
        .arg("--version")
        .output()
        .map(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).contains("pipechecker"))
        .unwrap_or(false)
}

fn history(seconds: u64, n: usize) -> String {
    let run = format!(
        r#"{{"conclusion":"success","event":"push","attempt":1,"duration_seconds":{seconds}}}"#
    );
    format!("[{}]", vec![run; n].join(","))
}

fn setup(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pipechecker_rh_{}_{}", name, std::process::id()));
    fs::create_dir_all(dir.join(".github/workflows")).unwrap();
    fs::write(dir.join(".github/workflows/ci.yml"), WORKFLOW).unwrap();
    dir
}

fn run(dir: &PathBuf, args: &[&str]) -> (i32, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_pipechecker"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.code().unwrap_or(-1), text)
}

#[test]
fn flags_loose_timeout_when_history_is_given() {
    if !binary_runs() {
        eprintln!("skipped: the built binary cannot run on this host (cross-compiled target)");
        return;
    }
    let dir = setup("flag");
    fs::write(dir.join("h.json"), history(540, 30)).unwrap();
    let (_, text) = run(
        &dir,
        &[".github/workflows/ci.yml", "--run-history", "h.json"],
    );
    assert!(text.contains("PC025"), "{text}");
    assert!(text.contains("timeout-minutes: 30"), "{text}");
}

#[test]
fn silent_without_history_or_with_a_short_history() {
    if !binary_runs() {
        eprintln!("skipped: the built binary cannot run on this host (cross-compiled target)");
        return;
    }
    let dir = setup("silent");
    let (_, text) = run(&dir, &[".github/workflows/ci.yml"]);
    assert!(!text.contains("PC025"), "{text}");
    fs::write(dir.join("h.json"), history(540, 5)).unwrap();
    let (_, text) = run(
        &dir,
        &[".github/workflows/ci.yml", "--run-history", "h.json"],
    );
    assert!(!text.contains("PC025"), "{text}");
}

#[test]
fn keyed_history_applies_by_workflow_file_name() {
    if !binary_runs() {
        eprintln!("skipped: the built binary cannot run on this host (cross-compiled target)");
        return;
    }
    let dir = setup("keyed");
    let keyed = format!(r#"{{"ci.yml":{},"other.yml":[]}}"#, history(540, 30));
    fs::write(dir.join("h.json"), keyed).unwrap();
    let (_, text) = run(&dir, &["--all", "--run-history", "h.json"]);
    // `--all` prints messages without rule codes.
    assert!(text.contains("95th-percentile run time"), "{text}");
}

#[test]
fn bare_array_is_rejected_for_several_files() {
    if !binary_runs() {
        eprintln!("skipped: the built binary cannot run on this host (cross-compiled target)");
        return;
    }
    let dir = setup("bare");
    fs::write(dir.join("h.json"), history(540, 30)).unwrap();
    let (code, text) = run(&dir, &["--all", "--run-history", "h.json"]);
    assert_eq!(code, 2, "{text}");
    assert!(text.contains("bare array"), "{text}");
}

#[test]
fn unreadable_or_invalid_history_is_a_clear_error() {
    if !binary_runs() {
        eprintln!("skipped: the built binary cannot run on this host (cross-compiled target)");
        return;
    }
    let dir = setup("bad");
    let (code, text) = run(
        &dir,
        &[".github/workflows/ci.yml", "--run-history", "missing.json"],
    );
    assert_eq!(code, 2, "{text}");
    fs::write(dir.join("h.json"), "42").unwrap();
    let (code, text) = run(
        &dir,
        &[".github/workflows/ci.yml", "--run-history", "h.json"],
    );
    assert_eq!(code, 2, "{text}");
}
