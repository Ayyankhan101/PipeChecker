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

/// Audit a pipeline for missing job timeouts
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();

    for job in &pipeline.jobs {
        // `timeout-minutes` is not allowed on jobs that call a reusable workflow.
        if job.timeout_minutes.is_none() && job.reusable_workflow.is_none() {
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
                reusable_workflow: None,
                id: "build".to_string(),
                name: None,
                depends_on: vec![],
                steps: vec![],
                env: vec![],
                container_image: None,
                service_images: vec![],
                timeout_minutes: None,
                rules: vec![],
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
                reusable_workflow: None,
                id: "build".to_string(),
                name: None,
                depends_on: vec![],
                steps: vec![],
                env: vec![],
                container_image: None,
                service_images: vec![],
                timeout_minutes: Some(30),
                rules: vec![],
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
                    reusable_workflow: None,
                    id: "build".to_string(),
                    name: None,
                    depends_on: vec![],
                    steps: vec![],
                    env: vec![],
                    container_image: None,
                    service_images: vec![],
                    timeout_minutes: Some(15),
                    rules: vec![],
                },
                crate::models::Job {
                    reusable_workflow: None,
                    id: "deploy".to_string(),
                    name: None,
                    depends_on: vec!["build".to_string()],
                    steps: vec![],
                    env: vec![],
                    container_image: None,
                    service_images: vec![],
                    timeout_minutes: None,
                    rules: vec![],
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
