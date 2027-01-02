//! Action pinning and Docker image auditor
//!
//! This module validates action references and Docker image tags:
//! - Warns about actions using `:latest` tags (reproducibility concern)
//! - Warns about actions without version specifications
//! - Warns about Docker images using `:latest` tag in `container:` blocks
//! - Warns about Docker images using `:latest` tag in `services:` blocks
//! - PC031 (Info, on by default): an action or reusable workflow whose `@ref` is a branch that moves, such as `@main`
//! - PC032 (Info, off by default): any other ref that is not a full 40-character commit: a tag, a short commit or a
//!   branch that PC031 does not name
//!
//! Volume of PC031, measured for the record (it did not pick the level): of the 3,302 workflows in the training
//! corpus, 3,301 could be audited (one is not valid YAML) and 168 of those (5.1%) get at least one PC031, 319
//! findings in all. The most flagged actions, by the number of files: `dtolnay/rust-toolchain` (30, on `@stable` or
//! `@master`), `grafana/shared-workflows/actions/get-vault-secrets` (7) and
//! `huggingface/transformers-ci/.github/workflows/daily-ci_reusable.yml` (6). For comparison, PC032 (off by default)
//! would flag 1,147 of the 3,301 (34.7%); the rest use only full commits or branches that PC031 names.

use crate::error::Result;
use crate::models::{rule_codes, Issue, Pipeline, Provider, Severity};

/// Audit a pipeline for action pinning and Docker image issues
///
/// Checks for:
/// - Actions using :latest tag (reproducibility concern)
/// - Actions without version pinning
/// - Docker images in `container:` using :latest
/// - Docker images in `services:` using :latest
/// - Actions and reusable workflows on a branch (PC031) or not pinned to a full commit (PC032, off by default)
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();

    for job in &pipeline.jobs {
        // Check job-level container image
        if let Some(image) = &job.container_image {
            let (line, col) = pipeline.find_job_line(&job.id, "container");
            if image.ends_with(":latest") {
                issues.push(Issue::for_job_with_code(
                    Severity::Warning,
                    &format!(
                        "Job '{}' uses :latest Docker image in container: {}",
                        job.id, image
                    ),
                    &job.id,
                    line,
                    col,
                    Some("Pin to a specific image tag for reproducible builds".to_string()),
                    rule_codes::DOCKER_LATEST_TAG,
                ));
            } else if has_no_tag(image, pipeline.provider) {
                issues.push(Issue::for_job_with_code(
                    Severity::Warning,
                    &format!(
                        "Job '{}' uses Docker image without explicit tag in container: {}",
                        job.id, image
                    ),
                    &job.id,
                    line,
                    col,
                    Some("Specify an explicit image tag (e.g. node:18-alpine)".to_string()),
                    rule_codes::DOCKER_LATEST_TAG,
                ));
            }
        }

        // Check service images
        for image in &job.service_images {
            let (line, col) = pipeline.find_job_line(&job.id, "services");
            if image.ends_with(":latest") {
                issues.push(Issue::for_job_with_code(
                    Severity::Warning,
                    &format!(
                        "Job '{}' uses :latest Docker image in services: {}",
                        job.id, image
                    ),
                    &job.id,
                    line,
                    col,
                    Some("Pin to a specific image tag for reproducible builds".to_string()),
                    rule_codes::DOCKER_LATEST_TAG,
                ));
            } else if has_no_tag(image, pipeline.provider) {
                issues.push(Issue::for_job_with_code(
                    Severity::Warning,
                    &format!(
                        "Job '{}' uses Docker service image without explicit tag: {}",
                        job.id, image
                    ),
                    &job.id,
                    line,
                    col,
                    Some("Specify an explicit image tag".to_string()),
                    rule_codes::DOCKER_LATEST_TAG,
                ));
            }
        }

        // Check step actions
        for (index, step) in job.steps.iter().enumerate() {
            if let Some(uses) = &step.uses {
                // looked up only when there is a finding to place
                let at = || pipeline.step_line(&job.id, index, "uses");
                // Check for :latest tag
                if uses.contains(":latest") {
                    let (line, col) = at();
                    issues.push(Issue::for_job_with_code(
                        Severity::Warning,
                        &format!("Job '{}' uses :latest tag: {}", job.id, uses),
                        &job.id,
                        line,
                        col,
                        Some("Pin to a specific version for reproducible builds".to_string()),
                        rule_codes::UNPINNED_ACTION,
                    ));
                }

                // Check for missing version in action references. A CircleCI step has none: the version of an orb
                // is written once, under `orbs:`.
                let is_local = in_same_repository(uses) || uses.contains("${{");
                if pipeline.provider != Provider::CircleCI
                    && !uses.contains('@')
                    && !uses.contains(':')
                    && !is_local
                {
                    let (line, col) = at();
                    issues.push(Issue::for_job_with_code(
                        Severity::Warning,
                        &format!("Job '{}' uses action without version: {}", job.id, uses),
                        &job.id,
                        line,
                        col,
                        Some("Specify a version with @v1 or @commit-sha".to_string()),
                        rule_codes::UNPINNED_ACTION,
                    ));
                }
            }
        }

        // PC031 / PC032: what the action is pinned to. A repeated action gets the line of its own step.
        for (index, step) in job.steps.iter().enumerate() {
            if let Some(uses) = &step.uses {
                issues.extend(ref_issue(&job.id, uses, || {
                    pipeline.step_line(&job.id, index, "uses")
                }));
            }
        }
        if let Some(uses) = &job.reusable_workflow {
            issues.extend(ref_issue(&job.id, uses, || {
                pipeline.find_job_line(&job.id, "uses")
            }));
        }
    }

    Ok(issues)
}

/// Whether the file itself shows that an image has no tag. When the last part of its name holds a `${{ }}`, the value
/// can bring the tag with it, and only GitHub knows that value. The same goes for a `$VARIABLE` in GitLab CI and
/// CircleCI, and for a CircleCI `<< parameter >>`.
fn has_no_tag(image: &str, provider: Provider) -> bool {
    let unknown = match provider {
        Provider::GitHubActions => image
            .rsplit_once("}}")
            .is_some_and(|(_, after)| !after.contains('/')),
        // GitLab sets this one itself, to the address of the project's images: never with a tag
        _ if matches!(image, "$CI_REGISTRY_IMAGE" | "${CI_REGISTRY_IMAGE}") => false,
        _ => {
            let last = image.rsplit('/').next().unwrap_or(image);
            last.contains('$') || last.contains(">>")
        }
    };
    !image.contains(':') && !unknown
}

/// Refs that name a branch which moves. The ref is compared in lower case.
const MOVING_REFS: &[&str] = &[
    "main", "master", "develop", "dev", "trunk", "head", "latest", "nightly", "stable", "beta",
    "canary", "next", "edge",
];

/// An action or reusable workflow of the same repository, written `./path` or `$/path`. It cannot carry a version.
pub(crate) fn in_same_repository(uses: &str) -> bool {
    uses.starts_with("./") || uses.starts_with("$/")
}

/// Split a `uses:` value at its last `@` into the action's name and its ref. `None` for a value that has no ref to
/// judge: a local action, a Docker image, an expression, no `@` (PC009 covers that) or an empty ref.
fn split_ref(uses: &str) -> Option<(&str, &str)> {
    if in_same_repository(uses) || uses.starts_with("docker://") || uses.contains("${{") {
        return None;
    }
    let (name, git_ref) = uses.rsplit_once('@')?;
    (!git_ref.is_empty()).then_some((name, git_ref))
}

/// A full commit: 40 hexadecimal characters.
fn is_commit(git_ref: &str) -> bool {
    git_ref.len() == 40 && git_ref.bytes().all(|b| b.is_ascii_hexdigit())
}

/// PC031 when the ref is a branch that moves, PC032 for any other ref that is not a full commit.
/// `locate` gives the (line, column) where the `uses:` is written; it runs only when there is a finding.
fn ref_issue(job_id: &str, uses: &str, locate: impl FnOnce() -> (usize, usize)) -> Option<Issue> {
    let (name, git_ref) = split_ref(uses)?;
    if is_commit(git_ref) {
        return None;
    }
    let (line, col) = locate();
    let (message, suggestion, code) = if MOVING_REFS.contains(&git_ref.to_lowercase().as_str()) {
        (
            format!("Job '{job_id}' uses an action that follows a branch: {uses}"),
            "Pin it to a release tag, or better a full commit SHA: the branch can change under you, and the new code runs with this job's token.".to_string(),
            rule_codes::MOVING_ACTION_REF,
        )
    } else {
        (
            format!("Job '{job_id}' uses an action that is not pinned to a full commit: {uses}"),
            format!("A tag or a branch can be moved to different code, and a short commit is not a fixed pin. Pin the full commit SHA and keep the ref in a comment, for example: uses: {name}@<40-character commit> # {git_ref}"),
            rule_codes::ACTION_NOT_SHA,
        )
    };
    Some(Issue::for_job_with_code(
        Severity::Info,
        &message,
        job_id,
        line,
        col,
        Some(suggestion),
        code,
    ))
}
