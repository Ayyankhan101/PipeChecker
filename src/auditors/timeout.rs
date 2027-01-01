//! Timeout auditor — reports when jobs lack `timeout-minutes` (or equivalent)
//!
//! Jobs without timeouts risk running forever if something hangs,
//! wasting CI minutes and money. This is advice, not a defect, so it is reported as Info; a project
//! that wants it to fail a run sets `PC011: warning` in its config.
//!
//! Platform keywords:
//! - GitHub Actions: `timeout-minutes`
//! - GitLab CI:      `timeout`
//! - CircleCI:       none. A config.yml has no job-level timeout (only `no_output_timeout` on a
//!   `run` step, and a fixed 5-hour limit), so there is nothing to tell a CircleCI user to add.

use crate::error::Result;
use crate::models::{rule_codes, Issue, Pipeline, Provider, Severity};
use serde_yaml::Value;

/// Whether a `timeout-minutes` is a number, in quotes or not, or an expression.
fn is_a_time(value: &Value) -> bool {
    let number = match value {
        Value::String(text) if text.contains("${{") => return true,
        Value::String(text) => text.trim().parse().ok(),
        other => other.as_f64(),
    };
    number.is_some_and(|minutes: f64| minutes.is_finite() && minutes >= 0.0)
}

/// Audit a pipeline for missing job timeouts
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();
    let doc: Value = if pipeline.provider == Provider::GitHubActions {
        serde_yaml::from_str(&pipeline.source).unwrap_or_default()
    } else {
        Value::Null
    };
    // the model holds whole numbers only; an expression or a fraction is a timeout too
    let has_a_timeout = |job_id: &str| {
        doc.get("jobs")
            .and_then(|jobs| jobs.get(job_id)?.get("timeout-minutes"))
            .is_some_and(is_a_time)
    };

    for job in &pipeline.jobs {
        // `timeout-minutes` is not allowed on jobs that call a reusable workflow.
        if job.timeout_minutes.is_none()
            && job.reusable_workflow.is_none()
            && !has_a_timeout(&job.id)
        {
            let (line, col) = pipeline.find_job_line(&job.id, "steps");
            let keyword = match pipeline.provider {
                Provider::GitHubActions => "timeout-minutes",
                Provider::GitLabCI => "timeout",
                Provider::CircleCI => continue,
            };
            issues.push(Issue::for_job_with_code(
                Severity::Info,
                &format!(
                    "Job '{}' has no '{}' — may run indefinitely if something hangs",
                    job.id, keyword
                ),
                &job.id,
                line,
                col,
                Some(format!(
                    "Add '{}' to prevent runaway jobs (e.g. 30)",
                    keyword
                )),
                rule_codes::MISSING_TIMEOUT,
            ));
        }
    }

    Ok(issues)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_no_timeout_warns() {
        let pipeline = Pipeline {
            provider: Provider::GitHubActions,
            jobs: vec![crate::models::Job {
                id: "build".to_string(),
                ..Default::default()
            }],
            env: vec![],
            source: "jobs:\n  build:\n    steps:\n      - run: echo hi\n".to_string(),
            is_reusable: false,
            workflow_call_inputs: vec![],
            workflow_call_secrets: vec![],
            workflow_rules: vec![],
        };

        let issues = audit(&pipeline).unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Info);
        assert!(issues[0].message.contains("build"));
    }

    #[test]
    fn test_with_timeout_ok() {
        let pipeline = Pipeline {
            provider: Provider::GitHubActions,
            jobs: vec![crate::models::Job {
                id: "build".to_string(),
                timeout_minutes: Some(30),
                ..Default::default()
            }],
            env: vec![],
            source: "jobs:\n  build:\n    timeout-minutes: 30\n    steps: []\n".to_string(),
            is_reusable: false,
            workflow_call_inputs: vec![],
            workflow_call_secrets: vec![],
            workflow_rules: vec![],
        };

        let issues = audit(&pipeline).unwrap();
        assert!(issues.is_empty());
    }

    #[test]
    fn test_multiple_jobs_mixed() {
        let pipeline = Pipeline {
            provider: Provider::GitHubActions,
            jobs: vec![
                crate::models::Job {
                    id: "build".to_string(),
                    timeout_minutes: Some(15),
                    ..Default::default()
                },
                crate::models::Job {
                    id: "deploy".to_string(),
                    depends_on: vec!["build".to_string()],
                    ..Default::default()
                },
            ],
            env: vec![],
            source: "jobs:\n  build:\n    timeout-minutes: 15\n  deploy:\n    needs: [build]\n"
                .to_string(),
            is_reusable: false,
            workflow_call_inputs: vec![],
            workflow_call_secrets: vec![],
            workflow_rules: vec![],
        };

        let issues = audit(&pipeline).unwrap();
        assert_eq!(issues.len(), 1);
        assert!(issues[0].message.contains("deploy"));
        assert!(!issues[0].message.contains("build"));
    }
}
