use serde_json::Value;
use std::fs;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);
const DEMO: &str = include_str!("fixtures/github/artifact_trace.yml");

fn run(source: &str, flags: &[&str]) -> Output {
    let index = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "pipechecker-artifact-{}-{index}.yml",
        std::process::id()
    ));
    fs::write(&path, source).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_pipechecker"))
        .args(flags)
        .arg(&path)
        .output();
    fs::remove_file(path).unwrap();
    output.unwrap()
}

fn report(source: &str) -> Value {
    let output = run(source, &["artifact-trace", "--format", "json"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn ranks_possible_intent_and_abstains_without_overlap() {
    let report_json = report(DEMO);
    let row = &report_json["downloads"][0];
    assert_eq!(report_json["version"], 1);
    assert_eq!(row["status"], "possible_intent");
    assert_eq!(row["job"], "test");
    assert_eq!(row["candidates"][0]["job"], "build-linux");
    assert_eq!(row["candidates"][0]["declared_name"], "app-linux");
    assert_eq!(row["candidates"][1]["job"], "build-windows");
    assert!(row["candidates"][0]["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .any(|reason| reason == "upload path"));
    assert!(!report_json.to_string().contains("dist/"));
    let unrelated = report(&DEMO.replace("name: app-linux-zip", "name: banana"));
    assert_eq!(unrelated["downloads"][0]["status"], "unresolved");
    assert_eq!(
        unrelated["downloads"][0]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    let output = run(DEMO, &["artifact-trace"]);
    assert!(output.status.success());
    assert!(String::from_utf8(output.stdout)
        .unwrap()
        .contains("may be what the author intended"));
}

#[test]
fn exact_checks_earlier_steps_and_transitive_ancestors_only() {
    let trace = report(
        r#"
on: push
jobs:
  builder:
    steps:
      - uses: actions/upload-artifact@v4
        with: {path: out.zip}
  intermediate:
    needs: builder
  independent:
    steps:
      - uses: actions/upload-artifact@v4
        with: {path: out.zip}
  consumer:
    needs: intermediate
    steps:
      - uses: actions/upload-artifact@v4
        with: {path: out.zip}
      - uses: actions/upload-artifact@v4
        with: {name: artifact, path: other.zip}
      - uses: actions/download-artifact@v4
        with: {name: artifact}
      - uses: actions/upload-artifact@v4
        with: {name: artifact, path: later.zip}
  downstream:
    needs: consumer
    steps:
      - uses: actions/upload-artifact@v4
        with: {path: out.zip}
"#,
    );
    let row = &trace["downloads"][0];
    assert_eq!(row["status"], "ambiguous_exact");
    assert_eq!(row["step"], 3);
    let candidates = row["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 3);
    assert_eq!(candidates[0]["job"], "consumer");
    assert_eq!(candidates[0]["step"], 1);
    assert_eq!(candidates[1]["step"], 2);
    assert_eq!(candidates[2]["job"], "builder");
    assert_eq!(candidates[2]["dependency_distance"], 2);
}

#[test]
fn distinguishes_unsupported_selectors_and_nonarchived_uploads() {
    let trace = report(
        r#"
on: push
jobs:
  producer:
    steps:
      - uses: actions/upload-artifact@v7
        with: {name: package, path: app.bin, archive: false}
      - uses: actions/upload-artifact-example@v4
        with: {name: package, path: app.bin}
  consumer:
    needs: producer
    steps:
      - uses: actions/download-artifact@v4
        with: {name: package}
      - uses: actions/download-artifact@v4
        with: {name: package, Run-Id: 42, github-token: raw-private-placeholder}
      - uses: actions/download-artifact@v4
        with: {name: '${{ inputs.private_name }}'}
      - uses: actions/download-artifact@v4
        with: {pattern: 'images-*'}
      - uses: actions/download-artifact@v4
        with: {artifact-ids: '42'}
      - uses: actions/download-artifact@v4
"#,
    );
    let summaries = trace["downloads"].as_array().unwrap();
    assert_eq!(summaries[0]["status"], "unresolved");
    assert_eq!(summaries.len(), 6);
    assert!(summaries[1..]
        .iter()
        .all(|row| row["status"] == "unsupported"));
    assert!(!trace.to_string().contains("raw-private-placeholder"));
    assert!(!trace.to_string().contains("inputs.private_name"));
}

#[test]
fn accepts_single_literal_and_keeps_ordinary_audit_output() {
    let exact = report(&DEMO.replace("name: app-linux-zip", "name: app-linux"));
    assert_eq!(exact["downloads"][0]["status"], "exact");
    assert_eq!(
        exact["downloads"][0]["candidates"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let ordinary = run(DEMO, &["--format", "json"]);
    let ordinary: Value = serde_json::from_slice(&ordinary.stdout).unwrap();
    assert!(ordinary["issues"].is_array());
    assert!(ordinary.get("downloads").is_none());

    for invalid in ["[", "stages: [build]\nbuild: {script: 'echo ok'}\n"] {
        let output = run(invalid, &["artifact-trace"]);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn reads_literal_input_whitespace_and_quoted_archive_boolean_like_the_actions() {
    let trace = report(
        r#"
on: push
jobs:
  build:
    steps:
      - uses: actions/upload-artifact@v7
        with: {name: ' package ', path: package.zip, archive: ' True '}
  test:
    needs: build
    steps:
      - uses: actions/download-artifact@v4
        with: {name: ' package'}
"#,
    );
    let row = &trace["downloads"][0];
    assert_eq!(row["status"], "exact");
    assert_eq!(row["requested_name"], "package");
    assert_eq!(row["candidates"][0]["declared_name"], "package");
}

#[test]
fn research_labels_exact_names_without_exposing_them_as_features() {
    let cases = pipechecker::artifact_trace::research_cases(
        r#"
on: push
jobs:
  build-a:
    steps:
      - uses: actions/upload-artifact@v4
        with: {name: banana, path: one.bin}
  build-b:
    steps:
      - uses: actions/upload-artifact@v4
        with: {name: mango, path: two.bin}
  consumer:
    needs: [build-a, build-b]
    steps:
      - uses: actions/download-artifact@v4
        with: {name: mango}
"#,
    )
    .unwrap();
    assert_eq!(
        (cases.downloads, cases.supported, cases.unique_matches),
        (1, 1, 1)
    );
    assert_eq!(cases.cases.len(), 1);
    assert_eq!(cases.cases[0].positive, 1);
    assert_eq!(cases.cases[0].features, [[0.0, 0.0, 0.5], [0.0, 0.0, 0.5]]);
}
