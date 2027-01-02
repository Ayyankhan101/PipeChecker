use super::expressions::{expression, quoted};
use crate::error::Result;
use crate::models::{rule_codes, Issue, Pipeline, Provider, Severity};
use regex::Regex;
use std::sync::OnceLock;

/// Whether the key changes with the content or the run: an expression in it reads an output of a step or a job, which the
/// run computes, the number of the run (`github.run_attempt` is nearly always 1, so it does not count), or a name that
/// ends in a word for a hash (`hashFiles`, `github.sha`, `env.TOOL_SHA256`, but not `env.HASH_SEED`). Text in quotes is
/// not a name.
fn is_not_static(key: &str) -> bool {
    static NAME: OnceLock<Regex> = OnceLock::new();
    let name = NAME.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)(^|[^a-z0-9])(hashfiles|sha(1|256|384|512)?|hash|digest|checksum)([^\w.-]|$)",
            r"|\b(steps|needs)\s*(\.\s*[\w-]+|\[[^\]]*\])\s*\.\s*outputs\b",
            r"|\bgithub\s*\.\s*run_(id|number)\b",
        ))
        .expect("valid regex")
    });
    key.contains("hashFiles")
        || expression()
            .captures_iter(key)
            .any(|c| name.is_match(&quoted().replace_all(&c[1], "''")))
}

/// Audit a pipeline for artifact and cache best practices.
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();

    if pipeline.provider != Provider::GitHubActions {
        return Ok(issues);
    }

    for job in &pipeline.jobs {
        for (index, step) in job.steps.iter().enumerate() {
            if let Some(uses) = &step.uses {
                // Check actions/cache
                if uses.starts_with("actions/cache") {
                    if let Some(with) = &step.with_inputs {
                        if let Some(key) = with.get("key") {
                            if !key.as_str().is_some_and(is_not_static) {
                                let (line, col) = pipeline.step_line(&job.id, index, "uses");
                                issues.push(Issue::for_job_with_code(
                                    Severity::Warning,
                                    "Cache action uses a static key without 'hashFiles'",
                                    &job.id,
                                    line,
                                    col,
                                    Some("Include '${{ hashFiles(...) }}' in your cache key to automatically invalidate the cache when files change.".to_string()),
                                    rule_codes::CACHE_STATIC_KEY,
                                ));
                            }
                        }
                    }
                }

                // Check actions/upload-artifact
                if uses.starts_with("actions/upload-artifact") {
                    let has_retention = step
                        .with_inputs
                        .as_ref()
                        .and_then(|w| w.as_mapping())
                        .is_some_and(|m| m.contains_key("retention-days"));

                    if !has_retention {
                        let (line, col) = pipeline.step_line(&job.id, index, "uses");
                        issues.push(Issue::for_job_with_code(
                            Severity::Info,
                            "Upload-artifact action is missing 'retention-days'",
                            &job.id,
                            line,
                            col,
                            Some("Add 'retention-days: 7' (or appropriate value) to avoid retaining artifacts for the default 90 days and consuming storage.".to_string()),
                            rule_codes::ARTIFACT_NO_RETENTION,
                        ));
                    }
                }
            }
        }
    }

    Ok(issues)
}
