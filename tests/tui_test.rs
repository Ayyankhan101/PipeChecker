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
        // Compared by rule and line.
        let mut browser: Vec<(String, u64)> = file
            .issues
            .iter()
            .map(|i| {
                let rule = i.rule_code.unwrap_or("");
                let line = i.location.as_ref().map_or(0, |l| l.line as u64);
                (rule.to_string(), line)
            })
            .collect();
        let mut expected: Vec<(String, u64)> = cli
            .iter()
            .map(|i| {
                let rule = i["rule_code"].as_str().unwrap_or("");
                let line = i["location"]["line"].as_u64().unwrap_or(0);
                (rule.to_string(), line)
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
    // The CLI prints forward slashes on every platform; the browser keeps the path as the system built it.
    let shown: Vec<String> = app
        .files
        .iter()
        .map(|f| f.path.replace('\\', "/"))
        .collect();
    assert_eq!(shown, expected);
    assert!(shown.len() >= 10);
}

#[test]
fn the_fix_the_browser_writes_is_what_pipechecker_fix_writes() {
    use crossterm::event::KeyCode;

    let dir = std::env::temp_dir().join(format!("pipechecker-tui-parity-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = "name: CI\non: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    container: node:latest\n    steps:\n      - uses: actions/checkout\n      - uses: some/unknown\n      - uses: actions/setup-node\n        with:\n          node-version: 24\n      - run: echo hi\n";
    let by_cli = dir.join("cli.yml");
    let by_tui = dir.join("tui.yml");
    std::fs::write(&by_cli, source).unwrap();
    std::fs::write(&by_tui, source).unwrap();

    let status = Command::new(BIN)
        .args(["--fix", by_cli.to_str().unwrap()])
        .output()
        .unwrap()
        .status;
    assert!(status.success());

    let mut app = App::open(Some(by_tui.to_str().unwrap())).unwrap();
    app.key(KeyCode::Char('f'));
    assert!(app.preview.is_some());
    app.key(KeyCode::Char('y'));

    let cli = std::fs::read(&by_cli).unwrap();
    assert_ne!(
        cli,
        source.as_bytes(),
        "the CLI should have fixed something"
    );
    assert_eq!(std::fs::read(&by_tui).unwrap(), cli);
    assert!(String::from_utf8(cli).unwrap().contains("some/unknown"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// (rule, line) of what the command line reports for `file`, optionally with a baseline.
fn cli_findings(file: &str, baseline: Option<&str>) -> Vec<(String, u64)> {
    let mut args = vec!["--format", "json"];
    if let Some(b) = baseline {
        args.extend(["--baseline", b]);
    }
    args.push(file);
    let output = Command::new(BIN).args(&args).output().unwrap();
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let mut found: Vec<(String, u64)> = json["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| {
            (
                i["rule_code"].as_str().unwrap_or("").to_string(),
                i["location"]["line"].as_u64().unwrap_or(0),
            )
        })
        .collect();
    found.sort();
    found
}

fn browser_findings(app: &App) -> Vec<(String, u64)> {
    let mut found: Vec<(String, u64)> = app.files[0]
        .issues
        .iter()
        .map(|i| {
            (
                i.rule_code.unwrap_or("").to_string(),
                i.location.as_ref().map_or(0, |l| l.line as u64),
            )
        })
        .collect();
    found.sort();
    found
}

/// For each of the first findings of a fixture, run `act` on a fresh copy with that finding selected.
fn each_finding(fixture: &str, tag: &str, mut act: impl FnMut(&std::path::Path, &str, usize)) {
    let source = std::fs::read_to_string(fixture).unwrap();
    let total = App::open(Some(fixture)).unwrap().files[0].issues.len();
    assert!(total >= 3, "{fixture} has only {total} findings");
    for n in 0..total.min(8) {
        let dir =
            std::env::temp_dir().join(format!("pipechecker-tui-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("wf.yml");
        std::fs::write(&file, &source).unwrap();
        act(&dir, file.to_str().unwrap(), n);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

fn select_nth(app: &mut App, n: usize) {
    use crossterm::event::KeyCode;
    app.key(KeyCode::Enter);
    for _ in 0..n {
        app.key(KeyCode::Char('j'));
    }
}

#[test]
fn after_s_and_y_the_command_line_no_longer_reports_that_finding() {
    use crossterm::event::KeyCode;
    each_finding(
        "tests/fixtures/github/real-world.yml",
        "sup",
        |_, file, n| {
            let before = cli_findings(file, None);
            let mut app = App::open(Some(file)).unwrap();
            select_nth(&mut app, n);
            let picked = app.selected_issue().unwrap().clone();
            let code = picked.rule_code.unwrap();
            app.key(KeyCode::Char('s'));
            assert!(
                app.preview.is_some(),
                "finding {n} ({code}) gave no preview: {:?}",
                app.notice
            );
            app.key(KeyCode::Char('y'));
            let after = cli_findings(file, None);
            assert!(after.len() < before.len(), "{code}: nothing was silenced");
            assert_eq!(
                browser_findings(&app),
                after,
                "browser and CLI disagree after suppressing {code}"
            );
            // a comment names one code: every finding of another code is still there
            let others = |v: &[(String, u64)]| v.iter().filter(|(c, _)| c != code).count();
            assert_eq!(
                others(&after),
                others(&before),
                "suppressing {code} hid something else"
            );
        },
    );
}

#[test]
fn after_b_and_y_the_command_line_agrees_when_given_the_baseline() {
    use crossterm::event::KeyCode;
    each_finding(
        "tests/fixtures/github/real-world.yml",
        "base",
        |dir, file, n| {
            let store = dir.join("base.json");
            let store = store.to_str().unwrap();
            let before = cli_findings(file, None);
            let mut app = App::open_with(Some(file), Some(store)).unwrap();
            select_nth(&mut app, n);
            app.key(KeyCode::Char('b'));
            app.key(KeyCode::Char('y'));
            let with = cli_findings(file, Some(store));
            assert_eq!(with.len(), before.len() - 1, "finding {n}");
            assert_eq!(
                browser_findings(&app),
                with,
                "browser and CLI disagree for finding {n}"
            );
            // without the flag nothing changed: the baseline is opt-in, the file is untouched
            assert_eq!(cli_findings(file, None), before);
        },
    );
}

#[test]
fn a_baseline_recorded_from_an_absolute_path_hides_the_finding_for_the_cli_with_a_relative_one() {
    use crossterm::event::KeyCode;
    // inside the project folder, so "relative" means something: target/ is not tracked
    let rel = format!("target/tui-abs-{}", std::process::id());
    std::fs::create_dir_all(&rel).unwrap();
    let file_rel = format!("{rel}/wf.yml");
    let store_rel = format!("{rel}/base.json");
    std::fs::copy("tests/fixtures/github/real-world.yml", &file_rel).unwrap();
    let cwd = std::env::current_dir().unwrap();
    let file_abs = cwd.join(&file_rel).to_string_lossy().to_string();

    let before = cli_findings(&file_rel, None);
    let mut app = App::open_with(Some(&file_abs), Some(&store_rel)).unwrap();
    select_nth(&mut app, 0);
    app.key(KeyCode::Char('b'));
    app.key(KeyCode::Char('y'));

    let relative = cli_findings(&file_rel, Some(&store_rel));
    let absolute = cli_findings(&file_abs, Some(&store_rel));
    let _ = std::fs::remove_dir_all(&rel);
    assert_eq!(relative.len(), before.len() - 1);
    assert_eq!(absolute, relative);
}

/// `v` finds the value behind a PC006 finding by the finding's wording. If the auditor's wording changes, this fails.
#[test]
fn every_secret_finding_of_every_fixture_is_found_again_as_exactly_one_value() {
    let mut checked = 0;
    for path in fixtures() {
        let Ok(result) = pipechecker::audit_file(&path, pipechecker::AuditOptions::default())
        else {
            continue;
        };
        let source = std::fs::read_to_string(&path).unwrap();
        let targets = pipechecker::gui_ops::label_targets(&source, true).unwrap();
        for issue in result
            .issues
            .iter()
            .filter(|i| i.rule_code == Some("PC006"))
        {
            let job = issue.location.as_ref().and_then(|l| l.job.clone());
            let hits: Vec<_> = targets
                .iter()
                .filter(|t| {
                    t.flagged
                        && t.job.as_deref().filter(|j| !j.is_empty())
                            == job.as_deref().filter(|j| !j.is_empty())
                        && t.is_reported_as(&issue.message)
                })
                .collect();
            assert_eq!(
                hits.len(),
                1,
                "{path}: {:?} matches {} values",
                issue.message,
                hits.len()
            );
            checked += 1;
        }
    }
    assert!(
        checked >= 3,
        "only {checked} secret findings in the fixtures"
    );
}
