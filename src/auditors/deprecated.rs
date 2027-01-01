//! Deprecated features auditor — detects usage of deprecated GitHub Actions features
//!
//! This module checks for:
//! - `set-output` command in run blocks (deprecated, should use $GITHUB_OUTPUT)
//! - `save-state` command in run blocks (deprecated, should use $GITHUB_STATE)
//! - `node:12` to `node:20` container images (end of life)
//! - Very old action versions (`@v1`, `@v2`) for common actions
//! - Action versions that GitHub shut down, so a run that uses them fails
//!
//! All findings use rule code PC019 with Warning severity.

use crate::error::Result;
use crate::models::{rule_codes, Issue, Pipeline, Provider, Severity};
use regex::Regex;
use std::sync::OnceLock;

static SET_OUTPUT_REGEX: OnceLock<Regex> = OnceLock::new();
static SAVE_STATE_REGEX: OnceLock<Regex> = OnceLock::new();

/// Node container image lines that no longer receive security fixes (source: endoflife.date, checked 2026-12-01:
/// Node 20 ended 2026-04-30; Node 22, 24 and 26 are supported). Update when the next line reaches end of life.
const EOL_NODE_TAGS: &[&str] = &["node:12", "node:14", "node:16", "node:18", "node:20"];

/// Old action versions to flag
const OLD_VERSIONS: &[&str] = &["@v1", "@v2"];

/// Common actions that should be on modern versions (each is also in the `--fix` table)
const COMMON_ACTIONS: &[&str] = &[
    "actions/checkout",
    "actions/setup-node",
    "actions/setup-python",
    "actions/setup-java",
    "actions/setup-go",
    "actions/cache",
    "actions/upload-artifact",
    "actions/download-artifact",
    "actions/setup-dotnet",
];

/// Actions whose version 3 GitHub shut down for github.com: "attempting to use a version of the actions
/// after the deprecation date will result in a workflow failure" (30 January 2025). Enterprise Server is not affected.
/// <https://blog.github.com/changelog/2024-04-16-deprecation-notice-v3-of-the-artifact-actions/>
const SHUT_DOWN: &[&str] = &["actions/upload-artifact", "actions/download-artifact"];

/// The action's name when `uses` asks for version 3 of a [`SHUT_DOWN`] action, as `@v3` or `@v3.1.3`. The `-node20`
/// tags are GitHub's builds for Enterprise Server.
fn shut_down(uses: &str) -> Option<&'static str> {
    let (name, version) = uses.split_once('@')?;
    let is_v3 = version == "v3" || (version.starts_with("v3.") && !version.ends_with("-node20"));
    SHUT_DOWN.iter().copied().find(|a| is_v3 && *a == name)
}

/// Audit a pipeline for deprecated feature usage
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();

    if pipeline.provider != Provider::GitHubActions {
        return Ok(issues);
    }

    let set_output_re =
        SET_OUTPUT_REGEX.get_or_init(|| Regex::new(r"::set-output\s+name=\w+::").unwrap());
    let save_state_re =
        SAVE_STATE_REGEX.get_or_init(|| Regex::new(r"::save-state\s+name=\w+::").unwrap());

    for job in &pipeline.jobs {
        // Check for EOL node container images
        if let Some(image) = &job.container_image {
            let lower = image.to_lowercase();
            for eol_tag in EOL_NODE_TAGS {
                if lower.starts_with(eol_tag) || lower == *eol_tag {
                    let (line, col) = pipeline.find_job_line(&job.id, "container");
                    issues.push(Issue::for_job_with_code(
                        Severity::Warning,
                        &format!(
                            "Job '{}' uses end-of-life container image: {}",
                            job.id, image
                        ),
                        &job.id,
                        line,
                        col,
                        Some("Upgrade to node:22 or node:24".to_string()),
                        rule_codes::DEPRECATED_ACTION,
                    ));
                    break;
                }
            }
        }

        for (index, step) in job.steps.iter().enumerate() {
            // Check run commands for deprecated set-output
            if let Some(run) = &step.run {
                if set_output_re.is_match(run) {
                    let (line, col) = pipeline.step_line(&job.id, index, "run");
                    issues.push(Issue::for_job_with_code(
                        Severity::Warning,
                        &format!("Job '{}' uses deprecated 'set-output' command", job.id),
                        &job.id,
                        line,
                        col,
                        Some(
                            "Use $GITHUB_OUTPUT instead: echo 'name=value' >> $GITHUB_OUTPUT"
                                .to_string(),
                        ),
                        rule_codes::DEPRECATED_ACTION,
                    ));
                }

                if save_state_re.is_match(run) {
                    let (line, col) = pipeline.step_line(&job.id, index, "run");
                    issues.push(Issue::for_job_with_code(
                        Severity::Warning,
                        &format!("Job '{}' uses deprecated 'save-state' command", job.id),
                        &job.id,
                        line,
                        col,
                        Some(
                            "Use $GITHUB_STATE instead: echo 'name=value' >> $GITHUB_STATE"
                                .to_string(),
                        ),
                        rule_codes::DEPRECATED_ACTION,
                    ));
                }
            }

            // Check for old action versions on common actions
            if let Some(uses) = &step.uses {
                if let Some(action) = shut_down(uses) {
                    let (line, col) = pipeline.step_line(&job.id, index, "uses");
                    issues.push(Issue::for_job_with_code(
                        Severity::Warning,
                        &format!(
                            "Job '{}' uses {}, which GitHub shut down: on github.com a run that uses it fails",
                            job.id, uses
                        ),
                        &job.id,
                        line,
                        col,
                        Some(format!(
                            "Upgrade to the latest version (e.g. {}). Enterprise Server still runs version 3.",
                            crate::fix::known_pin(action).unwrap_or(action)
                        )),
                        rule_codes::DEPRECATED_ACTION,
                    ));
                }
                for common in COMMON_ACTIONS {
                    if uses.starts_with(common) {
                        for old_ver in OLD_VERSIONS {
                            if uses.ends_with(old_ver) {
                                let (line, col) = pipeline.step_line(&job.id, index, "uses");
                                issues.push(Issue::for_job_with_code(
                                    Severity::Warning,
                                    &format!(
                                        "Job '{}' uses old version of {}: {}",
                                        job.id, common, uses
                                    ),
                                    &job.id,
                                    line,
                                    col,
                                    Some(format!(
                                        "Upgrade to the latest version (e.g. {})",
                                        crate::fix::known_pin(common).unwrap_or(common)
                                    )),
                                    rule_codes::DEPRECATED_ACTION,
                                ));
                                break;
                            }
                        }
                    }
                }
            }
        }
    }

    Ok(issues)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Provider;

    fn make_pipeline(source: &str, jobs: Vec<crate::models::Job>) -> Pipeline {
        Pipeline {
            jobs,
            source: source.to_string(),
            workflow_call_inputs: Vec::new(),
            workflow_call_secrets: Vec::new(),
            workflow_rules: Vec::new(),
            ..Default::default()
        }
    }

    fn make_job(
        id: &str,
        run: Option<String>,
        uses: Option<String>,
        container: Option<String>,
    ) -> crate::models::Job {
        crate::models::Job {
            reusable_workflow: None,
            id: id.to_string(),
            name: None,
            depends_on: vec![],
            steps: vec![crate::models::Step {
                uses,
                run,
                ..Default::default()
            }],
            env: vec![],
            container_image: container,
            service_images: vec![],
            timeout_minutes: None,
            rules: Vec::new(),
        }
    }

    #[test]
    fn test_set_output_detected() {
        let source = "jobs:\n  build:\n    runs-on: ubuntu\n    steps:\n      - run: echo \"::set-output name=result::done\"\n";
        let pipeline = make_pipeline(
            source,
            vec![make_job(
                "build",
                Some("echo \"::set-output name=result::done\"".into()),
                None,
                None,
            )],
        );
        let issues = audit(&pipeline).unwrap();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].severity, Severity::Warning);
        assert!(issues[0].message.contains("set-output"));
        assert_eq!(issues[0].rule_code, Some(rule_codes::DEPRECATED_ACTION));
    }

    #[test]
    fn test_save_state_detected() {
        let source = "jobs:\n  build:\n    runs-on: ubuntu\n    steps:\n      - run: echo \"::save-state name=result::done\"\n";
        let pipeline = make_pipeline(
            source,
            vec![make_job(
                "build",
                Some("echo \"::save-state name=result::done\"".into()),
                None,
                None,
            )],
        );
        let issues = audit(&pipeline).unwrap();
        assert_eq!(issues.len(), 1);
        assert!(issues[0].message.contains("save-state"));
    }

    #[test]
    fn test_eol_node_image_detected() {
        let source = "jobs:\n  build:\n    runs-on: ubuntu\n    container: node:12\n    steps:\n      - run: echo hi\n";
        let pipeline = make_pipeline(
            source,
            vec![make_job(
                "build",
                Some("echo hi".into()),
                None,
                Some("node:12".into()),
            )],
        );
        let issues = audit(&pipeline).unwrap();
        assert!(issues.iter().any(|i| i.message.contains("node:12")));
    }

    #[test]
    fn test_old_action_version_detected() {
        let source =
            "jobs:\n  build:\n    runs-on: ubuntu\n    steps:\n      - uses: actions/checkout@v1\n";
        let pipeline = make_pipeline(
            source,
            vec![make_job(
                "build",
                None,
                Some("actions/checkout@v1".into()),
                None,
            )],
        );
        let issues = audit(&pipeline).unwrap();
        assert!(issues
            .iter()
            .any(|i| i.message.contains("actions/checkout@v1")));
    }

    /// The PC019 messages for a job with one step that uses `action`.
    fn messages_for(action: &str) -> Vec<String> {
        let source =
            format!("jobs:\n  build:\n    runs-on: ubuntu\n    steps:\n      - uses: {action}\n");
        let job = make_job("build", None, Some(action.into()), None);
        audit(&make_pipeline(&source, vec![job]))
            .unwrap()
            .into_iter()
            .map(|i| i.message)
            .collect()
    }

    #[test]
    fn version_3_of_the_artifact_actions_is_reported_once_as_shut_down() {
        for action in [
            "actions/upload-artifact@v3",
            "actions/download-artifact@v3",
            "actions/upload-artifact@v3.1.3",
        ] {
            let found = messages_for(action);
            assert_eq!(found.len(), 1, "{found:?}");
            assert!(found[0].contains(action), "{found:?}");
            assert!(found[0].contains("shut down"), "{found:?}");
        }
    }

    #[test]
    fn versions_that_are_not_shut_down_are_not_reported() {
        for action in [
            "actions/upload-artifact@v4",
            "actions/download-artifact@v4",
            // GitHub's builds of version 3 for Enterprise Server, which the shutdown leaves alone
            "actions/upload-artifact@v3-node20",
            "actions/upload-artifact@v3.2.1-node20",
            "actions/upload-artifact@v30",
            "actions/cache@v3",
            "actions/checkout@v3",
        ] {
            let found = messages_for(action);
            assert!(found.is_empty(), "{action}: {found:?}");
        }
    }

    #[test]
    fn test_no_issues_for_modern_workflow() {
        let source = "jobs:\n  build:\n    runs-on: ubuntu\n    container: node:24\n    steps:\n      - uses: actions/checkout@v7\n      - run: echo \"result=$value\" >> $GITHUB_OUTPUT\n";
        let pipeline = make_pipeline(
            source,
            vec![make_job(
                "build",
                Some("echo \"result=$value\" >> $GITHUB_OUTPUT".into()),
                Some("actions/checkout@v7".into()),
                Some("node:24".into()),
            )],
        );
        let issues = audit(&pipeline).unwrap();
        assert!(issues.is_empty());
    }

    #[test]
    fn test_gitlab_provider_skipped() {
        let source = "stages:\n  - build\nbuild:\n  script: echo hi\n";
        let pipeline = Pipeline {
            provider: Provider::GitLabCI,
            source: source.to_string(),
            workflow_call_inputs: Vec::new(),
            workflow_call_secrets: Vec::new(),
            workflow_rules: Vec::new(),
            ..Default::default()
        };
        let issues = audit(&pipeline).unwrap();
        assert!(issues.is_empty());
    }
}
