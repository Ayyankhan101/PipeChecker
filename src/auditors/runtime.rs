//! Run-history auditor (PC025): is a job's `timeout-minutes` far longer than the workflow ever runs?
//!
//! Opt-in: it needs recent run durations, supplied with `--run-history`. It is a data-driven check derived from
//! an analysis of public workflow run histories, not a learned model.
//!
//! Soundness: a job cannot outlast the workflow run that contains it, so the longest observed run is an upper bound
//! on every job's duration. A job is flagged only when its timeout is at least [`FACTOR`] times that reference.
//! Wall-clock time includes queueing, which only makes the check more conservative.
//!
//! - A single job that always runs (no `if:`) uses the 95th percentile of ordinary runs (success or failure,
//!   first attempt, at least [`TRIVIAL_SECONDS`]) as the reference. Everything else uses the longest observed run,
//!   because a job that runs only on some triggers would otherwise look short.
//! - Nothing is flagged when any run, including cancelled ones and retries, lasted at least half the timeout:
//!   a run that hits its limit is reported as `cancelled` and ends at about the limit.

use std::collections::HashMap;

use serde::Deserialize;
use serde_yaml::Value;

use crate::error::{PipecheckError, Result};
use crate::models::{rule_codes, Issue, Pipeline, Severity};

/// Minimum number of runs before the history is trusted.
pub const MIN_RUNS: usize = 20;
/// Runs shorter than this (all steps skipped, for example) say nothing about job length.
pub const TRIVIAL_SECONDS: u64 = 30;
/// How many times longer than the reference the timeout must be to be flagged.
pub const FACTOR: f64 = 10.0;
/// Timeouts below this many minutes are never flagged: a loose short timeout costs nothing.
pub const MIN_TIMEOUT_MINUTES: u64 = 15;
/// A run lasting at least this share of the timeout means the timeout is doing work.
pub const GUARD_SHARE: f64 = 0.5;

/// One finished workflow run.
#[derive(Debug, Clone, Deserialize)]
pub struct RunRecord {
    pub conclusion: Option<String>,
    #[serde(default)]
    pub event: String,
    #[serde(default = "one")]
    pub attempt: u32,
    pub duration_seconds: u64,
}

fn one() -> u32 {
    1
}

/// Run histories supplied by the user.
#[derive(Debug, Clone)]
pub enum RunHistory {
    /// A bare JSON array: valid only when a single file is audited.
    Single(Vec<RunRecord>),
    /// An object mapping workflow file name (`ci.yml`) to its runs.
    ByWorkflow(HashMap<String, Vec<RunRecord>>),
}

impl RunHistory {
    pub fn from_json(text: &str) -> Result<Self> {
        let value: serde_json::Value = serde_json::from_str(text).map_err(|e| {
            PipecheckError::InvalidPipeline(format!("run history is not valid JSON: {e}"))
        })?;
        let bad = |e: serde_json::Error| {
            PipecheckError::InvalidPipeline(format!(
                "run history must be an array of runs or an object of workflow name to runs: {e}"
            ))
        };
        if value.is_array() {
            Ok(Self::Single(serde_json::from_value(value).map_err(bad)?))
        } else {
            Ok(Self::ByWorkflow(
                serde_json::from_value(value).map_err(bad)?,
            ))
        }
    }

    /// Runs for `path`. A bare array applies only if `single_file` is true.
    pub fn for_file(&self, path: &str, single_file: bool) -> Option<&[RunRecord]> {
        match self {
            Self::Single(runs) if single_file => Some(runs),
            Self::Single(_) => None,
            Self::ByWorkflow(map) => {
                let name = std::path::Path::new(path).file_name()?.to_str()?;
                map.get(name).map(Vec::as_slice)
            }
        }
    }

    pub fn is_bare_array(&self) -> bool {
        matches!(self, Self::Single(_))
    }
}

fn percentile95(sorted: &[f64]) -> f64 {
    let rank = (0.95 * sorted.len() as f64).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

fn round_up_to_5(minutes: f64) -> u64 {
    ((minutes / 5.0).ceil() as u64).max(1) * 5
}

/// Does the job at `job_id` carry an `if:` condition? Unknown counts as yes (the safe side).
fn has_condition(pipeline: &Pipeline, job_id: &str) -> bool {
    serde_yaml::from_str::<Value>(&pipeline.source)
        .ok()
        .and_then(|doc| doc.get("jobs")?.get(job_id).map(|j| j.get("if").is_some()))
        .unwrap_or(true)
}

/// Audit timeouts against observed runs. Returns nothing when the history is too short.
pub fn audit(pipeline: &Pipeline, runs: &[RunRecord]) -> Vec<Issue> {
    if runs.len() < MIN_RUNS {
        return vec![];
    }
    let longest_minutes = runs.iter().map(|r| r.duration_seconds).max().unwrap_or(0) as f64 / 60.0;
    let mut ordinary: Vec<f64> = runs
        .iter()
        .filter(|r| r.attempt == 1 && r.duration_seconds >= TRIVIAL_SECONDS)
        .filter(|r| matches!(r.conclusion.as_deref(), Some("success") | Some("failure")))
        .map(|r| r.duration_seconds as f64 / 60.0)
        .collect();
    ordinary.sort_by(|a, b| a.partial_cmp(b).unwrap());

    let mut issues = Vec::new();
    for job in &pipeline.jobs {
        let timeout = match job.timeout_minutes {
            Some(t) if t >= MIN_TIMEOUT_MINUTES => t as f64,
            _ => continue,
        };
        if longest_minutes >= GUARD_SHARE * timeout {
            continue;
        }
        let single = pipeline.jobs.len() == 1 && !has_condition(pipeline, &job.id);
        let (reference, what) = if single {
            if ordinary.len() < MIN_RUNS {
                continue;
            }
            (percentile95(&ordinary), "95th-percentile run time")
        } else {
            (longest_minutes, "longest observed run")
        };
        if timeout < FACTOR * reference.max(0.5) {
            continue;
        }
        let suggested = round_up_to_5((3.0 * reference).max(1.5 * longest_minutes)).max(10);
        let (line, col) = pipeline.find_job_line(&job.id, "timeout-minutes");
        issues.push(Issue::for_job_with_code(
            Severity::Warning,
            &format!(
                "Job '{}' has timeout-minutes {} but the {} is {:.0} min over {} runs",
                job.id,
                timeout,
                what,
                reference,
                runs.len()
            ),
            &job.id,
            line,
            col,
            Some(format!(
                "Consider timeout-minutes: {suggested}. A run that hangs will then stop sooner instead of using \
                 up to {timeout} minutes of runner time"
            )),
            rule_codes::TIMEOUT_TOO_LOOSE,
        ));
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Job;

    fn run(conclusion: &str, seconds: u64) -> RunRecord {
        RunRecord {
            conclusion: Some(conclusion.to_string()),
            event: "push".to_string(),
            attempt: 1,
            duration_seconds: seconds,
        }
    }

    fn pipeline(jobs: Vec<(&str, Option<u64>)>, source: &str) -> Pipeline {
        Pipeline {
            jobs: jobs
                .into_iter()
                .map(|(id, t)| Job {
                    id: id.to_string(),
                    timeout_minutes: t,
                    ..Job::default()
                })
                .collect(),
            source: source.to_string(),
            ..Pipeline::default()
        }
    }

    fn history(seconds: u64, n: usize) -> Vec<RunRecord> {
        (0..n).map(|_| run("success", seconds)).collect()
    }

    const SINGLE: &str = "jobs:\n  build:\n    runs-on: ubuntu-latest\n    timeout-minutes: 360\n";

    #[test]
    fn flags_a_timeout_far_above_the_p95_of_a_single_job() {
        let p = pipeline(vec![("build", Some(360))], SINGLE);
        let issues = audit(&p, &history(9 * 60, 30));
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].rule_code, Some("PC025"));
        assert_eq!(issues[0].severity, Severity::Warning);
        assert!(issues[0]
            .suggestion
            .as_ref()
            .unwrap()
            .contains("timeout-minutes: 30"));
    }

    #[test]
    fn needs_enough_runs() {
        let p = pipeline(vec![("build", Some(360))], SINGLE);
        assert!(audit(&p, &history(540, 19)).is_empty());
    }

    #[test]
    fn short_timeouts_are_never_flagged() {
        let p = pipeline(vec![("build", Some(10))], SINGLE);
        assert!(audit(&p, &history(30, 40)).is_empty());
    }

    #[test]
    fn a_timeout_close_to_real_run_times_is_fine() {
        let p = pipeline(vec![("build", Some(60))], SINGLE);
        assert!(audit(&p, &history(20 * 60, 30)).is_empty());
    }

    #[test]
    fn a_run_that_reached_half_the_timeout_suppresses_the_flag_even_if_cancelled() {
        let p = pipeline(vec![("build", Some(360))], SINGLE);
        let mut runs = history(120, 40);
        runs.push(run("cancelled", 190 * 60)); // timed-out runs are reported as cancelled
        assert!(audit(&p, &runs).is_empty());
    }

    #[test]
    fn a_conditional_job_is_judged_by_the_longest_run_not_the_p95() {
        // 90 % of runs are 3-minute PR runs; the deploy job (only on main) takes 25 minutes.
        let source =
            "jobs:\n  deploy:\n    if: github.ref == 'refs/heads/main'\n    timeout-minutes: 60\n";
        let p = pipeline(vec![("deploy", Some(60))], source);
        let mut runs = history(180, 36);
        runs.extend(history(25 * 60, 4));
        assert!(
            audit(&p, &runs).is_empty(),
            "p95 would say 3 min and wrongly flag a 60 minute timeout"
        );
    }

    #[test]
    fn multi_job_workflows_use_the_longest_run_as_reference() {
        let source = "jobs:\n  a:\n    timeout-minutes: 120\n  b:\n    timeout-minutes: 120\n";
        let p = pipeline(vec![("a", Some(120)), ("b", Some(120))], source);
        let issues = audit(&p, &history(5 * 60, 30));
        assert_eq!(issues.len(), 2);
        assert!(issues[0].message.contains("longest observed run"));
    }

    #[test]
    fn suggestion_is_never_below_the_longest_run() {
        let p = pipeline(vec![("build", Some(360))], SINGLE);
        let mut runs = history(60, 30);
        runs.push(run("success", 40 * 60));
        let issues = audit(&p, &runs);
        // the longest run is 40 min, so the suggestion must cover 1.5 x 40 = 60.
        assert!(issues[0]
            .suggestion
            .as_ref()
            .unwrap()
            .contains("timeout-minutes: 60"));
    }

    #[test]
    fn parses_both_history_shapes_and_rejects_junk() {
        let bare = r#"[{"conclusion":"success","event":"push","attempt":1,"duration_seconds":60}]"#;
        let keyed = r#"{"ci.yml":[{"conclusion":null,"duration_seconds":5}]}"#;
        assert!(RunHistory::from_json(bare).unwrap().is_bare_array());
        let h = RunHistory::from_json(keyed).unwrap();
        assert_eq!(
            h.for_file(".github/workflows/ci.yml", false).unwrap().len(),
            1
        );
        assert!(h.for_file(".github/workflows/other.yml", false).is_none());
        let single = RunHistory::from_json(bare).unwrap();
        assert!(single.for_file("a.yml", true).is_some());
        assert!(single.for_file("a.yml", false).is_none());
        assert!(RunHistory::from_json("42").is_err());
        assert!(RunHistory::from_json("not json").is_err());
    }
}
