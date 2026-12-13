use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_HISTORY: AtomicUsize = AtomicUsize::new(0);
const WORKFLOW: &str = ".github/workflows/build.yml";

fn run(id: u64, duration: u64) -> Value {
    json!({
        "workflow_path": WORKFLOW,
        "event": "push",
        "run_id": id,
        "completed_at_unix_seconds": 1_770_000_000 + id,
        "attempt": 1,
        "status": "success",
        "duration_seconds": duration,
    })
}

fn timing(history: Value, format: &str) -> Output {
    let id = NEXT_HISTORY.fetch_add(1, Ordering::Relaxed);
    let file: PathBuf = std::env::temp_dir().join(format!(
        "pipechecker-timing-{}-{id}.json",
        std::process::id()
    ));
    fs::write(&file, history.to_string()).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_pipechecker"))
        .args(["timing", "--format", format, "--history"])
        .arg(&file)
        .output();
    fs::remove_file(file).unwrap();
    result.unwrap()
}

fn report(runs: Vec<Value>) -> Value {
    let output = timing(json!({"version": 1, "runs": runs}), "json");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn sustained_change_at_the_threshold_is_reported_and_cools_down() {
    let mut runs: Vec<_> = (1..=25)
        .map(|id| run(id, if id <= 20 { 150 } else { 180 }))
        .collect();
    runs.reverse();
    let output = report(runs.clone());
    let group = &output["groups"][0];
    assert_eq!(output["method"], "rolling_median");
    assert_eq!(group["state"], "slowdown");
    assert_eq!(group["baseline_median_seconds"], 150.0);
    assert_eq!(group["recent_median_seconds"], 180.0);
    assert_eq!(group["last_alert_completed_at_unix_seconds"], 1_770_000_025);

    runs.extend((26..=30).map(|id| run(id, 180)));
    let output = report(runs.clone());
    assert_eq!(output["groups"][0]["state"], "cooldown");
    assert_eq!(
        output["groups"][0]["last_alert_completed_at_unix_seconds"],
        1_770_000_025
    );

    runs.push(run(31, 180));
    let output = report(runs);
    assert_eq!(output["groups"][0]["state"], "slowdown");
    assert_eq!(
        output["groups"][0]["last_alert_completed_at_unix_seconds"],
        1_770_000_031
    );
}

#[test]
fn retries_short_runs_and_other_groups_cannot_influence_the_baseline() {
    let mut runs: Vec<_> = (1..=25)
        .map(|id| run(id, if id == 25 { 1_000 } else { 150 }))
        .collect();
    runs.push(run(25, 1_000));
    runs.push(run(26, 29));
    let mut retry = run(25, 1_000);
    retry["attempt"] = json!(2);
    runs.push(retry);
    let mut other_event = run(27, 1_000);
    other_event["event"] = json!("schedule");
    other_event["status"] = json!("cancelled");
    runs.push(other_event);
    let mut other_path = run(28, 1_000);
    other_path["workflow_path"] = json!(".github/workflows/test.yml");
    runs.push(other_path);

    let output = report(runs);
    let groups = output["groups"].as_array().unwrap();
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0]["state"], "stable");
    assert_eq!(groups[0]["comparable_runs"], 25);
    assert_eq!(groups[0]["excluded_runs"], 2);
    assert_eq!(groups[0]["recent_median_seconds"], 150.0);
    assert_eq!(groups[1]["state"], "insufficient_history");
    assert_eq!(groups[1]["event"], "schedule");
    assert_eq!(groups[1]["comparable_runs"], 0);
    assert_eq!(groups[2]["state"], "insufficient_history");
    assert_eq!(groups[2]["comparable_runs"], 1);
    assert!(groups[2]["baseline_median_seconds"].is_null());
}

#[test]
fn invalid_history_returns_usage_error_and_text_reports_coverage() {
    let bad_histories = [
        (
            json!({"version": 2, "runs": []}),
            "unsupported timing history version",
        ),
        (
            json!({"version": 1, "runs": [run(1, 150), run(1, 200)]}),
            "conflicting records",
        ),
        (json!([run(1, 150)]), "must be an object"),
        (json!([1, []]), "must be an object"),
    ];
    for (bad, message) in bad_histories {
        let output = timing(bad, "json");
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{:?}",
            output
        );
    }

    let output = timing(json!({"version": 1, "runs": [run(1, 150)]}), "text");
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(WORKFLOW));
    assert!(text.contains("need at least 25 comparable runs"));
}
