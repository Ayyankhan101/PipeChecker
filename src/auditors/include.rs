//! Include auditor — validates GitLab CI include: blocks
//!
//! Detects include: blocks and warns about:
//! - Local includes that don't exist or lie outside the project
//! - Remote includes that may be unreachable
//! - Project includes that can't be validated locally
//! - Missing allow_failure for critical includes

use crate::config::git_root;
use crate::error::Result;
use crate::models::{rule_codes, Issue, Pipeline, Severity};
use crate::parsers::gitlab::parse_includes;
use std::path::{Component, Path, PathBuf};

/// Audit a pipeline for include-related issues; local includes are looked up from the current folder
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    audit_at(pipeline, None)
}

/// Like [`audit`], for a pipeline read from the file `source`: local includes are looked up from the root of its git
/// repository, as GitLab does, and from the file's own folder.
pub(crate) fn audit_at(pipeline: &Pipeline, source: Option<&Path>) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();

    // Only applicable for GitLab CI
    if pipeline.provider != crate::models::Provider::GitLabCI {
        return Ok(issues);
    }

    // Parse includes from source
    let include_info = match parse_includes(&pipeline.source) {
        Ok(info) => info,
        Err(_) => return Ok(issues), // Can't parse includes - skip check
    };

    // Check local includes exist
    for local in &include_info.local {
        let (severity, what, advice) = match look_up(local, source) {
            Local::Found => continue,
            Local::Missing => (
                Severity::Warning,
                "not found",
                "Ensure the file exists or check the path",
            ),
            Local::Outside => (
                Severity::Warning,
                "is outside the project",
                "GitLab only includes local files of the same repository: write the path from its root",
            ),
            Local::Unknown => (
                Severity::Info,
                "not checked",
                "The path has a wildcard or a variable, which only GitLab can fill in",
            ),
        };
        let (line, _) = pipeline.find_line("include:");
        issues.push(Issue::for_job_with_code(
            severity,
            &format!("Local include {what}: {local}"),
            "",
            line,
            1,
            Some(advice.to_string()),
            rule_codes::GITLAB_INCLUDE,
        ));
    }

    // Warn about remote includes
    for remote in &include_info.remote {
        let (line, _) = pipeline.find_line("include:");
        issues.push(Issue::for_job_with_code(
            Severity::Info,
            &format!("Remote include: {}", remote),
            "",
            line,
            1,
            Some("Remote includes require network access - add allow_failure: true for resilient pipelines".to_string()),
            rule_codes::GITLAB_INCLUDE,
        ));
    }

    // Warn about project includes
    for project in &include_info.project {
        let (line, _) = pipeline.find_line("include:");
        issues.push(Issue::for_job_with_code(
            Severity::Info,
            &format!("Project include: {}", project),
            "",
            line,
            1,
            Some(
                "Project includes depend on external repository - ensure it's accessible"
                    .to_string(),
            ),
            rule_codes::GITLAB_INCLUDE,
        ));
    }

    Ok(issues)
}

enum Local {
    Found,
    Missing,
    /// It climbs out of the project, so it is not looked up.
    Outside,
    Unknown,
}

fn look_up(local: &str, source: Option<&Path>) -> Local {
    if local.contains(['*', '$']) {
        return Local::Unknown;
    }
    let file = std::env::current_dir().unwrap_or_default();
    let file = file.join(source.unwrap_or(Path::new("ci.yml")));
    let folder = tidy(file.parent().unwrap_or(&file));
    let root = git_root(&folder).unwrap_or(&folder);
    let local = local.trim_start_matches('/');
    let inside: Vec<PathBuf> = [root, &folder]
        .iter()
        .map(|from| tidy(&from.join(local)))
        .filter(|path| path.starts_with(root))
        .collect();
    if inside.is_empty() {
        Local::Outside
    } else if inside.iter().any(|path| path.exists()) {
        Local::Found
    } else {
        Local::Missing
    }
}

/// Take `.` and `..` out of a path by its text alone.
fn tidy(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_no_include_block() {
        let pipeline = Pipeline {
            provider: crate::models::Provider::GitLabCI,
            source: "stages: [build]\nbuild: script: echo hi\n".to_string(),
            workflow_call_inputs: Vec::new(),
            workflow_call_secrets: Vec::new(),
            workflow_rules: Vec::new(),
            ..Default::default()
        };

        let issues = audit(&pipeline).unwrap();
        assert!(issues.is_empty());
    }

    #[test]
    fn test_local_include_not_applicable_to_github() {
        let pipeline = Pipeline {
            source: "jobs:\n  build:\n    runs-on: ubuntu\n".to_string(),
            workflow_call_inputs: Vec::new(),
            workflow_call_secrets: Vec::new(),
            workflow_rules: Vec::new(),
            ..Default::default()
        };

        let issues = audit(&pipeline).unwrap();
        assert!(issues.is_empty());
    }
}
