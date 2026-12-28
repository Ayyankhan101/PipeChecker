use crate::config::Rules;
use crate::lines;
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
    ///
    /// For GitHub Actions the job is the one under the top-level `jobs:` key, so a trigger, an `outputs:` key or an
    /// input with the same name does not take its place; a file where that finds nothing is searched the old way, and
    /// so is every other provider's.
    pub fn find_job_line(&self, job_id: &str, key_hint: &str) -> (usize, usize) {
        let (job_line, job_indent) = self
            .job_header_line(job_id)
            .or_else(|| {
                first_line_named(&self.source, job_id).map(|(idx, indent)| (idx + 1, indent))
            })
            .unwrap_or((0, 0));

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

    /// The 1-based line and indent of the job's header: under `jobs:` for GitHub Actions, `None` for another provider
    /// or when the file has no such job there.
    fn job_header_line(&self, job_id: &str) -> Option<(usize, usize)> {
        if self.provider != Provider::GitHubActions {
            return None;
        }
        lines::job_header(&self.source, job_id).map(|(idx, indent)| (idx + 1, indent))
    }

    /// The first and last line of step `step_index` of job `job_id`, when the text can say: GitHub Actions, as many
    /// step items in the job's `steps:` list as the parser found steps, and every step's `uses:` written in its own
    /// lines (a list that was read one step off would put a finding on another step's lines).
    fn step_span(&self, job_id: &str, step_index: usize) -> Option<(usize, usize)> {
        if self.provider != Provider::GitHubActions {
            return None;
        }
        let job = self.jobs.iter().find(|job| job.id == job_id)?;
        let spans = lines::step_spans(&self.source, job_id);
        if spans.len() != job.steps.len() {
            return None;
        }
        let uses: Vec<Option<&str>> = job.steps.iter().map(|step| step.uses.as_deref()).collect();
        if !lines::spans_match_uses(&self.source, &spans, &uses) {
            return None;
        }
        spans.get(step_index).copied()
    }

    /// Where a finding about a step goes when the step's own lines cannot be told: the job's header line (GitHub
    /// Actions), else what [`Pipeline::find_job_line`] gives.
    fn step_fallback(&self, job_id: &str, key: &str) -> (usize, usize) {
        match self.job_header_line(job_id) {
            Some((line, indent)) => (line, indent + 1),
            None => self.find_job_line(job_id, key),
        }
    }

    /// Line of `key:` in step `step_index` (0-based) of job `job_id`; if the step has no such key, the step's first
    /// line. Another provider, or a job whose `steps:` list cannot be matched to its parsed steps (a flow-style list,
    /// an alias that changes the count), gets the job's line.
    pub fn step_line(&self, job_id: &str, step_index: usize, key: &str) -> (usize, usize) {
        match self.step_span(job_id, step_index) {
            Some((first, last)) => lines::key_in(&self.source, first, last, key)
                .unwrap_or_else(|| lines::line_start(&self.source, first)),
            None if self.provider == Provider::GitHubActions => self.step_fallback(job_id, key),
            None => self.find_job_line(job_id, key),
        }
    }

    /// Line of the entry `key` under `parent:` (`env` or `with`) in that step; falls back to
    /// `step_line(job_id, step_index, parent)`.
    pub fn step_entry_line(
        &self,
        job_id: &str,
        step_index: usize,
        parent: &str,
        key: &str,
    ) -> (usize, usize) {
        self.step_span(job_id, step_index)
            .and_then(|(first, last)| lines::entry_in(&self.source, first, last, parent, key))
            .unwrap_or_else(|| self.step_line(job_id, step_index, parent))
    }

    /// Line of the entry `key` under the job's own `parent:` block (not inside its steps). When the entry has no line of
    /// its own (flow style, `env: {A: x}`), GitHub Actions gives the job's own `parent:` line, never a step's; when the
    /// job has no such key, and for every other provider, `find_job_line(job_id, parent)`.
    pub fn job_entry_line(&self, job_id: &str, parent: &str, key: &str) -> (usize, usize) {
        if self.provider == Provider::GitHubActions {
            if let Some(found) = lines::job_entry(&self.source, job_id, parent, key)
                .or_else(|| lines::job_key(&self.source, job_id, parent))
            {
                return found;
            }
        }
        self.find_job_line(job_id, parent)
    }

    /// Line of the entry `key` under the top-level `parent:` block. GitHub Actions: falls back to the line of
    /// `parent:`. Other providers: `(0, 0)`, as the old search for an indented key never found it.
    pub fn top_entry_line(&self, parent: &str, key: &str) -> (usize, usize) {
        if self.provider != Provider::GitHubActions {
            return (0, 0);
        }
        lines::top_entry(&self.source, parent, key)
            .or_else(|| lines::top_key(&self.source, parent))
            .unwrap_or((0, 0))
    }
}

/// The first line that starts with `job_id:`, wherever it is in the file: how [`Pipeline::find_job_line`] finds a job.
/// Used for every provider but GitHub Actions, and by GitHub Actions when `lines::job_header` finds nothing.
fn first_line_named(source: &str, job_id: &str) -> Option<(usize, usize)> {
    let prefix = format!("{job_id}:");
    source.lines().enumerate().find_map(|(idx, line)| {
        let trimmed = line.trim_start();
        let rest = trimmed.strip_prefix(&prefix)?;
        (rest.is_empty() || rest.starts_with(char::is_whitespace))
            .then_some((idx, line.len() - trimmed.len()))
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

    // --- step and entry lines ---

    const FILE: &str = "on: push\nenv:\n  TOP: 1\njobs:\n  build:\n    env:\n      JOB: 1\n    steps:\n      - uses: a/b@v1\n        with:\n          x: 1\n      - name: n\n        run: make\n        env:\n          STEP: 1\n";

    fn pipeline(source: &str, provider: Provider) -> Pipeline {
        let mut p = crate::parsers::parse(source, provider).unwrap();
        p.provider = provider;
        p
    }

    #[test]
    fn step_line_is_the_line_of_the_key_in_that_step() {
        let p = pipeline(FILE, Provider::GitHubActions);
        assert_eq!(p.step_line("build", 0, "uses"), (9, 7));
        assert_eq!(p.step_line("build", 1, "run"), (13, 9));
        // a key the step does not have: the step's first line
        assert_eq!(p.step_line("build", 1, "uses"), (12, 7));
        assert_eq!(p.step_line("build", 0, "with"), (10, 9));
    }

    #[test]
    fn step_entry_line_is_the_entry_and_falls_back_to_its_parent_then_the_step() {
        let p = pipeline(FILE, Provider::GitHubActions);
        assert_eq!(p.step_entry_line("build", 0, "with", "x"), (11, 11));
        assert_eq!(p.step_entry_line("build", 1, "env", "STEP"), (15, 11));
        // an entry the text does not show: the parent's line
        assert_eq!(p.step_entry_line("build", 1, "env", "OTHER"), (14, 9));
        // no such parent in the step: the step's first line
        assert_eq!(p.step_entry_line("build", 0, "env", "x"), (9, 7));
    }

    #[test]
    fn job_entry_and_top_entry_lines() {
        let p = pipeline(FILE, Provider::GitHubActions);
        assert_eq!(p.job_entry_line("build", "env", "JOB"), (7, 7));
        // the job's `env:` line when the entry is not shown, not the step's
        assert_eq!(p.job_entry_line("build", "env", "STEP"), (6, 5));
        assert_eq!(p.top_entry_line("env", "TOP"), (3, 3));
        assert_eq!(p.top_entry_line("env", "MISSING"), (2, 1));
    }

    #[test]
    fn job_entry_line_falls_back_to_the_jobs_own_key_and_not_one_of_a_step() {
        // the job's `env:` comes after its steps and is written in flow style: no entry line to give
        let src = "on: push\njobs:\n  build:\n    steps:\n      - run: x\n        env:\n          A: 1\n    env: {B: 2}\n";
        let p = pipeline(src, Provider::GitHubActions);
        assert_eq!(p.job_entry_line("build", "env", "B"), (8, 5));
        // a quoted entry key is an entry
        let src = "on: push\njobs:\n  build:\n    steps:\n      - run: x\n        env:\n          A: 1\n    env:\n      \"B\": 2\n";
        let p = pipeline(src, Provider::GitHubActions);
        assert_eq!(p.job_entry_line("build", "env", "B"), (9, 7));
        // no `env:` of the job's own: the old search
        let src =
            "on: push\njobs:\n  build:\n    steps:\n      - run: x\n        env:\n          A: 1\n";
        let p = pipeline(src, Provider::GitHubActions);
        assert_eq!(
            p.job_entry_line("build", "env", "A"),
            p.find_job_line("build", "env")
        );
    }

    #[test]
    fn a_step_list_the_scanner_reads_one_step_off_gets_the_jobs_header() {
        // the quoted `run:` runs over two lines and the second one is less indented than the items:
        // the scanner sees three items, the parser three steps, but the third item is another step's text
        let src = "on: push\njobs:\n  build:\n    steps:\n      - run: \"echo a\n      - uses: fake/x\"\n      - run: \"echo b\n    c\"\n      - uses: owner/real\n";
        let p = pipeline(src, Provider::GitHubActions);
        assert_eq!(p.jobs[0].steps.len(), 3);
        assert_eq!(p.step_line("build", 2, "uses"), (3, 3));
    }

    #[test]
    fn a_step_list_the_parser_counts_differently_falls_back_to_the_jobs_header() {
        // a flow-style list has no items of its own to find
        let flow = "on: push\njobs:\n  build:\n    runs-on: x\n    steps: [{uses: a/b}]\n";
        let p = pipeline(flow, Provider::GitHubActions);
        assert_eq!(p.step_line("build", 0, "uses"), (3, 3));
        assert_eq!(p.step_entry_line("build", 0, "with", "x"), (3, 3));
        // a job that is not there at all
        assert_eq!(p.step_line("zzz", 0, "uses"), (0, 0));
    }

    #[test]
    fn another_provider_keeps_the_old_lookups() {
        let gitlab = "stages:\n  - build\nbuild:\n  stage: build\n  script:\n    - echo hi\n";
        let p = pipeline(gitlab, Provider::GitLabCI);
        assert_eq!(
            p.step_line("build", 0, "script"),
            p.find_job_line("build", "script")
        );
        assert_eq!(
            p.step_entry_line("build", 0, "env", "X"),
            p.find_job_line("build", "env")
        );
        assert_eq!(
            p.job_entry_line("build", "env", "X"),
            p.find_job_line("build", "env")
        );
        assert_eq!(p.top_entry_line("env", "X"), (0, 0));
    }

    #[test]
    fn find_job_line_takes_a_github_job_under_jobs_and_not_a_trigger_of_the_same_name() {
        let src = "on:\n  release:\n    types: [published]\njobs:\n  release:\n    runs-on: x\n";
        let github = pipeline(src, Provider::GitHubActions);
        assert_eq!(github.find_job_line("release", "runs-on"), (6, 5));
        assert_eq!(github.find_job_line("release", "missing"), (5, 3));
        // a provider that has no `jobs:` keeps the first line with that name
        let mut gitlab = pipeline(src, Provider::GitHubActions);
        gitlab.provider = Provider::GitLabCI;
        assert_eq!(gitlab.find_job_line("release", "runs-on"), (2, 3));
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
