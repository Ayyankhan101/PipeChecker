use crate::config::Rules;
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provider {
    #[default]
    GitHubActions,
    GitLabCI,
    CircleCI,
}

/// GitLab CI rule condition from `rules:` blocks
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RuleCondition {
    /// The `when:` value (e.g., "on_success", "manual", "always", "never", "delayed")
    pub when: Option<String>,
    /// The `if:` condition string
    pub if_condition: Option<String>,
    /// The `exists:` list of file paths
    pub exists: Option<Vec<String>>,
    /// The `allow_failure:` setting
    pub allow_failure: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

/// Location of an issue within a YAML file
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Location {
    /// 1-based line number
    pub line: usize,
    /// 1-based column number
    pub column: usize,
    /// Job ID this issue belongs to (if applicable)
    pub job: Option<String>,
}

/// A single issue found during auditing
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Issue {
    pub severity: Severity,
    pub message: String,
    pub location: Option<Location>,
    pub suggestion: Option<String>,
    /// Short machine-readable rule code, e.g. "PC001"
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule_code: Option<&'static str>,
    /// The learned detector's score (0 to 1) when a model decided this finding, as in PC006. Absent for the exact,
    /// rule-based checks: they are deterministic, so they carry no probability.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ml_score: Option<f32>,
}

/// Rule code constants — each auditor assigns one of these to its issues.
pub mod rule_codes {
    pub const EMPTY_PIPELINE: &str = "PC001";
    pub const DUPLICATE_JOB_ID: &str = "PC002";
    pub const EMPTY_JOB_STEPS: &str = "PC003";
    pub const MISSING_DEPENDENCY: &str = "PC004";
    pub const CIRCULAR_DEPENDENCY: &str = "PC005";
    pub const HARDCODED_SECRET: &str = "PC006";
    pub const SECRET_REFERENCE: &str = "PC007";
    pub const UNDECLARED_ENV_VAR: &str = "PC008";
    pub const UNPINNED_ACTION: &str = "PC009";
    pub const DOCKER_LATEST_TAG: &str = "PC010";
    pub const MISSING_TIMEOUT: &str = "PC011";
    pub const MISSING_TRIGGER: &str = "PC012";
    pub const MISSING_RUNS_ON: &str = "PC013";
    pub const MISSING_PERMISSIONS: &str = "PC014";
    pub const INVALID_YAML: &str = "PC015";
    pub const CONCURRENCY_CANCEL_MISSING: &str = "PC016";
    pub const CACHE_STATIC_KEY: &str = "PC017";
    pub const ARTIFACT_NO_RETENTION: &str = "PC018";
    pub const DEPRECATED_ACTION: &str = "PC019";
    pub const EXCESSIVE_TIMEOUT: &str = "PC020";
    pub const MISSING_CONCURRENCY: &str = "PC021";
    pub const LARGE_MATRIX_NO_FAILFAST: &str = "PC022";
    pub const PR_TARGET_INSECURE: &str = "PC023";
    pub const TIMEOUT_TOO_LOOSE: &str = "PC025";
    pub const UNKNOWN_KEY: &str = "PC026";
    pub const MISSING_KEY: &str = "PC027";
    pub const GITLAB_INCLUDE: &str = "PC028";
    pub const SCRIPT_INJECTION: &str = "PC029";
    pub const CHECKOUT_CREDENTIALS: &str = "PC030";
    pub const MOVING_ACTION_REF: &str = "PC031";
    pub const ACTION_NOT_SHA: &str = "PC032";

    /// Every code a finding can carry (PC024 was retired and is not reused). Config checks against this.
    pub const ALL: &[&str] = &[
        "PC001", "PC002", "PC003", "PC004", "PC005", "PC006", "PC007", "PC008", "PC009", "PC010",
        "PC011", "PC012", "PC013", "PC014", "PC015", "PC016", "PC017", "PC018", "PC019", "PC020",
        "PC021", "PC022", "PC023", "PC025", "PC026", "PC027", "PC028", "PC029", "PC030", "PC031",
        "PC032",
    ];
}

impl Issue {
    /// Create an issue with location info for a specific job
    pub fn for_job(
        severity: Severity,
        message: &str,
        job_id: &str,
        line: usize,
        column: usize,
        suggestion: Option<String>,
    ) -> Self {
        Issue {
            severity,
            message: message.to_string(),
            location: Some(Location {
                line,
                column,
                job: Some(job_id.to_string()),
            }),
            suggestion,
            rule_code: None,
            ml_score: None,
        }
    }

    /// Create an issue with location info and a rule code
    pub fn for_job_with_code(
        severity: Severity,
        message: &str,
        job_id: &str,
        line: usize,
        column: usize,
        suggestion: Option<String>,
        code: &'static str,
    ) -> Self {
        Issue {
            severity,
            message: message.to_string(),
            location: Some(Location {
                line,
                column,
                job: Some(job_id.to_string()),
            }),
            suggestion,
            rule_code: Some(code),
            ml_score: None,
        }
    }

    /// Attach the learned detector's score to this issue.
    pub fn with_ml_score(mut self, score: Option<f32>) -> Self {
        self.ml_score = score;
        self
    }

    /// Create an issue without location
    pub fn new(severity: Severity, message: &str, suggestion: Option<String>) -> Self {
        Issue {
            severity,
            message: message.to_string(),
            location: None,
            suggestion,
            rule_code: None,
            ml_score: None,
        }
    }

    /// Create an issue without location, with a rule code
    pub fn with_code(
        severity: Severity,
        message: &str,
        suggestion: Option<String>,
        code: &'static str,
    ) -> Self {
        Issue {
            severity,
            message: message.to_string(),
            location: None,
            suggestion,
            rule_code: Some(code),
            ml_score: None,
        }
    }
}

impl Pipeline {
    /// Find the 1-based line and column of a key within the source
    pub fn find_line(&self, key: &str) -> (usize, usize) {
        for (idx, line) in self.source.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.starts_with(key) {
                let column = line.len() - trimmed.len() + 1;
                return (idx + 1, column);
            }
        }
        (0, 0)
    }

    /// Find the line containing a job ID's key (e.g. job_id + ":" or job_id + "\n")
    pub fn find_job_line(&self, job_id: &str, key_hint: &str) -> (usize, usize) {
        let mut job_line = 0;
        let mut job_indent = 0;

        for (idx, line) in self.source.lines().enumerate() {
            let trimmed = line.trim_start();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }

            // Detect job block start: "  job_id:"
            let prefix = format!("{}:", job_id);
            if trimmed.starts_with(&prefix) {
                let remainder = &trimmed[prefix.len()..];
                if remainder.is_empty() || remainder.starts_with(char::is_whitespace) {
                    job_line = idx + 1;
                    job_indent = line.len() - trimmed.len();
                    break;
                }
            }
        }

        if job_line > 0 {
            // Search for key_hint within the job block
            for (idx, line) in self.source.lines().enumerate().skip(job_line) {
                let trimmed = line.trim_start();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }

                let current_indent = line.len() - trimmed.len();
                // If we've reached a line with the same or less indentation as the job ID, we've left the job block
                if current_indent <= job_indent {
                    break;
                }

                if trimmed.starts_with(&format!("{}:", key_hint)) {
                    let column = current_indent + 1;
                    return (idx + 1, column);
                }
            }
            // If hint not found in block, return the job header line
            let column = job_indent + 1;
            return (job_line, column);
        }

        (0, 0)
    }

    /// Find the 1-based line and column of one entry inside a job's block: the `occurrence`-th (0-based) line whose
    /// text, after an optional `- `, starts with `key:` and holds `value`. Use it where the same value can appear
    /// more than once in a job (the same action in two steps), counting the earlier repeats for `occurrence`.
    ///
    /// The job's block is the one under the top-level `jobs:` key, so a trigger or an input with the same name as the
    /// job does not take its place. `value` must stand alone on the line: `owner/tool@main` does not match inside
    /// `owner/tool@main-x`. Falls back to [`Pipeline::find_job_line`] when no line matches.
    pub fn find_job_value_line(
        &self,
        job_id: &str,
        key: &str,
        value: &str,
        occurrence: usize,
    ) -> (usize, usize) {
        // the job's header line under `jobs:`; a file without one is searched the way `find_job_line` searches
        let header =
            job_header(&self.source, job_id).or_else(|| first_line_named(&self.source, job_id));

        if let Some((job_idx, job_indent)) = header {
            let mut seen = 0;
            for (idx, line) in self.source.lines().enumerate().skip(job_idx + 1) {
                let trimmed = line.trim_start();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                let indent = line.len() - trimmed.len();
                if indent <= job_indent {
                    break;
                }
                let entry = trimmed
                    .strip_prefix("- ")
                    .map_or(trimmed, |rest| rest.trim_start());
                let is_key = entry
                    .strip_prefix(key)
                    .is_some_and(|rest| rest.starts_with(':'));
                if is_key && holds_alone(entry, value) {
                    if seen == occurrence {
                        return (idx + 1, indent + 1);
                    }
                    seen += 1;
                }
            }
        }
        self.find_job_line(job_id, key)
    }
}

/// Where a job starts in a workflow's text: the 0-based index and the indent of its header line (`build:`, `"build":`
/// or `'build':`) directly under the top-level `jobs:` key.
///
/// The job indent is the indent of the first line after `jobs:`; only a line at exactly that indent counts, so a key
/// of the same name deeper down (an `outputs:` entry, a `with:` input) or above `jobs:` (a trigger such as
/// `release:`, a `workflow_dispatch` input) is never taken for the job. The search ends at the next top-level key.
/// `None` when there is no top-level `jobs:` or no such job under it (a flow-style `jobs: {..}`, for example).
fn job_header(source: &str, job_id: &str) -> Option<(usize, usize)> {
    let mut lines = source.lines().enumerate().filter(|(_, line)| {
        let trimmed = line.trim_start();
        !trimmed.is_empty() && !trimmed.starts_with('#')
    });
    lines.find(|(_, line)| {
        line.strip_prefix("jobs:")
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    })?;
    let names = [
        job_id.to_string(),
        format!("\"{job_id}\""),
        format!("'{job_id}'"),
    ];
    let mut job_indent = None;
    for (idx, line) in lines {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if indent == 0 {
            return None;
        }
        if indent != *job_indent.get_or_insert(indent) {
            continue;
        }
        let is_header = names.iter().any(|name| {
            trimmed
                .strip_prefix(name.as_str())
                .and_then(|rest| rest.strip_prefix(':'))
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        });
        if is_header {
            return Some((idx, indent));
        }
    }
    None
}

/// The first line that starts with `job_id:`, wherever it is in the file: how [`Pipeline::find_job_line`] finds a job.
/// Used when [`job_header`] finds nothing.
fn first_line_named(source: &str, job_id: &str) -> Option<(usize, usize)> {
    let prefix = format!("{job_id}:");
    source.lines().enumerate().find_map(|(idx, line)| {
        let trimmed = line.trim_start();
        let rest = trimmed.strip_prefix(&prefix)?;
        (rest.is_empty() || rest.starts_with(char::is_whitespace))
            .then_some((idx, line.len() - trimmed.len()))
    })
}

/// True when `text` holds `value` and no character of an action reference (a letter, digit or one of `-_./@`) touches
/// it on either side, so `owner/tool@main` is not found inside `owner/tool@main-x`.
fn holds_alone(text: &str, value: &str) -> bool {
    let continues = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '@');
    text.match_indices(value).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(continues)
            && !text[at + value.len()..]
                .chars()
                .next()
                .is_some_and(continues)
    })
}

#[derive(Debug, Clone, Copy)]
pub struct AuditOptions {
    pub check_docker_images: bool,
    pub strict_mode: bool,
    /// Rule toggles loaded from config file
    pub rules: Option<Rules>,
}

impl Default for AuditOptions {
    fn default() -> Self {
        Self {
            check_docker_images: true,
            strict_mode: false,
            rules: None,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct AuditResult {
    pub provider: Provider,
    pub issues: Vec<Issue>,
    pub summary: String,
    /// Time taken to perform the audit
    #[serde(skip)]
    pub elapsed: Duration,
}

impl AuditResult {
    /// Recount the one-line summary after `issues` was filtered or re-levelled.
    pub fn refresh_summary(&mut self) {
        self.summary = crate::generate_summary(&self.issues);
    }
}

/// Common pipeline representation
#[derive(Debug, Default)]
pub struct Pipeline {
    pub provider: Provider,
    pub jobs: Vec<Job>,
    pub env: Vec<EnvVar>,
    /// Raw YAML content, for computing line locations
    pub source: String,
    /// Whether this is a reusable workflow (GitHub Actions `on: workflow_call`)
    pub is_reusable: bool,
    /// Inputs defined in `workflow_call` trigger (GitHub Actions)
    pub workflow_call_inputs: Vec<String>,
    /// Secrets defined in `workflow_call` trigger (GitHub Actions)
    pub workflow_call_secrets: Vec<String>,
    /// GitLab CI workflow:rules parsed from top-level `workflow:rules:`
    pub workflow_rules: Vec<RuleCondition>,
}

#[derive(Debug, Default)]
pub struct Job {
    pub id: String,
    pub name: Option<String>,
    pub depends_on: Vec<String>,
    pub steps: Vec<Step>,
    pub env: Vec<EnvVar>,
    /// Docker image used in job-level `container:` (GitHub Actions)
    pub container_image: Option<String>,
    /// Docker images used in job-level `services:` (GitHub Actions)
    pub service_images: Vec<String>,
    /// Timeout in minutes for the job (GitHub Actions `timeout-minutes`)
    pub timeout_minutes: Option<u64>,
    /// GitLab CI `rules:` conditions
    pub rules: Vec<RuleCondition>,
    /// Reusable workflow called by this job (GitHub Actions job-level `uses:`).
    /// Such jobs have no `steps`, `runs-on` or `timeout-minutes` by design.
    pub reusable_workflow: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Step {
    pub name: Option<String>,
    pub uses: Option<String>,
    pub run: Option<String>,
    pub env: Vec<EnvVar>,
    /// Raw `with:` block as YAML, for secret scanning
    pub with_inputs: Option<serde_yaml::Value>,
}

#[derive(Debug, Clone)]
pub struct EnvVar {
    pub key: String,
    pub value: String,
    pub is_secret: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- Issue constructor tests ---

    #[test]
    fn test_issue_new_without_location() {
        let issue = Issue::new(
            Severity::Error,
            "something broke",
            Some("fix it".to_string()),
        );

        assert_eq!(issue.severity, Severity::Error);
        assert_eq!(issue.message, "something broke");
        assert!(issue.location.is_none());
        assert_eq!(issue.suggestion, Some("fix it".to_string()));
    }

    #[test]
    fn test_issue_new_no_suggestion() {
        let issue = Issue::new(Severity::Warning, "watch out", None);

        assert_eq!(issue.severity, Severity::Warning);
        assert!(issue.suggestion.is_none());
        assert!(issue.location.is_none());
    }

    #[test]
    fn test_issue_for_job() {
        let issue = Issue::for_job(
            Severity::Error,
            "cycle detected",
            "build",
            10,
            3,
            Some("break the cycle".to_string()),
        );

        assert_eq!(issue.severity, Severity::Error);
        assert_eq!(issue.message, "cycle detected");
        assert!(issue.location.is_some());
        let loc = issue.location.as_ref().unwrap();
        assert_eq!(loc.line, 10);
        assert_eq!(loc.column, 3);
        assert_eq!(loc.job, Some("build".to_string()));
        assert_eq!(issue.suggestion, Some("break the cycle".to_string()));
    }

    #[test]
    fn test_issue_for_job_no_suggestion() {
        let issue = Issue::for_job(Severity::Warning, "missing step", "test", 5, 1, None);

        assert_eq!(issue.message, "missing step");
        assert!(issue.suggestion.is_none());
        assert!(issue.location.is_some());
    }

    // --- find_job_value_line ---

    #[test]
    fn find_job_value_line_counts_repeats_stays_in_its_job_and_falls_back() {
        let src = "on: push\njobs:\n  a:\n    steps:\n      - uses: x/y@main\n      - uses: x/y@main\n  b:\n    steps:\n      - uses: x/y@main\n";
        let p = crate::parsers::parse(src, Provider::GitHubActions).unwrap();
        assert_eq!(p.find_job_value_line("a", "uses", "x/y@main", 0), (5, 7));
        assert_eq!(p.find_job_value_line("a", "uses", "x/y@main", 1), (6, 7));
        assert_eq!(p.find_job_value_line("b", "uses", "x/y@main", 0), (9, 7));
        // a repeat that does not exist, a value that is not there and a job that is not there fall back
        let header = p.find_job_line("a", "uses");
        assert_eq!(p.find_job_value_line("a", "uses", "x/y@main", 2), header);
        assert_eq!(p.find_job_value_line("a", "uses", "x/y@v1", 0), header);
        assert_eq!(p.find_job_value_line("zzz", "uses", "x/y@main", 0), (0, 0));
    }

    // --- job_header ---

    #[test]
    fn job_header_needs_a_top_level_jobs_key() {
        assert_eq!(job_header("on: push\nbuild:\n  steps: []\n", "build"), None);
        // `jobs:` nested under something else is not the top-level key
        assert_eq!(
            job_header("x:\n  jobs:\n    build:\n      a: 1\n", "build"),
            None
        );
    }

    #[test]
    fn job_header_returns_the_line_index_and_indent_and_takes_quoted_ids() {
        let src = "on: push\njobs:\n  # first\n  \"build\":\n    steps: []\n  'test':\n    steps: []\n  lint: # why\n    steps: []\n";
        assert_eq!(job_header(src, "build"), Some((3, 2)));
        assert_eq!(job_header(src, "test"), Some((5, 2)));
        assert_eq!(job_header(src, "lint"), Some((7, 2)));
        assert_eq!(job_header(src, "missing"), None);
    }

    #[test]
    fn job_header_does_not_match_a_longer_job_id_that_starts_the_same() {
        let src = "on: push\njobs:\n  build-docs:\n    steps: []\n  build:\n    steps: []\n";
        assert_eq!(job_header(src, "build"), Some((4, 2)));
        assert_eq!(
            job_header("on: push\njobs:\n  build-docs:\n    steps: []\n", "build"),
            None
        );
    }

    #[test]
    fn job_header_ignores_a_same_named_key_nested_deeper_or_outside_jobs() {
        let src = "on:\n  build:\n    x: 1\njobs:\n  a:\n    outputs:\n      build: y\n  build:\n    steps: []\nenv:\n  later: 1\n";
        assert_eq!(job_header(src, "build"), Some((7, 2)));
        // a key after `jobs:` ends is not a job
        let src = "jobs:\n  a:\n    steps: []\nenv:\n  late:\n    x: 1\n";
        assert_eq!(job_header(src, "late"), None);
    }

    // --- Location tests ---

    #[test]
    fn test_location_default() {
        let loc = Location::default();
        assert_eq!(loc.line, 0);
        assert_eq!(loc.column, 0);
        assert!(loc.job.is_none());
    }

    // --- Issue with full location ---

    #[test]
    fn test_issue_with_explicit_location() {
        let issue = Issue {
            severity: Severity::Info,
            message: "info message".to_string(),
            location: Some(Location {
                line: 42,
                column: 7,
                job: Some("deploy".to_string()),
            }),
            suggestion: None,
            rule_code: None,
            ml_score: None,
        };

        assert_eq!(issue.location.as_ref().unwrap().line, 42);
        assert_eq!(issue.location.as_ref().unwrap().column, 7);
    }

    // --- Pipeline::find_line tests ---

    #[test]
    fn test_pipeline_find_line_basic() {
        let source = "name: CI\njobs:\n  build:\n    runs-on: ubuntu";
        let pipeline = Pipeline {
            source: source.to_string(),
            ..Default::default()
        };

        let (line, col) = pipeline.find_line("jobs:");
        assert_eq!(line, 2);
        assert_eq!(col, 1);
    }

    #[test]
    fn test_pipeline_find_line_indented() {
        let source = "name: CI\njobs:\n  build:\n    runs-on: ubuntu";
        let pipeline = Pipeline {
            source: source.to_string(),
            ..Default::default()
        };

        let (line, col) = pipeline.find_line("runs-on:");
        assert_eq!(line, 4);
        assert_eq!(col, 5);
    }

    #[test]
    fn test_pipeline_find_line_not_found() {
        let source = "name: CI\non: push";
        let pipeline = Pipeline {
            source: source.to_string(),
            ..Default::default()
        };

        let (line, col) = pipeline.find_line("missing:");
        assert_eq!(line, 0);
        assert_eq!(col, 0);
    }

    // --- Pipeline::find_job_line tests ---

    #[test]
    fn test_pipeline_find_job_line_returns_hint_line() {
        // find_job_line now finds the specific line of the key_hint within the job block
        let source = "jobs:\n  build:\n    runs-on: ubuntu\n    steps:";
        let pipeline = Pipeline {
            source: source.to_string(),
            ..Default::default()
        };

        let (line, col) = pipeline.find_job_line("build", "runs-on");
        // Returns the hint line (runs-on:), not the job header
        assert_eq!(line, 3);
        assert_eq!(col, 5);
    }

    #[test]
    fn test_pipeline_find_job_line_scoped_to_correct_job() {
        // "build-extra:" has a "runs-on" but we want the one under "build:"
        let source = "jobs:\n  build-extra:\n    runs-on: ubuntu\n  build:\n    runs-on: ubuntu";
        let pipeline = Pipeline {
            source: source.to_string(),
            ..Default::default()
        };

        let (line, _col) = pipeline.find_job_line("build", "runs-on");
        // Should find the "runs-on" on line 5 (under "build:"), not line 3
        assert_eq!(line, 5);
    }

    #[test]
    fn test_pipeline_find_job_line_no_job_match_returns_zero() {
        // When job_id isn't found, it should not leak hints from other jobs
        let source = "jobs:\n  build:\n    runs-on: ubuntu";
        let pipeline = Pipeline {
            source: source.to_string(),
            ..Default::default()
        };

        let (line, col) = pipeline.find_job_line("deploy", "runs-on");
        assert_eq!(line, 0);
        assert_eq!(col, 0);
    }

    #[test]
    fn test_pipeline_find_job_line_not_found_at_all() {
        let source = "jobs:\n  build:\n    runs-on: ubuntu";
        let pipeline = Pipeline {
            source: source.to_string(),
            ..Default::default()
        };

        let (line, col) = pipeline.find_job_line("deploy", "steps");
        assert_eq!(line, 0);
        assert_eq!(col, 0);
    }

    // --- Severity equality tests ---

    #[test]
    fn test_severity_equality() {
        assert_eq!(Severity::Error, Severity::Error);
        assert_ne!(Severity::Error, Severity::Warning);
        assert_ne!(Severity::Warning, Severity::Info);
    }

    #[test]
    fn test_severity_clone() {
        let s = Severity::Error;
        assert_eq!(s.clone(), Severity::Error);
    }

    // --- EnvVar tests ---

    #[test]
    fn test_env_var_creation() {
        let env = EnvVar {
            key: "API_KEY".to_string(),
            value: "secret123".to_string(),
            is_secret: true,
        };

        assert_eq!(env.key, "API_KEY");
        assert_eq!(env.value, "secret123");
        assert!(env.is_secret);
    }

    // --- Step tests ---

    #[test]
    fn test_step_with_all_fields() {
        let step = Step {
            name: Some("Build".to_string()),
            uses: Some("actions/checkout@v4".to_string()),
            ..Default::default()
        };

        assert_eq!(step.name, Some("Build".to_string()));
        assert_eq!(step.uses, Some("actions/checkout@v4".to_string()));
        assert!(step.run.is_none());
    }

    #[test]
    fn test_step_with_run_command() {
        let step = Step {
            name: Some("Test".to_string()),
            run: Some("cargo test".to_string()),
            env: vec![EnvVar {
                key: "RUST_BACKTRACE".to_string(),
                value: "1".to_string(),
                is_secret: false,
            }],
            ..Default::default()
        };

        assert_eq!(step.run, Some("cargo test".to_string()));
        assert_eq!(step.env.len(), 1);
    }

    // --- Job tests ---

    #[test]
    fn test_job_with_dependencies() {
        let job = Job {
            id: "deploy".to_string(),
            name: Some("Deploy".to_string()),
            depends_on: vec!["build".to_string(), "test".to_string()],
            ..Default::default()
        };

        assert_eq!(job.depends_on.len(), 2);
        assert!(job.depends_on.contains(&"build".to_string()));
        assert!(job.depends_on.contains(&"test".to_string()));
    }

    #[test]
    fn test_job_with_container_and_services() {
        let job = Job {
            id: "ci".to_string(),
            container_image: Some("node:18".to_string()),
            service_images: vec!["postgres:15".to_string(), "redis:7".to_string()],
            ..Default::default()
        };

        assert_eq!(job.container_image, Some("node:18".to_string()));
        assert_eq!(job.service_images.len(), 2);
    }

    // --- Provider tests ---

    #[test]
    fn test_provider_clone() {
        let p = Provider::GitHubActions;
        assert_eq!(p.clone(), Provider::GitHubActions);
    }

    #[test]
    fn test_provider_equality() {
        assert_eq!(Provider::GitLabCI, Provider::GitLabCI);
        assert_ne!(Provider::GitHubActions, Provider::CircleCI);
    }
}
