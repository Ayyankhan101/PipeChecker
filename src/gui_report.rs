//! A JSON report of one audit, shaped for the dashboard (`pipechecker gui`).
//!
//! It runs the real auditors through [`audit_content`] and adds what a dashboard needs around the issues: the job
//! graph from the real parser, every `env:` / `with:` value the secret check looked at with the reasons and scores,
//! and, for each group of checks, whether it actually ran, did not apply to this file, or is switched off. A check
//! that did not run must never read as a check that passed, so the status is explicit.

use std::path::Path;
use std::time::Instant;

use serde::Serialize;

use crate::auditors::secrets::explain_value;
use crate::models::{AuditOptions, Pipeline, Provider, Severity};
use crate::{audit_content, audit_content_at, parsers, Config, Result};

#[derive(Debug, Serialize)]
pub struct JobInfo {
    pub id: String,
    pub name: Option<String>,
    pub needs: Vec<String>,
    pub steps: usize,
    pub timeout_minutes: Option<u64>,
    pub reusable_workflow: Option<String>,
    pub line: usize,
}

#[derive(Debug, Serialize)]
pub struct IssueInfo {
    pub severity: &'static str,
    pub code: Option<&'static str>,
    pub message: String,
    pub suggestion: Option<String>,
    pub job: Option<String>,
    /// 1-based line; issues without a location are placed on their job's first line, or line 1.
    pub line: usize,
    pub whole_file: bool,
}

#[derive(Debug, Serialize)]
pub struct CheckInfo {
    pub id: &'static str,
    pub title: &'static str,
    pub codes: Vec<&'static str>,
    /// `ran`, `not_applicable` or `disabled`.
    pub status: &'static str,
    pub reason: Option<String>,
    pub found: usize,
}

#[derive(Debug, Serialize)]
pub struct ValueInfo {
    pub job: Option<String>,
    pub key: String,
    /// `env-workflow`, `env-job`, `env-step` or `with`.
    pub place: &'static str,
    /// The value with all but its first characters hidden.
    pub preview: String,
    pub length: usize,
    pub skip_reason: Option<&'static str>,
    pub heuristic: bool,
    pub score: Option<f32>,
    pub flagged: bool,
    pub path: &'static str,
    /// The detector looked and cannot place the score (`secret_model::unsure_band`).
    pub unsure: bool,
}

#[derive(Debug, Serialize)]
pub struct Counts {
    pub errors: usize,
    pub warnings: usize,
    pub infos: usize,
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub file: String,
    pub provider: String,
    pub lines: usize,
    pub elapsed_ms: f64,
    pub summary: String,
    pub counts: Counts,
    pub jobs: Vec<JobInfo>,
    pub issues: Vec<IssueInfo>,
    pub checks: Vec<CheckInfo>,
    pub values: Vec<ValueInfo>,
    pub ml_secret_detection: bool,
}

/// First characters of a value, so a report never carries a whole credential.
pub(crate) fn mask(value: &str) -> String {
    let n = value.chars().count();
    let keep = (n / 3).min(4);
    let head: String = value.chars().take(keep).collect();
    format!(
        "{head}{}",
        "\u{2022}".repeat(n.saturating_sub(keep).min(12))
    )
}

struct Group {
    id: &'static str,
    title: &'static str,
    codes: &'static [&'static str],
    github_only: bool,
    /// The rule toggle (by name) that switches the group off, if any.
    toggle: Option<&'static str>,
}

const fn group(
    id: &'static str,
    title: &'static str,
    codes: &'static [&'static str],
    github_only: bool,
    toggle: Option<&'static str>,
) -> Group {
    Group {
        id,
        title,
        codes,
        github_only,
        toggle,
    }
}

const GROUPS: &[Group] = &[
    group(
        "structure",
        "Structure and syntax",
        &[
            "PC001", "PC002", "PC003", "PC004", "PC012", "PC013", "PC015", "PC033", "PC034",
        ],
        false,
        None,
    ),
    group(
        "order",
        "Job order (loops)",
        &["PC005"],
        false,
        Some("circular_dependencies"),
    ),
    group(
        "secrets",
        "Secrets and passwords",
        &["PC006", "PC007", "PC008", "PC023"],
        false,
        Some("missing_secrets"),
    ),
    group(
        "versions",
        "Pinned versions and images",
        &["PC009", "PC010", "PC031", "PC032"],
        false,
        Some("docker_latest_tag"),
    ),
    group(
        "timeouts",
        "Time limits",
        &["PC011"],
        false,
        Some("timeout_validation"),
    ),
    group(
        "permissions",
        "What the robot is allowed to do",
        &["PC014"],
        true,
        Some("permissions_check"),
    ),
    group(
        "concurrency",
        "Duplicate runs",
        &["PC016"],
        true,
        Some("concurrency_validation"),
    ),
    group(
        "artifacts",
        "Caches and saved files",
        &["PC017", "PC018"],
        false,
        Some("artifacts_check"),
    ),
    group("matrix", "Test matrix size", &["PC022"], true, None),
    group(
        "deprecated",
        "Outdated features",
        &["PC019"],
        false,
        Some("deprecated_feature_check"),
    ),
    group(
        "cost",
        "Cost and speed",
        &["PC020", "PC021"],
        false,
        Some("cost_efficiency_check"),
    ),
];

fn toggle_on(options: &AuditOptions, name: &str) -> bool {
    let Some(r) = options.rules.as_ref() else {
        return true;
    };
    match name {
        "circular_dependencies" => r.circular_dependencies,
        "missing_secrets" => r.missing_secrets,
        "docker_latest_tag" => r.docker_latest_tag,
        "timeout_validation" => r.timeout_validation,
        "permissions_check" => r.permissions_check,
        "schema_validation" => r.schema_validation,
        "concurrency_validation" => r.concurrency_validation,
        "artifacts_check" => r.artifacts_check,
        "deprecated_feature_check" => r.deprecated_feature_check,
        "cost_efficiency_check" => r.cost_efficiency_check,
        _ => true,
    }
}

fn provider_name(p: Provider) -> &'static str {
    match p {
        Provider::GitHubActions => "GitHub Actions",
        Provider::GitLabCI => "GitLab CI",
        Provider::CircleCI => "CircleCI",
    }
}

/// Every `env:` / `with:` string value the secret check looks at, in the order the report lists them:
/// `(job, key, value, place)`.
pub(crate) fn raw_values(
    pipeline: &Pipeline,
) -> Vec<(Option<String>, String, String, &'static str)> {
    let mut out = Vec::new();
    for e in &pipeline.env {
        out.push((None, e.key.clone(), e.value.clone(), "env-workflow"));
    }
    for job in &pipeline.jobs {
        for e in &job.env {
            out.push((
                Some(job.id.clone()),
                e.key.clone(),
                e.value.clone(),
                "env-job",
            ));
        }
        for step in &job.steps {
            for e in &step.env {
                out.push((
                    Some(job.id.clone()),
                    e.key.clone(),
                    e.value.clone(),
                    "env-step",
                ));
            }
            if let Some(serde_yaml::Value::Mapping(inputs)) = &step.with_inputs {
                for (k, v) in inputs {
                    if let (Some(k), Some(v)) = (k.as_str(), v.as_str()) {
                        out.push((Some(job.id.clone()), k.to_string(), v.to_string(), "with"));
                    }
                }
            }
        }
    }
    out
}

fn collect_values(pipeline: &Pipeline, use_ml: bool) -> Vec<ValueInfo> {
    raw_values(pipeline)
        .into_iter()
        .map(|(job, key, value, place)| {
            let e = explain_value(&key, &value, place, use_ml);
            ValueInfo {
                job,
                preview: mask(&value),
                length: value.chars().count(),
                skip_reason: e.skip_reason,
                heuristic: e.heuristic,
                score: e.score,
                flagged: e.flagged,
                path: e.path,
                // not for an alarm from the key rule: a verdict moves the score, and that rule does not look at it
                unsure: e.skip_reason.is_none()
                    && e.path != "keyed"
                    && e.score
                        .is_some_and(crate::auditors::secret_model::is_unsure),
                key,
                place,
            }
        })
        .collect()
}

/// Audit `content` with the real auditors and describe everything the dashboard shows.
///
/// `config` supplies the per-rule levels (`PC011: warning`) and the rules that are off until asked
/// for (PC007), so this view agrees with the command line.
pub fn build_report(
    content: &str,
    file: &str,
    options: AuditOptions,
    config: &Config,
) -> Result<Report> {
    report(content, file, None, options, config)
}

/// Like [`build_report`], for the text of the file at `source`: its local includes are looked up from there.
pub(crate) fn build_report_at(
    content: &str,
    file: &str,
    source: &Path,
    options: AuditOptions,
    config: &Config,
) -> Result<Report> {
    report(content, file, Some(source), options, config)
}

fn report(
    content: &str,
    file: &str,
    source: Option<&Path>,
    options: AuditOptions,
    config: &Config,
) -> Result<Report> {
    let provider = parsers::detect_provider(content)?;
    let pipeline = parsers::parse(content, provider)?;
    let use_ml = options
        .rules
        .as_ref()
        .map(|r| r.ml_secret_detection)
        .unwrap_or(true);
    let docker_checks = options.check_docker_images;

    let started = Instant::now();
    let mut result = match source {
        Some(source) => audit_content_at(content, source, options)?,
        None => audit_content(content, options)?,
    };
    config.apply_levels(&mut result.issues);
    result.refresh_summary();
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;

    let jobs = pipeline
        .jobs
        .iter()
        .map(|j| JobInfo {
            id: j.id.clone(),
            name: j.name.clone(),
            needs: j.depends_on.clone(),
            steps: j.steps.len(),
            timeout_minutes: j.timeout_minutes,
            reusable_workflow: j.reusable_workflow.clone(),
            line: pipeline.find_job_line(&j.id, "").0.max(1),
        })
        .collect();

    let issues: Vec<IssueInfo> = result
        .issues
        .iter()
        .map(|i| {
            let job = i
                .location
                .as_ref()
                .and_then(|l| l.job.clone())
                .filter(|j| !j.is_empty());
            let mut line = i.location.as_ref().map(|l| l.line).unwrap_or(0);
            let whole_file = job.is_none();
            if line == 0 {
                line = job
                    .as_deref()
                    .map(|j| pipeline.find_job_line(j, "").0)
                    .unwrap_or(0)
                    .max(1);
            }
            IssueInfo {
                severity: match i.severity {
                    Severity::Error => "error",
                    Severity::Warning => "warning",
                    Severity::Info => "info",
                },
                code: i.rule_code,
                message: i.message.clone(),
                suggestion: i.suggestion.clone(),
                job,
                line,
                whole_file,
            }
        })
        .collect();

    let github = provider == Provider::GitHubActions;
    let mut checks: Vec<CheckInfo> = GROUPS
        .iter()
        .map(|g| {
            let (status, reason) = if g.github_only && !github {
                (
                    "not_applicable",
                    Some(format!(
                        "This check is only written for GitHub Actions, and this file is {}.",
                        provider_name(provider)
                    )),
                )
            } else if g.toggle.is_some_and(|t| !toggle_on(&options, t)) {
                (
                    "disabled",
                    Some("Switched off in .pipecheckerrc.yml.".to_string()),
                )
            } else if g.id == "versions" && !docker_checks {
                (
                    "disabled",
                    Some("Image checks were turned off for this run.".to_string()),
                )
            } else {
                ("ran", None)
            };
            let found = if status == "ran" {
                issues
                    .iter()
                    .filter(|i| i.code.is_some_and(|c| g.codes.contains(&c)))
                    .count()
            } else {
                0
            };
            CheckInfo {
                id: g.id,
                title: g.title,
                codes: g.codes.to_vec(),
                status,
                reason,
                found,
            }
        })
        .collect();
    // Schema findings without a rule code belong to the structure group.
    if let Some(structure) = checks.first_mut() {
        structure.found += issues.iter().filter(|i| i.code.is_none()).count();
    }
    checks.push(CheckInfo {
        id: "history",
        title: "Time limits against real run times",
        codes: vec!["PC025"],
        status: "not_applicable",
        reason: Some(
            "Needs recent run history (the --run-history option), which this view does not have."
                .to_string(),
        ),
        found: 0,
    });

    let counts = Counts {
        errors: issues.iter().filter(|i| i.severity == "error").count(),
        warnings: issues.iter().filter(|i| i.severity == "warning").count(),
        infos: issues.iter().filter(|i| i.severity == "info").count(),
    };
    Ok(Report {
        file: file.to_string(),
        provider: provider_name(provider).to_string(),
        lines: content.lines().count(),
        elapsed_ms,
        summary: result.summary,
        counts,
        jobs,
        issues,
        checks,
        values: collect_values(&pipeline, use_ml),
        ml_secret_detection: use_ml,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rules;

    const WORKFLOW: &str = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    env:\n      GITHUB_TOKEN: ${{ github.token }}\n      NOTE: Zx9Qm2LkP7vR4tYw8NcB3hJf\n    steps:\n      - uses: actions/checkout@v4\n  test:\n    needs: build\n    runs-on: ubuntu-latest\n    steps:\n      - run: cargo test\n";

    fn options() -> AuditOptions {
        AuditOptions {
            check_docker_images: true,
            ..AuditOptions::default()
        }
    }

    #[test]
    fn a_name_that_does_not_exist_and_a_condition_always_true_count_under_structure() {
        let yml = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    if: ${{ github.ref }} == 'a'\n    steps:\n      - run: echo ${{ steps.gone.outcome }}\n";
        let r = build_report(yml, "ci.yml", options(), &Config::default()).unwrap();
        let structure = r.checks.iter().find(|c| c.id == "structure").unwrap();
        assert_eq!(structure.found, 2, "{:?}", r.issues);
    }

    #[test]
    fn an_action_on_a_branch_is_counted_under_pinned_versions() {
        let yml = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: owner/tool@main\n";
        let r = build_report(yml, "ci.yml", options(), &Config::default()).unwrap();
        let versions = r.checks.iter().find(|c| c.id == "versions").unwrap();
        assert_eq!(versions.status, "ran");
        assert_eq!(versions.found, 1, "{:?}", r.issues);
        assert!(versions.codes.contains(&"PC031") && versions.codes.contains(&"PC032"));
        // with image checks off the group is off, and so are the findings
        let off = AuditOptions {
            check_docker_images: false,
            ..AuditOptions::default()
        };
        let r = build_report(yml, "ci.yml", off, &Config::default()).unwrap();
        let versions = r.checks.iter().find(|c| c.id == "versions").unwrap();
        assert_eq!((versions.status, versions.found), ("disabled", 0));
    }

    #[test]
    fn an_alarm_from_the_key_rule_does_not_ask_for_a_verdict() {
        // a verdict moves the score, and the key rule does not look at the score
        let mut keyed = 0;
        for n in 0..40u32 {
            let uuid = format!(
                "{:08x}-4c1d-4e2f-9a3b-{:012x}",
                n.wrapping_mul(2_654_435_761),
                u64::from(n) * 97 + 5
            );
            let yml = format!("on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    env:\n      CODECOV_TOKEN: {uuid}\n    steps:\n      - run: make\n");
            let r = build_report(&yml, "ci.yml", options(), &Config::default()).unwrap();
            let v = r.values.iter().find(|v| v.key == "CODECOV_TOKEN").unwrap();
            assert!(v.flagged);
            if v.path == "keyed" {
                keyed += 1;
                assert!(!v.unsure, "{uuid}");
                let issue = r.issues.iter().find(|i| i.code == Some("PC006")).unwrap();
                assert!(
                    issue.message.contains("the name says it is a credential"),
                    "{}",
                    issue.message
                );
            }
        }
        assert!(keyed > 0);
    }

    #[test]
    fn report_has_jobs_edges_issues_and_values() {
        let r = build_report(WORKFLOW, "ci.yml", options(), &Config::default()).unwrap();
        assert_eq!(r.provider, "GitHub Actions");
        assert_eq!(r.jobs.len(), 2);
        assert_eq!(
            r.jobs.iter().find(|j| j.id == "test").unwrap().needs,
            vec!["build"]
        );
        assert!(r.issues.iter().any(|i| i.code == Some("PC011")));
        assert!(r.issues.iter().all(|i| i.line >= 1));
        let token = r.values.iter().find(|v| v.key == "GITHUB_TOKEN").unwrap();
        assert_eq!(token.skip_reason, Some("reference"));
        assert!(!token.flagged);
        // the preview never carries the whole value
        let note = r.values.iter().find(|v| v.key == "NOTE").unwrap();
        assert!(!note.preview.contains("Zx9Qm2LkP7vR4tYw8NcB3hJf"));
        assert_eq!(note.length, 24);
    }

    #[test]
    fn checks_say_whether_they_ran() {
        let r = build_report(WORKFLOW, "ci.yml", options(), &Config::default()).unwrap();
        let get = |id: &str| r.checks.iter().find(|c| c.id == id).unwrap();
        assert_eq!(get("timeouts").status, "ran");
        assert!(get("timeouts").found >= 1);
        assert_eq!(get("history").status, "not_applicable");

        let off = AuditOptions {
            rules: Some(Rules {
                timeout_validation: false,
                ..Rules::default()
            }),
            ..options()
        };
        let r = build_report(WORKFLOW, "ci.yml", off, &Config::default()).unwrap();
        assert_eq!(
            r.checks.iter().find(|c| c.id == "timeouts").unwrap().status,
            "disabled"
        );
    }

    #[test]
    fn github_only_checks_are_not_applicable_elsewhere() {
        let gitlab = "stages:\n  - build\nbuild:\n  stage: build\n  script:\n    - echo hi\n";
        let r = build_report(gitlab, ".gitlab-ci.yml", options(), &Config::default()).unwrap();
        assert_eq!(r.provider, "GitLab CI");
        let status = |id: &str| r.checks.iter().find(|c| c.id == id).unwrap().status;
        assert_eq!(status("permissions"), "not_applicable");
        assert_eq!(status("matrix"), "not_applicable");
    }

    #[test]
    fn invalid_yaml_is_an_error_not_a_report() {
        assert!(build_report("{{{ not yaml", "x.yml", options(), &Config::default()).is_err());
    }

    #[test]
    fn config_levels_and_defaults_apply_here_as_on_the_command_line() {
        let uses_secret = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    steps:\n      - run: echo ${{ secrets.TOKEN }}\n";
        let codes = |config: &Config| -> Vec<Option<&'static str>> {
            build_report(uses_secret, "ci.yml", options(), config)
                .unwrap()
                .issues
                .iter()
                .map(|i| i.code)
                .collect()
        };
        assert!(
            !codes(&Config::default()).contains(&Some("PC007")),
            "off by default"
        );

        let mut on = Config::default();
        on.codes.insert("PC007".into(), crate::config::Level::Info);
        assert!(codes(&on).contains(&Some("PC007")));

        let mut strict = Config::default();
        strict
            .codes
            .insert("PC011".into(), crate::config::Level::Error);
        let r = build_report(WORKFLOW, "ci.yml", options(), &strict).unwrap();
        let pc011 = r.issues.iter().find(|i| i.code == Some("PC011")).unwrap();
        assert_eq!(pc011.severity, "error");
        assert!(r.counts.errors >= 1 && r.summary.contains("errors"));
    }
}
