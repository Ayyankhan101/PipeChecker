//! Schema auditor - validates YAML structure against JSON schemas
//!
//! This module performs structural validation of pipeline YAML
//! against expected schemas for each CI/CD provider.
//! Unlike full JSON Schema validation, this checks for:
//! - Required top-level keys
//! - Valid job structures
//! - Known keyword validation
//! - Type checking for common fields

use super::expressions::steps_of;
use crate::error::Result;
use crate::lines;
use crate::models::{rule_codes, Issue, Pipeline, Provider, Severity};
use crate::parsers::{gitlab::has_include, read_with_merge_keys};
use serde_yaml::Value;
use std::collections::HashSet;

/// Audit a pipeline for schema/structural issues
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();

    // Parse the source YAML
    let read = match pipeline.provider {
        Provider::GitHubActions => serde_yaml::from_str(&pipeline.source),
        Provider::GitLabCI | Provider::CircleCI => read_with_merge_keys(&pipeline.source),
    };
    let yaml: Value = match read {
        Ok(v) => v,
        Err(e) => {
            issues.push(Issue::with_code(
                Severity::Error,
                &format!("Invalid YAML syntax: {}", e),
                Some("Fix YAML syntax errors first".to_string()),
                rule_codes::INVALID_YAML,
            ));
            return Ok(issues);
        }
    };

    let mapping = match yaml.as_mapping() {
        Some(m) => m,
        None => {
            issues.push(Issue::with_code(
                Severity::Error,
                "Pipeline is not a YAML mapping (object)",
                Some("Pipeline must be a YAML object with key-value pairs".to_string()),
                rule_codes::INVALID_YAML,
            ));
            return Ok(issues);
        }
    };

    // Provider-specific validation
    match pipeline.provider {
        crate::models::Provider::GitHubActions => {
            issues.extend(validate_github_actions(mapping, pipeline)?);
        }
        crate::models::Provider::GitLabCI => {
            issues.extend(validate_gitlab_ci(mapping, pipeline)?);
        }
        crate::models::Provider::CircleCI => {
            issues.extend(validate_circleci(mapping, pipeline)?);
        }
    }

    Ok(issues)
}

/// The keys GitHub's workflow syntax page lists for a job.
const JOB_KEYS: &[&str] = &[
    "name",
    "permissions",
    "needs",
    "if",
    "runs-on",
    "snapshot",
    "environment",
    "concurrency",
    "cache-mode",
    "outputs",
    "env",
    "defaults",
    "steps",
    "timeout-minutes",
    "strategy",
    "continue-on-error",
    "container",
    "services",
    "uses",
    "with",
    "secrets",
];

/// The keys GitHub's workflow syntax page lists for a step.
const STEP_KEYS: &[&str] = &[
    "id",
    "if",
    "name",
    "uses",
    "run",
    "working-directory",
    "shell",
    "with",
    "env",
    "continue-on-error",
    "timeout-minutes",
    "background",
    "wait",
    "wait-all",
    "cancel",
    "parallel",
];

/// Whether one letter added, removed or changed turns `a` into `b`.
fn one_letter_away(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let same = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[same..], &b[same..]);
    match (a.len(), b.len()) {
        (x, y) if x == y => x > 0 && a[1..] == b[1..],
        (x, y) if x == y + 1 => a[1..] == *b,
        (x, y) if x + 1 == y => *a == b[1..],
        _ => false,
    }
}

/// Every key of `map` that is not in `known` but one letter away from a key that is, with that key. Any other unknown
/// key is left alone: GitHub adds keys, and a new one is not a mistake.
fn misspelled<'a>(
    map: &'a serde_yaml::Mapping,
    known: &'static [&'static str],
) -> impl Iterator<Item = (&'a str, &'static str)> {
    map.keys()
        .filter_map(|key| key.as_str())
        .filter(|key| !known.iter().any(|k| k.eq_ignore_ascii_case(key)))
        .filter_map(|key| Some((key, *known.iter().find(|k| one_letter_away(key, k))?)))
}

/// Validate GitHub Actions structure
fn validate_github_actions(
    mapping: &serde_yaml::Mapping,
    pipeline: &Pipeline,
) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();

    // Check for required 'on' key
    if !mapping.contains_key("on") && !mapping.contains_key("workflow_on") {
        issues.push(Issue::with_code(
            Severity::Warning,
            "GitHub Actions workflow missing 'on' trigger",
            Some("Add workflow triggers (e.g., on: push)".to_string()),
            rule_codes::MISSING_TRIGGER,
        ));
    }

    // Check for required 'jobs' key
    if !mapping.contains_key("jobs") {
        issues.push(Issue::with_code(
            Severity::Error,
            "GitHub Actions workflow missing 'jobs' key",
            Some("Define at least one job in 'jobs: section".to_string()),
            rule_codes::EMPTY_PIPELINE,
        ));
    }

    // Validate job structure
    if let Some(jobs_val) = mapping.get("jobs") {
        if let Some(jobs_map) = jobs_val.as_mapping() {
            for (job_id, job_val) in jobs_map {
                let job_name = job_id.as_str().unwrap_or("unknown");
                if let Some(job_map) = job_val.as_mapping() {
                    // Check required job fields
                    let has_runs_on = job_map.contains_key("runs-on");
                    let has_container = job_map.contains_key("container");
                    let has_steps = job_map.contains_key("steps");
                    // A job-level `uses:` calls a reusable workflow, which takes
                    // neither `runs-on` nor `steps`.
                    let calls_reusable = job_map.contains_key("uses");

                    if !has_runs_on && !has_container && !calls_reusable {
                        issues.push(Issue::for_job_with_code(
                            Severity::Error,
                            &format!("Job '{}' missing 'runs-on' or 'container'", job_name),
                            job_name,
                            0,
                            0,
                            Some("Specify where to run the job".to_string()),
                            rule_codes::MISSING_RUNS_ON,
                        ));
                    }

                    if !has_steps && !calls_reusable {
                        issues.push(Issue::for_job_with_code(
                            Severity::Warning,
                            &format!("Job '{}' missing 'steps'", job_name),
                            job_name,
                            0,
                            0,
                            Some("Add steps to perform work".to_string()),
                            rule_codes::EMPTY_JOB_STEPS,
                        ));
                    }

                    // Validate 'needs' is array or single job
                    if let Some(needs_val) = job_map.get("needs") {
                        if !needs_val.is_sequence() && !needs_val.is_string() {
                            issues.push(Issue::for_job_with_code(
                                Severity::Warning,
                                &format!("Job '{}' 'needs' should be string or array", job_name),
                                job_name,
                                0,
                                0,
                                Some("Use 'job-name' or ['job1', 'job2']".to_string()),
                                rule_codes::INVALID_YAML,
                            ));
                        }
                    }

                    let mut report = |what: &str, key: &str, meant: &str, at: (usize, usize)| {
                        issues.push(Issue::for_job_with_code(
                            Severity::Warning,
                            &format!(
                                "Job '{job_name}' has {what} '{key}': did you mean '{meant}'?"
                            ),
                            job_name,
                            at.0,
                            at.1,
                            Some(
                                "GitHub does not run a workflow that has a key it does not know."
                                    .to_string(),
                            ),
                            rule_codes::UNKNOWN_KEY,
                        ));
                    };
                    for (key, meant) in misspelled(job_map, JOB_KEYS) {
                        let at = lines::job_key(&pipeline.source, job_name, key)
                            .unwrap_or_else(|| pipeline.find_job_line(job_name, key));
                        report("an unknown key", key, meant, at);
                    }
                    for step in steps_of(job_val) {
                        for (key, meant) in misspelled(step.keys, STEP_KEYS) {
                            let at = step.line(pipeline, job_name, key);
                            report("a step with an unknown key", key, meant, at);
                        }
                    }
                } else {
                    issues.push(Issue::for_job_with_code(
                        Severity::Error,
                        &format!("Job '{}' is not a mapping", job_name),
                        job_name,
                        0,
                        0,
                        Some("Job must be a YAML object".to_string()),
                        rule_codes::INVALID_YAML,
                    ));
                }
            }
        }
    }

    // Check for unknown top-level keys
    let known_keys: HashSet<&str> = [
        "name",
        "on",
        "workflow_on",
        "jobs",
        "env",
        "defaults",
        "run-name",
        "concurrency",
        "permissions",
        "cache-mode",
    ]
    .iter()
    .copied()
    .collect();

    for (key, _) in mapping {
        if let Some(k) = key.as_str() {
            if !known_keys.contains(k) && !k.starts_with('.') {
                issues.push(Issue::with_code(
                    Severity::Info,
                    &format!("Unknown top-level key in GitHub Actions: '{}'", k),
                    None,
                    rule_codes::UNKNOWN_KEY,
                ));
            }
        }
    }

    Ok(issues)
}

/// Validate GitLab CI structure
fn validate_gitlab_ci(mapping: &serde_yaml::Mapping, pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();

    // Check for stages (recommended but not required)
    if !mapping.contains_key("stages") {
        issues.push(Issue::with_code(
            Severity::Info,
            "GitLab CI missing 'stages' definition",
            Some("Define stages for better pipeline control".to_string()),
            rule_codes::MISSING_KEY,
        ));
    }

    // Check that we have jobs (top-level keys that aren't reserved)
    let reserved = [
        "stages",
        "variables",
        "image",
        "before_script",
        "after_script",
        "cache",
        "services",
        "include",
        "default",
    ];
    let job_count = mapping
        .keys()
        .filter(|k| {
            if let Some(s) = k.as_str() {
                !reserved.contains(&s) && !s.starts_with('.')
            } else {
                false
            }
        })
        .count();

    if job_count == 0 && !has_include(&pipeline.source) {
        issues.push(Issue::with_code(
            Severity::Error,
            "GitLab CI has no jobs defined",
            Some("Define at least one job".to_string()),
            rule_codes::EMPTY_PIPELINE,
        ));
    }

    // Check for unknown top-level keys
    let known_keys: HashSet<&str> = [
        "stages",
        "variables",
        "image",
        "before_script",
        "after_script",
        "cache",
        "services",
        "include",
        "default",
        "workflow",
    ]
    .iter()
    .copied()
    .collect();

    for (key, value) in mapping {
        if let Some(k) = key.as_str() {
            // A top-level key holding a mapping is a job definition, not an unknown setting.
            let is_job = value.is_mapping();
            if !known_keys.contains(k) && !k.starts_with('.') && !k.ends_with(':') && !is_job {
                issues.push(Issue::with_code(
                    Severity::Info,
                    &format!("Unknown top-level key in GitLab CI: '{}'", k),
                    None,
                    rule_codes::UNKNOWN_KEY,
                ));
            }
        }
    }

    Ok(issues)
}

/// Validate CircleCI structure
fn validate_circleci(mapping: &serde_yaml::Mapping, _pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();

    // Check for required 'version'
    if !mapping.contains_key("version") {
        issues.push(Issue::with_code(
            Severity::Error,
            "CircleCI missing required 'version' key",
            Some("Add 'version: 2.1' or higher".to_string()),
            rule_codes::MISSING_KEY,
        ));
    }

    // Check for jobs or workflows
    let has_jobs = mapping.contains_key("jobs");
    let has_workflows = mapping.contains_key("workflows");

    if !has_jobs && !has_workflows {
        issues.push(Issue::with_code(
            Severity::Warning,
            "CircleCI missing 'jobs' or 'workflows'",
            Some("Define jobs or workflows".to_string()),
            rule_codes::EMPTY_PIPELINE,
        ));
    }

    // Validate job structure if present
    if let Some(jobs_val) = mapping.get("jobs") {
        if let Some(jobs_map) = jobs_val.as_mapping() {
            for (job_id, job_val) in jobs_map {
                let job_name = job_id.as_str().unwrap_or("unknown");
                if let Some(job_map) = job_val.as_mapping() {
                    // CircleCI requires one of the first four
                    let executors = ["docker", "machine", "macos", "executor", "resource_class"];
                    if !executors.iter().any(|key| job_map.contains_key(key)) {
                        issues.push(Issue::for_job_with_code(
                            Severity::Info,
                            &format!("Job '{}' has no executor specified", job_name),
                            job_name,
                            0,
                            0,
                            Some("Consider adding docker, machine, macos or executor".to_string()),
                            rule_codes::MISSING_KEY,
                        ));
                    }
                }
            }
        }
    }

    // Check for unknown top-level keys
    let known_keys: HashSet<&str> = [
        "version",
        "jobs",
        "workflows",
        "commands",
        "executors",
        "orbs",
        "setup",
        "parameters",
    ]
    .iter()
    .copied()
    .collect();

    for (key, _) in mapping {
        if let Some(k) = key.as_str() {
            if !known_keys.contains(k) && !k.starts_with('.') {
                issues.push(Issue::with_code(
                    Severity::Info,
                    &format!("Unknown top-level key in CircleCI: '{}'", k),
                    None,
                    rule_codes::UNKNOWN_KEY,
                ));
            }
        }
    }

    Ok(issues)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_invalid_yaml_rejected() {
        let pipeline = Pipeline {
            source: "invalid: [}\n".to_string(),
            workflow_call_inputs: Vec::new(),
            workflow_call_secrets: Vec::new(),
            workflow_rules: Vec::new(),
            ..Default::default()
        };

        let issues = audit(&pipeline).unwrap();
        assert!(!issues.is_empty());
        assert!(issues.iter().any(|i| i.message.contains("Invalid YAML")));
    }

    #[test]
    fn test_github_missing_jobs() {
        let pipeline = Pipeline {
            source: "on: push\n".to_string(),
            workflow_call_inputs: Vec::new(),
            workflow_call_secrets: Vec::new(),
            workflow_rules: Vec::new(),
            ..Default::default()
        };

        let issues = audit(&pipeline).unwrap();
        assert!(issues.iter().any(|i| i.message.contains("missing 'jobs'")));
    }

    #[test]
    fn test_circleci_missing_version() {
        let pipeline = Pipeline {
            provider: crate::models::Provider::CircleCI,
            source: "jobs:\n  build:\n    docker:\n      - image: node:18\n".to_string(),
            workflow_call_inputs: Vec::new(),
            workflow_call_secrets: Vec::new(),
            workflow_rules: Vec::new(),
            ..Default::default()
        };

        let issues = audit(&pipeline).unwrap();
        assert!(issues.iter().any(|i| i.message.contains("version")));
    }
}
