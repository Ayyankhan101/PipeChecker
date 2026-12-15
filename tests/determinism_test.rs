//! The same file must give the same report every time. Baselines and diffs between runs depend on it.

use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_pipechecker");

#[test]
fn every_fixture_reports_identically_on_repeated_runs() {
    let mut checked = 0;
    for provider in ["github", "gitlab", "circleci"] {
        let dir = format!("tests/fixtures/{provider}");
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path().to_string_lossy().replace('\\', "/");
            if !path.ends_with(".yml") {
                continue;
            }
            let run = || {
                Command::new(BIN)
                    .args(["--format", "json", &path])
                    .output()
                    .unwrap()
                    .stdout
            };
            let first = run();
            for _ in 0..5 {
                assert_eq!(first, run(), "{path} reported differently on a repeat run");
            }
            checked += 1;
        }
    }
    assert!(checked >= 10, "only {checked} fixtures checked");
}
