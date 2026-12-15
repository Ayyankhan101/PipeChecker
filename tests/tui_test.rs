//! The terminal browser must show exactly the findings the command line reports.

use pipechecker::tui::App;
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_pipechecker");

fn fixtures() -> Vec<String> {
    let mut out = Vec::new();
    for provider in ["github", "gitlab", "circleci"] {
        let dir = format!("tests/fixtures/{provider}");
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let path = entry.path().to_string_lossy().replace('\\', "/");
            if path.ends_with(".yml") {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

#[test]
fn browser_lists_the_same_findings_as_the_cli_for_every_fixture() {
    let mut compared = 0;
    for path in fixtures() {
        let output = Command::new(BIN)
            .args(["--format", "json", &path])
            .output()
            .unwrap();
        let Ok(json) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
            continue; // the CLI itself could not audit this file
        };
        let Some(cli) = json["issues"].as_array() else {
            continue;
        };
        let app = App::open(Some(&path)).unwrap();
        let file = &app.files[0];
        assert!(file.error.is_none(), "{path}: {:?}", file.error);
        // Compared by rule and line. A cycle finding (PC005) starts at a different job on each run, so its line
        // varies even on the command line itself; it is compared by rule only.
        let mut browser: Vec<(String, u64)> = file
            .issues
            .iter()
            .map(|i| {
                let rule = i.rule_code.unwrap_or("");
                let line = i.location.as_ref().map_or(0, |l| l.line as u64);
                (rule.to_string(), if rule == "PC005" { 0 } else { line })
            })
            .collect();
        let mut expected: Vec<(String, u64)> = cli
            .iter()
            .map(|i| {
                let rule = i["rule_code"].as_str().unwrap_or("");
                let line = i["location"]["line"].as_u64().unwrap_or(0);
                (rule.to_string(), if rule == "PC005" { 0 } else { line })
            })
            .collect();
        browser.sort();
        expected.sort();
        assert_eq!(browser, expected, "{path}");
        compared += 1;
    }
    assert!(compared >= 10, "only {compared} fixtures compared");
}

#[test]
fn findings_are_sorted_errors_first_then_by_line() {
    let app = App::open(Some("tests/fixtures/github/real-world.yml")).unwrap();
    let issues = &app.files[0].issues;
    assert!(!issues.is_empty());
    let key = |i: &pipechecker::Issue| {
        let rank = match i.severity {
            pipechecker::Severity::Error => 0,
            pipechecker::Severity::Warning => 1,
            pipechecker::Severity::Info => 2,
        };
        (rank, i.location.as_ref().map_or(0, |l| l.line))
    };
    assert!(issues.windows(2).all(|w| key(&w[0]) <= key(&w[1])));
}

#[test]
fn a_missing_path_is_a_usage_error_not_a_panic() {
    assert!(App::open(Some("tests/fixtures/does-not-exist.yml")).is_err());
}

#[test]
fn tui_refuses_to_run_without_a_terminal() {
    let out = Command::new(BIN)
        .args(["tui", "tests/fixtures/github/valid.yml"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("interactive terminal"));
}

#[test]
fn a_folder_lists_the_same_files_as_the_cli() {
    // This folder has no `.github/workflows`, so both must fall back to the YAML files directly inside it.
    let output = Command::new(BIN)
        .args(["--format", "json", "tests/fixtures/github"])
        .output()
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let expected: Vec<String> = json
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["file"].as_str().unwrap().to_string())
        .collect();
    let app = App::open(Some("tests/fixtures/github")).unwrap();
    let shown: Vec<String> = app.files.iter().map(|f| f.path.clone()).collect();
    assert_eq!(shown, expected);
    assert!(shown.len() >= 10);
}
