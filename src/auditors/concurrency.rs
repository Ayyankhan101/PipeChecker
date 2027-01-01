use crate::error::Result;
use crate::models::{rule_codes, Issue, Pipeline, Provider, Severity};
use serde_yaml::Value;

/// Audit a pipeline for concurrency group configurations.
/// Notes a group that does not say what happens to the run in progress: neither `cancel-in-progress` nor `queue: max`.
/// A written `false` is a choice, often a deliberate one (a deploy must finish), so it is left alone.
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();

    // Concurrency is a GitHub Actions feature
    if pipeline.provider != Provider::GitHubActions {
        return Ok(issues);
    }

    let doc: Value = match serde_yaml::from_str(&pipeline.source) {
        Ok(d) => d,
        Err(_) => return Ok(issues),
    };

    // 1. Check workflow-level concurrency
    if let Some(concurrency) = doc.get("concurrency") {
        check_concurrency_block(concurrency, "workflow", pipeline, "", &mut issues);
    }

    // 2. Check job-level concurrency
    if let Some(jobs) = doc.get("jobs").and_then(|j| j.as_mapping()) {
        for (job_id_val, job_val) in jobs {
            if let Some(job_id) = job_id_val.as_str() {
                if let Some(concurrency) = job_val.get("concurrency") {
                    check_concurrency_block(concurrency, "job", pipeline, job_id, &mut issues);
                }
            }
        }
    }

    Ok(issues)
}

fn check_concurrency_block(
    concurrency: &Value,
    level: &str,
    pipeline: &Pipeline,
    job_id: &str,
    issues: &mut Vec<Issue>,
) {
    // concurrency can be a string (just the group name) or an object
    let says_what_happens = concurrency.as_mapping().is_some_and(|map| {
        // GitHub rejects `queue: max` together with `cancel-in-progress: true`, and an expression can give `max`
        map.get("cancel-in-progress").is_some_and(|v| !v.is_null())
            || map
                .get("queue")
                .and_then(Value::as_str)
                .is_some_and(|q| q != "single")
    });

    if !says_what_happens {
        let (line, col) = if level == "workflow" {
            pipeline.find_line("concurrency:")
        } else {
            pipeline.find_job_line(job_id, "concurrency")
        };

        let msg = if level == "workflow" {
            "Workflow-level concurrency group does not set 'cancel-in-progress'".to_string()
        } else {
            format!(
                "Job '{}' concurrency group does not set 'cancel-in-progress'",
                job_id
            )
        };

        issues.push(Issue::for_job_with_code(
            Severity::Info,
            &msg,
            if level == "job" { job_id } else { "" },
            line,
            col,
            Some(
                "A new run waits for the one in progress. Set 'cancel-in-progress: true' to stop an outdated run, or 'false' if it must finish, such as a deploy."
                    .to_string(),
            ),
            rule_codes::CONCURRENCY_CANCEL_MISSING,
        ));
    }
}
