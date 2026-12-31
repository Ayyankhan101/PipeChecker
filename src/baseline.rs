//! A baseline lets a project that already has findings adopt PipeChecker today: record what is there
//! now, then fail only on findings that are new.
//!
//! A finding is identified by file, rule code, job and message. Line numbers are left out so that
//! editing a file does not wake up old findings, and so is the learned detector's score (it changes
//! when the model is retrained). The same finding twice in a job counts twice: a baseline of one never
//! hides a second one.

use crate::Issue;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Serialize, Deserialize)]
struct Entry {
    file: String,
    code: String,
    job: String,
    message: String,
    count: usize,
}

#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    findings: Vec<Entry>,
}

type Key = (String, String, String, String);

#[derive(Default, Debug)]
pub struct Baseline {
    counts: HashMap<Key, usize>,
}

/// `.github\workflows\ci.yml` and `./.github/workflows/ci.yml` are the same file on every machine.
fn normal_path(file: &str) -> String {
    let f = file.replace('\\', "/");
    let f = f.strip_prefix("./").unwrap_or(&f);
    // The same file named by an absolute path and by a relative one must be one key, whichever way it was recorded.
    if Path::new(f).is_absolute() {
        if let Ok(cwd) = std::env::current_dir() {
            let cwd = cwd.to_string_lossy().replace('\\', "/");
            if let Some(rest) = f.strip_prefix(&cwd).and_then(|r| r.strip_prefix('/')) {
                return rest.to_string();
            }
            // through a symlink (macOS /tmp -> /private/tmp): compare real paths
            if let Ok(real) = Path::new(f).canonicalize() {
                let real = real.to_string_lossy().replace('\\', "/");
                if let Some(rest) = real.strip_prefix(&cwd).and_then(|r| r.strip_prefix('/')) {
                    return rest.to_string();
                }
            }
        }
    }
    f.to_string()
}

/// The message without the learned detector's note at its end, which holds a score that changes when the model is
/// retrained. The note may give a reason before the score (`(found inside ...; learned detector score 0.91)`).
fn stable_message(message: &str) -> String {
    match message.rfind(" (") {
        Some(at) if message.ends_with(')') && message[at..].contains("learned detector score ") => {
            message[..at].to_string()
        }
        _ => message.to_string(),
    }
}

fn key(file: &str, issue: &Issue) -> Key {
    (
        normal_path(file),
        issue.rule_code.unwrap_or("").to_string(),
        issue
            .location
            .as_ref()
            .and_then(|l| l.job.clone())
            .unwrap_or_default(),
        stable_message(&issue.message),
    )
}

impl Baseline {
    /// Record one more finding in `file`. Findings with the same identity add up.
    pub fn add(&mut self, file: &str, issue: &Issue) {
        *self.counts.entry(key(file, issue)).or_insert(0) += 1;
    }

    pub fn read(path: &str) -> Result<Baseline, String> {
        let text =
            fs::read_to_string(path).map_err(|e| format!("{path}: cannot read baseline: {e}"))?;
        let doc: Document = serde_json::from_str(&text)
            .map_err(|e| format!("{path}: not a PipeChecker baseline ({e})"))?;
        if doc.version != 1 {
            return Err(format!(
                "{path}: baseline version {} is not supported by this PipeChecker; write it again with --write-baseline",
                doc.version
            ));
        }
        let mut counts = HashMap::new();
        for e in doc.findings {
            *counts
                // an older PipeChecker kept the score of some notes in the stored message
                .entry((
                    normal_path(&e.file),
                    e.code,
                    e.job,
                    stable_message(&e.message),
                ))
                .or_insert(0) += e.count;
        }
        Ok(Baseline { counts })
    }

    pub fn write(&self, path: &str) -> Result<(), String> {
        let mut findings: Vec<Entry> = self
            .counts
            .iter()
            .map(|((file, code, job, message), count)| Entry {
                file: file.clone(),
                code: code.clone(),
                job: job.clone(),
                message: message.clone(),
                count: *count,
            })
            .collect();
        // sorted, so that the file in git only changes when the findings do
        findings.sort_by(|a, b| {
            (&a.file, &a.code, &a.job, &a.message).cmp(&(&b.file, &b.code, &b.job, &b.message))
        });
        let doc = Document {
            version: 1,
            findings,
        };
        let text = serde_json::to_string_pretty(&doc).expect("baseline serializes");
        crate::fix::replace_file(Path::new(path), &(text + "\n"))
            .map_err(|e| format!("{path}: cannot write baseline: {e}"))
    }

    pub fn total(&self) -> usize {
        self.counts.values().sum()
    }

    /// Remove the findings the baseline already knows about; returns how many were removed.
    pub fn filter(&mut self, file: &str, issues: &mut Vec<Issue>) -> usize {
        self.split(file, issues).len()
    }

    /// Like [`Baseline::filter`], and hands back the findings it removed, in their order.
    pub fn split(&mut self, file: &str, issues: &mut Vec<Issue>) -> Vec<Issue> {
        let mut known = Vec::new();
        issues.retain(|issue| match self.counts.get_mut(&key(file, issue)) {
            Some(left) if *left > 0 => {
                *left -= 1;
                known.push(issue.clone());
                false
            }
            _ => true,
        });
        known
    }

    /// The exact reverse of [`Baseline::add`]: forget one recording of this finding. `false` when there was none.
    pub fn remove(&mut self, file: &str, issue: &Issue) -> bool {
        let k = key(file, issue);
        match self.counts.get_mut(&k) {
            Some(n) if *n > 1 => {
                *n -= 1;
                true
            }
            Some(_) => {
                self.counts.remove(&k);
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Severity;

    fn issue(code: &'static str, message: &str) -> Issue {
        Issue::for_job_with_code(Severity::Warning, message, "build", 3, 1, None, code)
    }

    fn baseline_of(file: &str, issues: &[Issue]) -> Baseline {
        let mut counts = HashMap::new();
        for i in issues {
            *counts.entry(key(file, i)).or_insert(0) += 1;
        }
        Baseline { counts }
    }

    #[test]
    fn known_findings_are_removed_and_new_ones_stay() {
        let old = [issue("PC011", "no timeout")];
        let mut b = baseline_of("a.yml", &old);
        let mut now = vec![
            issue("PC011", "no timeout"),
            issue("PC014", "no permissions"),
        ];
        assert_eq!(b.filter("a.yml", &mut now), 1);
        assert_eq!(now.len(), 1);
        assert_eq!(now[0].rule_code, Some("PC014"));
    }

    #[test]
    fn a_baseline_of_one_does_not_hide_two() {
        let mut b = baseline_of("a.yml", &[issue("PC011", "no timeout")]);
        let mut now = vec![issue("PC011", "no timeout"), issue("PC011", "no timeout")];
        assert_eq!(b.filter("a.yml", &mut now), 1);
        assert_eq!(now.len(), 1);
    }

    #[test]
    fn line_numbers_and_path_spelling_do_not_matter() {
        let mut b = baseline_of(".github\\workflows\\a.yml", &[issue("PC011", "no timeout")]);
        let mut moved = issue("PC011", "no timeout");
        moved.location.as_mut().unwrap().line = 99;
        let mut now = vec![moved];
        assert_eq!(b.filter("./.github/workflows/a.yml", &mut now), 1);
    }

    #[test]
    fn the_same_finding_in_another_file_is_new() {
        let mut b = baseline_of("a.yml", &[issue("PC011", "no timeout")]);
        let mut now = vec![issue("PC011", "no timeout")];
        assert_eq!(b.filter("b.yml", &mut now), 0);
    }

    #[test]
    fn a_reason_before_the_score_does_not_put_the_score_in_the_identity() {
        let secret = "env 'X' may contain a hardcoded secret";
        for reason in [
            "the name says it is a credential and the value is a bare ID or hex string; ",
            "found inside an encoded or wrapped value; ",
        ] {
            let a = issue(
                "PC006",
                &format!("{secret} ({reason}learned detector score 0.03)"),
            );
            let b = issue(
                "PC006",
                &format!("{secret} ({reason}learned detector score 0.11)"),
            );
            assert_eq!(key("a.yml", &a), key("a.yml", &b), "{reason}");
            assert_eq!(key("a.yml", &a), key("a.yml", &issue("PC006", secret)));
        }
        // other text in brackets stays
        let other = issue(
            "PC011",
            "job 'build' has no timeout (default is 360 minutes)",
        );
        assert_eq!(key("a.yml", &other).3, other.message);
    }

    #[test]
    fn an_entry_written_with_a_score_in_it_still_matches() {
        let dir = std::env::temp_dir().join(format!("pipechecker-baseline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.json");
        let old = "env 'X' may contain a hardcoded secret (found inside an encoded or wrapped value; learned detector score 0.91)";
        let doc = serde_json::json!({"version": 1, "findings": [{"file": "a.yml", "code": "PC006", "job": "build", "message": old, "count": 1}]});
        std::fs::write(&path, doc.to_string()).unwrap();
        let mut b = Baseline::read(path.to_str().unwrap()).unwrap();
        let now = old.replace("0.91", "0.88");
        let mut issues = vec![issue("PC006", &now)];
        assert_eq!(b.filter("a.yml", &mut issues), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn old_entries_that_differ_only_in_score_add_up() {
        let dir =
            std::env::temp_dir().join(format!("pipechecker-baseline-merge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.json");
        let note = |s: &str| {
            format!("env 'X' may contain a hardcoded secret (found inside an encoded or wrapped value; learned detector score {s})")
        };
        let entry = |s: &str| serde_json::json!({"file": "a.yml", "code": "PC006", "job": "build", "message": note(s), "count": 1});
        let doc = serde_json::json!({"version": 1, "findings": [entry("0.91"), entry("0.64")]});
        std::fs::write(&path, doc.to_string()).unwrap();
        let mut b = Baseline::read(path.to_str().unwrap()).unwrap();
        assert_eq!(b.total(), 2);
        let mut issues = vec![
            issue("PC006", &note("0.70")),
            issue("PC006", &note("0.71")),
            issue("PC006", &note("0.72")),
        ];
        assert_eq!(b.filter("a.yml", &mut issues), 2);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn the_model_score_is_not_part_of_the_identity() {
        let a = issue(
            "PC006",
            "env 'X' may contain a hardcoded secret (learned detector score 0.91)",
        );
        let b = issue(
            "PC006",
            "env 'X' may contain a hardcoded secret (learned detector score 0.87)",
        );
        assert_eq!(key("a.yml", &a), key("a.yml", &b));
        assert_ne!(
            key("a.yml", &a),
            key(
                "a.yml",
                &issue("PC006", "env 'Y' may contain a hardcoded secret")
            )
        );
    }

    #[test]
    fn an_absolute_path_under_the_current_folder_is_the_same_file_as_the_relative_one() {
        let cwd = std::env::current_dir().unwrap();
        let abs = cwd.join("src/lib.rs");
        let abs = abs.to_string_lossy().to_string();
        assert_eq!(normal_path(&abs), "src/lib.rs");
        assert_eq!(normal_path("./src/lib.rs"), "src/lib.rs");
        assert_eq!(normal_path("src\\lib.rs"), "src/lib.rs");
        // outside the current folder it stays as given
        assert_eq!(normal_path("/elsewhere/x.yml"), "/elsewhere/x.yml");
    }

    #[test]
    fn add_counts_findings_and_a_second_one_needs_its_own_entry() {
        let mut b = Baseline::default();
        b.add("a.yml", &issue("PC011", "no timeout"));
        let mut now = vec![issue("PC011", "no timeout"), issue("PC011", "no timeout")];
        assert_eq!(b.filter("a.yml", &mut now), 1);
        let mut b = Baseline::default();
        b.add("a.yml", &issue("PC011", "no timeout"));
        b.add("a.yml", &issue("PC011", "no timeout"));
        assert_eq!(b.total(), 2);
        let mut now = vec![issue("PC011", "no timeout"), issue("PC011", "no timeout")];
        assert_eq!(b.filter("a.yml", &mut now), 2);
    }

    #[test]
    fn a_file_written_with_an_absolute_path_still_matches_the_relative_one() {
        // baselines made by 0.6.4 with `pipechecker --write-baseline F /abs/path.yml` hold absolute paths
        let cwd = std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let dir = std::env::temp_dir().join(format!("pc_baseline_abs_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.json").to_string_lossy().into_owned();
        let doc = serde_json::json!({"version": 1, "findings": [
            {"file": format!("{cwd}/src/a.yml"), "code": "PC011", "job": "build", "message": "no timeout", "count": 1}
        ]});
        fs::write(&path, doc.to_string()).unwrap();
        let mut b = Baseline::read(&path).unwrap();
        let mut now = vec![issue("PC011", "no timeout")];
        assert_eq!(b.filter("src/a.yml", &mut now), 1);
        assert!(now.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn writing_then_reading_gives_the_same_baseline() {
        let dir = std::env::temp_dir().join(format!("pc_baseline_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("b.json").to_string_lossy().into_owned();
        let b = baseline_of(
            "a.yml",
            &[issue("PC011", "no timeout"), issue("PC011", "no timeout")],
        );
        b.write(&path).unwrap();
        let back = Baseline::read(&path).unwrap();
        assert_eq!(back.total(), 2);
        assert!(Baseline::read("/definitely/missing.json").is_err());
        fs::write(&path, "{\"version\": 2, \"findings\": []}").unwrap();
        assert!(Baseline::read(&path).unwrap_err().contains("version 2"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_is_the_exact_reverse_of_add() {
        let dir = std::env::temp_dir().join(format!("pc_baseline_rm_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (one, two) = (dir.join("one.json"), dir.join("two.json"));
        let (one, two) = (
            one.to_string_lossy().into_owned(),
            two.to_string_lossy().into_owned(),
        );
        let f = issue("PC011", "no timeout");
        let mut b = Baseline::default();
        b.add("a.yml", &issue("PC014", "other"));
        b.write(&one).unwrap();
        // add then remove leaves exactly what was there, down to the bytes on disk
        b.add("a.yml", &f);
        b.add("a.yml", &f);
        assert_eq!(b.total(), 3);
        assert!(b.remove("a.yml", &f));
        assert_eq!(b.total(), 2, "one of two recordings is forgotten");
        let mut now = vec![f.clone(), f.clone()];
        assert_eq!(b.filter("a.yml", &mut now), 1, "only one is hidden now");
        let mut b = Baseline::read(&one).unwrap();
        b.add("a.yml", &f);
        assert!(b.remove("a.yml", &f));
        b.write(&two).unwrap();
        assert_eq!(
            fs::read_to_string(&one).unwrap(),
            fs::read_to_string(&two).unwrap()
        );
        // nothing recorded, nothing to remove; other files and codes are untouched
        assert!(!b.remove("a.yml", &f));
        assert!(!b.remove("b.yml", &issue("PC014", "other")));
        assert_eq!(b.total(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn split_hands_back_what_filter_would_remove() {
        let known = [issue("PC011", "no timeout")];
        let mut b = baseline_of("a.yml", &known);
        let mut now = vec![
            issue("PC014", "x"),
            issue("PC011", "no timeout"),
            issue("PC011", "no timeout"),
        ];
        let hidden = b.split("a.yml", &mut now);
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].rule_code, Some("PC011"));
        assert_eq!(now.len(), 2, "the second equal finding is new");
    }
}
