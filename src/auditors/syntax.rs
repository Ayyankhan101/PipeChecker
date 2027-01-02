//! Syntax auditor - validates pipeline structure and basic requirements
//!
//! This module checks for structural issues:
//! - Empty pipelines (no jobs defined)
//! - Duplicate job IDs
//! - Jobs with no steps
//! - Missing `needs` targets

use crate::error::Result;
use crate::models::{rule_codes, Issue, Pipeline, Provider, Severity};
use crate::parsers::circleci;
use crate::parsers::gitlab::has_include;
use std::cell::LazyCell;
use std::collections::{HashMap, HashSet};

/// Audit a pipeline for syntax and structural issues
///
/// Checks for:
/// - Empty job list
/// - Duplicate job IDs
/// - Jobs with no steps
/// - Missing dependency targets
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();
    let job_ids: HashSet<&str> = pipeline.jobs.iter().map(|j| j.id.as_str()).collect();
    let workflows = circleci::workflows(pipeline);
    // An included GitLab file can hold jobs, and the rest of a job. Read only when something is missing here.
    let includes =
        LazyCell::new(|| pipeline.provider == Provider::GitLabCI && has_include(&pipeline.source));
    // A CircleCI config needs no jobs of its own when orbs bring all of them.
    let runs_only_orb_jobs = || {
        let mut invocations = workflows.iter().flat_map(|w| &w.invocations);
        invocations.clone().any(|i| i.from_orb) && invocations.all(|i| i.from_orb || i.approval)
    };

    // Check for empty jobs
    if pipeline.jobs.is_empty() && !*includes && !runs_only_orb_jobs() {
        let (line, col) = pipeline.find_line("jobs:");
        issues.push(Issue::for_job_with_code(
            Severity::Error,
            "Pipeline has no jobs defined",
            "",
            line,
            col,
            Some("Add at least one job to your pipeline".to_string()),
            rule_codes::EMPTY_PIPELINE,
        ));
    }

    // Check for duplicate job IDs
    let mut seen_ids = HashSet::new();
    for job in &pipeline.jobs {
        if !seen_ids.insert(&job.id) {
            let (line, col) = pipeline.find_job_line(&job.id, "runs-on");
            issues.push(Issue::for_job_with_code(
                Severity::Error,
                &format!("Duplicate job ID: {}", job.id),
                &job.id,
                line,
                col,
                Some("Each job must have a unique ID".to_string()),
                rule_codes::DUPLICATE_JOB_ID,
            ));
        }

        // Check for empty steps
        // Jobs that call a reusable workflow have no steps by design.
        if job.steps.is_empty() && job.reusable_workflow.is_none() {
            let (line, col) = pipeline.find_job_line(&job.id, "runs-on");
            let (severity, advice) = if *includes {
                (
                    Severity::Info,
                    "Check that an included file gives this job its script",
                )
            } else {
                (Severity::Warning, "Add steps to perform work in this job")
            };
            issues.push(Issue::for_job_with_code(
                severity,
                &format!("Job '{}' has no steps", job.id),
                &job.id,
                line,
                col,
                Some(advice.to_string()),
                rule_codes::EMPTY_JOB_STEPS,
            ));
        }

        // Check for missing needs targets
        for dep in job.depends_on.iter().filter(|_| workflows.is_empty()) {
            if !job_ids.contains(dep.as_str()) {
                let (line, col) = pipeline.find_job_line(&job.id, "needs");
                if *includes {
                    issues.push(Issue::for_job_with_code(
                        Severity::Info,
                        &format!(
                            "Job '{}' needs '{dep}', which is not in this file. An included file may define it.",
                            job.id
                        ),
                        &job.id,
                        line,
                        col,
                        Some(format!("Check that an included file has a job '{dep}'")),
                        rule_codes::MISSING_DEPENDENCY,
                    ));
                    continue;
                }
                issues.push(Issue::for_job_with_code(
                    Severity::Error,
                    &format!("Job '{}' depends on non-existent job '{}'", job.id, dep),
                    &job.id,
                    line,
                    col,
                    Some(format!(
                        "Add a job with id '{}' or remove the dependency",
                        dep
                    )),
                    rule_codes::MISSING_DEPENDENCY,
                ));
            }
        }
    }
    issues.extend(missing_requires(pipeline, &workflows, &job_ids));

    Ok(issues)
}

/// The `requires` names of each CircleCI workflow that nothing in the same workflow has, or that stand for a job
/// nothing defines.
fn missing_requires(
    pipeline: &Pipeline,
    workflows: &[circleci::Workflow],
    job_ids: &HashSet<&str>,
) -> Vec<Issue> {
    let mut known = job_ids.clone();
    known.extend(
        workflows
            .iter()
            .flat_map(|w| &w.invocations)
            .filter(|i| i.undefined.is_none())
            .map(|i| i.name.as_str()),
    );
    let mut issues: Vec<Issue> = Vec::new();
    let mut said = HashSet::new();
    for workflow in workflows.iter().filter(|w| !w.open_ended) {
        // each name, with the job it stands for when nothing defines that job
        let here: HashMap<&str, Option<&str>> = workflow
            .invocations
            .iter()
            .map(|i| (i.name.as_str(), i.undefined.as_deref()))
            .collect();
        for step in &workflow.invocations {
            let job = step.job.as_deref().unwrap_or(&step.name);
            for need in &step.requires {
                let place = &workflow.name;
                let undefined = match here.get(need.as_str()) {
                    Some(None) => continue,
                    Some(Some(id)) => Some(*id),
                    None => None,
                };
                let (message, advice) = if let Some(id) = undefined {
                    (
                        format!("Job '{job}' depends on non-existent job '{need}'"),
                        format!("Define '{id}' under `jobs:`, or correct its name in workflow '{place}'"),
                    )
                } else if known.contains(need.as_str()) {
                    (
                        format!(
                            "Job '{job}' requires '{need}', which is not in workflow '{place}'"
                        ),
                        format!("Add '{need}' to workflow '{place}' or remove it from `requires`"),
                    )
                } else {
                    (
                        format!("Job '{job}' depends on non-existent job '{need}'"),
                        format!("Add a job with id '{need}' to workflow '{place}' or remove the dependency"),
                    )
                };
                if said.insert(message.clone()) {
                    let (line, col) = pipeline.find_job_line(job, "needs");
                    issues.push(Issue::for_job_with_code(
                        Severity::Error,
                        &message,
                        job,
                        line,
                        col,
                        Some(advice),
                        rule_codes::MISSING_DEPENDENCY,
                    ));
                }
            }
        }
    }
    issues
}
