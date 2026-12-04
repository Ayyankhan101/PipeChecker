//! M5: a team head trained from saved verdicts changes the secret score only when the config names it, and a head that
//! does not match the shipped model is refused with a warning rather than applied.

use pipechecker::auditors::secret_model;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const BIN: &str = env!("CARGO_BIN_EXE_pipechecker");
const WORKFLOW: &str = "name: CI
on: push
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    permissions:
      contents: read
    env:
      DEPLOY_ID: K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge
    steps:
      - run: echo hi
";

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("pipechecker_head_{name}_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// One verdict record as the dashboard saves it, built from the real featurizer.
fn record(label: &str, key: &str, value: &str, n: usize) -> String {
    let (sparse, dense) = secret_model::features(key, value, "env-step");
    let (n_sparse, n_dense, hidden) = secret_model::input_sizes();
    serde_json::json!({
        "v": 1, "ts": 0, "label": label, "file": "ci.yml", "root": "r", "job": "build", "key": key,
        "place": "env-step", "occurrence": n, "length": value.len(), "score": 0.5, "flagged": true, "heuristic": true,
        "feature_version": secret_model::FEATURE_VERSION, "n_sparse": n_sparse, "n_dense": n_dense, "hidden": hidden,
        "sparse": sparse, "dense": dense,
    })
    .to_string()
}

fn feedback_file(dir: &Path) -> PathBuf {
    let mut lines = Vec::new();
    for i in 0..40 {
        lines.push(record(
            "not_secret",
            "DEPLOY_ID",
            &format!("K{i:02}mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge"),
            i,
        ));
    }
    for i in 0..20 {
        lines.push(record(
            "secret",
            "DATABASE_URL",
            &format!("postgres://admin:S3cretPass{i}@db.internal:5432/app"),
            100 + i,
        ));
    }
    let path = dir.join("feedback.jsonl");
    fs::write(&path, lines.join("\n") + "\n").unwrap();
    path
}

/// The PC006 `ml_score` of the one value in `WORKFLOW`, run in `dir` (so its config applies).
fn score_in(dir: &Path) -> (Option<f64>, String) {
    let out = Command::new(BIN)
        .args(["--format", "json", "ci.yml"])
        .current_dir(dir)
        .output()
        .unwrap();
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let score = report["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["rule_code"] == "PC006")
        .and_then(|i| i["ml_score"].as_f64());
    (score, String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn a_trained_head_changes_scores_only_when_named_and_a_stale_one_is_refused() {
    let dir = temp("e2e");
    fs::write(dir.join("ci.yml"), WORKFLOW).unwrap();
    let feedback = feedback_file(&dir);

    // without any config: the shipped detector
    let (shipped, _) = score_in(&dir);
    let shipped = shipped.expect("the shipped detector flags this value");

    // too few labels: refused, nothing written
    let few = dir.join("few.jsonl");
    let first_ten: Vec<String> = fs::read_to_string(&feedback)
        .unwrap()
        .lines()
        .take(10)
        .map(String::from)
        .collect();
    fs::write(&few, first_ten.join("\n")).unwrap();
    let out = Command::new(BIN)
        .args(["train-feedback", "--file"])
        .arg(&few)
        .arg("--out")
        .arg(dir.join("none.json"))
        .output()
        .unwrap();
    assert!(!out.status.success() && !dir.join("none.json").exists());
    assert!(String::from_utf8_lossy(&out.stderr).contains("need at least 50"));

    // enough labels: a head is written, but nothing uses it until the config names it
    let head = dir.join("pc006.user.json");
    let out = Command::new(BIN)
        .args(["train-feedback", "--file"])
        .arg(&feedback)
        .arg("--out")
        .arg(&head)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(head.exists());
    assert_eq!(
        score_in(&dir).0,
        Some(shipped),
        "an unnamed head must change nothing"
    );

    // named in the config: the team's DEPLOY_ID values score lower, and the finding may go away entirely
    fs::write(
        dir.join(".pipecheckerrc.yml"),
        "ml_user_weights: pc006.user.json\n",
    )
    .unwrap();
    let (tuned, stderr) = score_in(&dir);
    assert!(stderr.contains("PC006: using team head"), "{stderr}");
    assert!(tuned.is_none_or(|t| t < shipped), "{tuned:?} vs {shipped}");

    // a head made for another model is refused with a warning and the shipped scores come back
    let mut doc: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&head).unwrap()).unwrap();
    doc["base_hash"] = "0000000000000000".into();
    fs::write(&head, doc.to_string()).unwrap();
    let (fallback, stderr) = score_in(&dir);
    assert_eq!(fallback, Some(shipped));
    assert!(stderr.contains("ml_user_weights not used"), "{stderr}");
}
