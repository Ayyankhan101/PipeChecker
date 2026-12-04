//! Permissions auditor - checks for missing or overly-broad permissions in GitHub Actions
//!
//! GitHub Actions jobs that do not declare explicit `permissions:` inherit the
//! repository-level `GITHUB_TOKEN` permission, which defaults to `read-write`
//! for most scopes. This is a security risk.
//!
//! This auditor warns when:
//! - A GitHub Actions workflow has no top-level `permissions:` block AND
//!   at least one job has no job-level `permissions:` block.

use std::collections::{BTreeMap, HashSet};
use std::sync::OnceLock;

use regex::Regex;
use serde::Deserialize;
use serde_yaml::Value;

use crate::error::Result;
use crate::models::{rule_codes, Issue, Pipeline, Provider, Severity};

// What well-known actions and shell commands need from GITHUB_TOKEN. A lookup table written from the actions'
// documentation, not a learned model: a model was tried on 4,212 human-written blocks and did not beat it by the
// margin set in advance (ml/permissions/analyze.py, ml/README.md). The same file is read by that script.
#[derive(Deserialize)]
struct Table {
    actions: BTreeMap<String, Vec<Grant>>,
    run: Vec<RunRule>,
}

#[derive(Deserialize)]
struct Grant {
    scope: String,
    level: String,
    /// Only when the step passes this input.
    if_input: Option<String>,
    /// Only when the step does not pass this input.
    unless_input: Option<String>,
    /// Only when some input value contains this text (for example `ghcr.io`).
    if_value_contains: Option<String>,
}

#[derive(Deserialize)]
struct RunRule {
    pattern: String,
    scope: String,
    level: String,
    label: String,
}

struct Compiled {
    table: Table,
    run: Vec<Regex>,
}

fn table() -> &'static Compiled {
    static TABLE: OnceLock<Compiled> = OnceLock::new();
    TABLE.get_or_init(|| {
        let table: Table = serde_json::from_str(include_str!("../ml/permissions_table.json"))
            .expect("embedded permissions table is valid JSON");
        let run = table
            .run
            .iter()
            .map(|r| Regex::new(&r.pattern).expect("permissions table patterns are valid"))
            .collect();
        Compiled { table, run }
    })
}

fn rank(level: &str) -> u8 {
    if level == "write" {
        2
    } else {
        1
    }
}

/// What a job needs at least from the token, from the actions and commands in its steps: scope to (level, causes).
fn needs(job: &serde_yaml::Mapping) -> BTreeMap<String, (u8, Vec<String>)> {
    let t = table();
    let mut out: BTreeMap<String, (u8, Vec<String>)> = BTreeMap::new();
    let mut add = |scope: &str, level: &str, cause: &str| {
        let r = rank(level);
        let e = out.entry(scope.to_string()).or_insert((0, Vec::new()));
        if r > e.0 {
            *e = (r, vec![cause.to_string()]);
        } else if r == e.0 && !e.1.iter().any(|c| c == cause) {
            e.1.push(cause.to_string());
        }
    };
    let Some(steps) = job.get("steps").and_then(Value::as_sequence) else {
        return out;
    };
    for step in steps.iter().filter_map(Value::as_mapping) {
        if let Some(uses) = step.get("uses").and_then(Value::as_str) {
            let name = uses.split('@').next().unwrap_or("").to_ascii_lowercase();
            if let Some(grants) = t.table.actions.get(&name) {
                let with = step.get("with").and_then(Value::as_mapping);
                let keys: HashSet<&str> = with
                    .map(|m| m.keys().filter_map(Value::as_str).collect())
                    .unwrap_or_default();
                for g in grants {
                    if g.if_input.as_deref().is_some_and(|k| !keys.contains(k))
                        || g.unless_input.as_deref().is_some_and(|k| keys.contains(k))
                    {
                        continue;
                    }
                    if let Some(needle) = &g.if_value_contains {
                        let found = with.is_some_and(|m| {
                            m.values()
                                .filter_map(Value::as_str)
                                .any(|v| v.contains(needle.as_str()))
                        });
                        if !found {
                            continue;
                        }
                    }
                    add(&g.scope, &g.level, &name);
                }
            }
        }
        if let Some(run) = step.get("run").and_then(Value::as_str) {
            for (rule, re) in t.table.run.iter().zip(&t.run) {
                if re.is_match(run) {
                    add(&rule.scope, &rule.level, &format!("`{}`", rule.label));
                }
            }
        }
    }
    out
}

const DOCS: &str =
    "https://docs.github.com/en/actions/security-guides/automatic-token-authentication";

/// The suggestion for a job without `permissions:`: what its steps need at least, with the reason for each scope, or the
/// generic advice when nothing in the table matches. It is a lower bound, never a promise that the job will pass.
fn suggestion(job: &serde_yaml::Mapping) -> String {
    let found = needs(job);
    if found.is_empty() {
        return format!(
            "Add 'permissions: read-all' (or specific scopes) to the job \
             to follow the principle of least privilege. See: {DOCS}"
        );
    }
    let list: Vec<String> = found
        .iter()
        .map(|(scope, (level, why))| {
            let level = if *level == 2 { "write" } else { "read" };
            format!("{scope}: {level} ({})", why.join(", "))
        })
        .collect();
    format!(
        "From what its steps use, this job needs at least: {}. It may need more; add only what a failing step asks \
         for, and keep write access to the steps that really write. See: {DOCS}",
        list.join("; ")
    )
}

/// Audit a pipeline for missing or overly-broad permissions declarations.
///
/// Only runs for GitHub Actions — GitLab CI and CircleCI handle permissions differently.
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    // Permissions concept is GitHub Actions-specific
    if pipeline.provider != Provider::GitHubActions {
        return Ok(vec![]);
    }

    let yaml: Value = match serde_yaml::from_str(&pipeline.source) {
        Ok(v) => v,
        Err(_) => return Ok(vec![]),
    };

    let mapping = match yaml.as_mapping() {
        Some(m) => m,
        None => return Ok(vec![]),
    };

    // Check for a top-level `permissions:` block
    let has_top_level_permissions = mapping.contains_key("permissions");

    let jobs_val = match mapping.get("jobs").and_then(|v| v.as_mapping()) {
        Some(m) => m,
        None => return Ok(vec![]),
    };

    let mut issues = Vec::new();

    for (job_id_val, job_val) in jobs_val {
        let job_name = job_id_val.as_str().unwrap_or("unknown");
        let job_map = match job_val.as_mapping() {
            Some(m) => m,
            None => continue,
        };

        let has_job_permissions = job_map.contains_key("permissions");

        if !has_top_level_permissions && !has_job_permissions {
            let (line, col) = pipeline.find_job_line(job_name, "runs-on");
            issues.push(Issue::for_job_with_code(
                Severity::Warning,
                &format!(
                    "Job '{}' has no 'permissions:' block — inherits repo-level token permissions",
                    job_name
                ),
                job_name,
                line,
                col,
                Some(suggestion(job_map)),
                rule_codes::MISSING_PERMISSIONS,
            ));
        }
    }

    Ok(issues)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::github;

    fn make_pipeline(yaml: &str) -> Pipeline {
        github::parse(yaml).expect("yaml parse failed")
    }

    #[test]
    fn test_no_permissions_warns() {
        let yaml = r#"on: push
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - run: echo hi
"#;
        let pipeline = make_pipeline(yaml);
        let issues = audit(&pipeline).unwrap();
        assert!(issues.iter().any(|i| i.message.contains("permissions")));
        assert!(issues.iter().all(|i| i.rule_code == Some("PC014")));
    }

    #[test]
    fn test_top_level_permissions_no_warn() {
        let yaml = r#"on: push
permissions: read-all
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - run: echo hi
"#;
        let pipeline = make_pipeline(yaml);
        let issues = audit(&pipeline).unwrap();
        assert!(issues.is_empty());
    }

    #[test]
    fn test_job_level_permissions_no_warn() {
        let yaml = r#"on: push
jobs:
  build:
    runs-on: ubuntu-latest
    permissions:
      contents: read
    steps:
      - run: echo hi
"#;
        let pipeline = make_pipeline(yaml);
        let issues = audit(&pipeline).unwrap();
        assert!(issues.is_empty());
    }

    #[test]
    fn test_gitlab_not_checked() {
        let pipeline = Pipeline {
            provider: Provider::GitLabCI,
            workflow_call_inputs: Vec::new(),
            workflow_call_secrets: Vec::new(),
            workflow_rules: Vec::new(),
            ..Default::default()
        };
        let issues = audit(&pipeline).unwrap();
        assert!(issues.is_empty());
    }

    // --- the suggestion: what the steps need at least, with the reason ---

    fn suggestion_for(steps: &str) -> String {
        let yaml =
            format!("on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n{steps}");
        let issues = audit(&make_pipeline(&yaml)).unwrap();
        issues[0].suggestion.clone().expect("a suggestion")
    }

    #[test]
    fn suggestion_names_the_scope_and_the_action_that_needs_it() {
        let s = suggestion_for(
            "      - uses: actions/checkout@v4\n      - uses: softprops/action-gh-release@v2\n",
        );
        assert!(
            s.contains("contents: write (softprops/action-gh-release)"),
            "{s}"
        );
        assert!(s.contains("at least"), "{s}");
        assert!(!s.contains("contents: read"), "write covers read: {s}");
    }

    #[test]
    fn suggestion_for_checkout_only_is_contents_read() {
        let s = suggestion_for("      - uses: actions/checkout@v4\n      - run: make\n");
        assert!(s.contains("contents: read (actions/checkout)"), "{s}");
        assert!(!s.contains(": write"), "{s}");
    }

    #[test]
    fn id_token_only_when_the_inputs_show_oidc() {
        let oidc = suggestion_for(
            "      - uses: aws-actions/configure-aws-credentials@v4\n        with:\n          role-to-assume: arn:aws:iam::1:role/x\n",
        );
        assert!(oidc.contains("id-token: write"), "{oidc}");
        let keys = suggestion_for(
            "      - uses: aws-actions/configure-aws-credentials@v4\n        with:\n          aws-access-key-id: x\n",
        );
        assert!(!keys.contains("id-token"), "{keys}");
    }

    #[test]
    fn packages_write_only_for_the_github_registry() {
        let ghcr = suggestion_for(
            "      - uses: docker/login-action@v3\n        with:\n          registry: ghcr.io\n",
        );
        assert!(
            ghcr.contains("packages: write (docker/login-action)"),
            "{ghcr}"
        );
        let hub = suggestion_for(
            "      - uses: docker/login-action@v3\n        with:\n          username: me\n",
        );
        assert!(!hub.contains("packages"), "{hub}");
    }

    #[test]
    fn shell_commands_count_and_are_named() {
        let s = suggestion_for("      - run: gh pr comment 1 --body hi\n");
        assert!(s.contains("pull-requests: write (`gh pr`)"), "{s}");
    }

    #[test]
    fn nothing_known_keeps_the_generic_advice() {
        let s = suggestion_for("      - run: echo hi\n");
        assert!(s.contains("permissions: read-all"), "{s}");
        assert!(!s.contains("at least"), "{s}");
    }
}
