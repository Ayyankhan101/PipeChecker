use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use clap::ValueEnum;
use serde::{Deserialize, Serialize};

const VERSION: u32 = 1;
const BASELINE_RUNS: usize = 20;
const RECENT_RUNS: usize = 5;
const REQUIRED_RUNS: usize = BASELINE_RUNS + RECENT_RUNS;
const COOLDOWN_RUNS: usize = 5;
const MIN_DURATION_SECONDS: u64 = 30;

#[derive(Clone, Copy, ValueEnum)]
pub enum OutputFormat {
    Text,
    Json,
}

#[derive(Deserialize)]
struct History {
    version: u32,
    runs: Vec<Run>,
}

#[derive(Deserialize, PartialEq, Eq)]
struct Run {
    workflow_path: String,
    event: String,
    run_id: u64,
    completed_at_unix_seconds: u64,
    attempt: u32,
    status: String,
    duration_seconds: u64,
}

impl Run {
    fn valid(&self) -> bool {
        self.workflow_path
            .split('/')
            .all(|part| !matches!(part, "" | "." | ".."))
            && !self.workflow_path.contains(['\\', ':'])
            && !self.workflow_path.chars().any(char::is_control)
            && !self.event.is_empty()
            && self
                .event
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            && self.run_id > 0
            && self.completed_at_unix_seconds > 0
            && self.attempt > 0
            && !self.status.trim().is_empty()
    }

    fn comparable(&self) -> bool {
        self.attempt == 1
            && self.status == "success"
            && self.duration_seconds >= MIN_DURATION_SECONDS
    }
}

#[derive(Serialize)]
struct Report<'a> {
    version: u32,
    method: &'static str,
    groups: Vec<Group<'a>>,
}

#[derive(Serialize)]
struct Group<'a> {
    workflow_path: &'a str,
    event: &'a str,
    comparable_runs: usize,
    excluded_runs: usize,
    baseline_median_seconds: Option<f64>,
    recent_median_seconds: Option<f64>,
    last_alert_completed_at_unix_seconds: Option<u64>,
    state: State,
    reason: &'static str,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    InsufficientHistory,
    Stable,
    Slowdown,
    Cooldown,
}

impl State {
    fn reason(self) -> &'static str {
        match self {
            Self::InsufficientHistory => "need at least 25 comparable runs",
            Self::Stable => "recent median is below the slowdown threshold",
            Self::Slowdown => "recent median increased by at least 20% and 30 seconds",
            Self::Cooldown => "recent median is elevated during the five-run alert cooldown",
        }
    }
}

fn median(runs: &[&Run]) -> f64 {
    let mut durations: Vec<_> = runs.iter().map(|run| run.duration_seconds).collect();
    durations.sort_unstable();
    let middle = durations.len() / 2;
    match durations.len() % 2 {
        0 => (durations[middle - 1] as f64 + durations[middle] as f64) / 2.0,
        _ => durations[middle] as f64,
    }
}

fn assess<'a>(workflow_path: &'a str, event: &'a str, total_runs: &[&Run]) -> Group<'a> {
    let mut runs: Vec<_> = total_runs
        .iter()
        .copied()
        .filter(|r| r.comparable())
        .collect();
    runs.sort_unstable_by_key(|r| (r.completed_at_unix_seconds, r.run_id));
    let mut state = State::InsufficientHistory;
    let mut baseline = None;
    let mut recent = None;
    let mut last_alert = None;

    for (index, window) in runs.windows(REQUIRED_RUNS).enumerate() {
        let (previous, latest) = window.split_at(BASELINE_RUNS);
        let previous = median(previous);
        let latest = median(latest);
        baseline = Some(previous);
        recent = Some(latest);
        state = if latest - previous < f64::max(30.0, previous / 5.0) {
            State::Stable
        } else if last_alert.is_some_and(|last| index - last <= COOLDOWN_RUNS) {
            State::Cooldown
        } else {
            last_alert = Some(index);
            State::Slowdown
        };
    }

    Group {
        workflow_path,
        event,
        comparable_runs: runs.len(),
        excluded_runs: total_runs.len() - runs.len(),
        baseline_median_seconds: baseline,
        recent_median_seconds: recent,
        last_alert_completed_at_unix_seconds: last_alert
            .map(|index| runs[index + REQUIRED_RUNS - 1].completed_at_unix_seconds),
        state,
        reason: state.reason(),
    }
}

fn summarize(history: &History) -> Result<Report<'_>, String> {
    if history.version != VERSION {
        return Err(format!(
            "unsupported timing history version {} (expected {VERSION})",
            history.version
        ));
    }

    let mut groups: BTreeMap<_, Vec<_>> = BTreeMap::new();
    let mut seen = HashMap::new();
    for (index, run) in history.runs.iter().enumerate() {
        if !run.valid() {
            return Err(format!("invalid timing history record {}", index + 1));
        }
        if let Some(previous) = seen.insert((run.run_id, run.attempt), run) {
            if run != previous {
                return Err(format!(
                    "conflicting records for run {} attempt {}",
                    run.run_id, run.attempt
                ));
            }
            continue;
        }
        groups
            .entry((run.workflow_path.as_str(), run.event.as_str()))
            .or_default()
            .push(run);
    }

    Ok(Report {
        version: VERSION,
        method: "rolling_median",
        groups: groups
            .into_iter()
            .map(|((path, event), runs)| assess(path, event, &runs))
            .collect(),
    })
}

pub fn run(path: &Path, format: OutputFormat) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !text.trim_start().starts_with('{') {
        return Err(format!(
            "{}: timing history must be an object with a version and runs array",
            path.display()
        ));
    }
    let history: History =
        serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    let report = summarize(&history)?;
    match format {
        OutputFormat::Json => println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        ),
        OutputFormat::Text => {
            if report.groups.is_empty() {
                println!("No workflow runs in timing history.");
            }
            for group in report.groups {
                println!(
                    "{} ({}) — {} ({} comparable, {} excluded)",
                    group.workflow_path,
                    group.event,
                    group.reason,
                    group.comparable_runs,
                    group.excluded_runs
                );
                if let (Some(previous), Some(recent)) =
                    (group.baseline_median_seconds, group.recent_median_seconds)
                {
                    println!("  Median duration: {previous:.1}s baseline, {recent:.1}s recently");
                }
            }
        }
    }
    Ok(())
}
