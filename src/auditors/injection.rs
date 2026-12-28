//! Script injection auditor (PC029, GitHub Actions only).
//!
//! `${{ ... }}` in a `run:` script (or in the `script:` input of `actions/github-script`) is replaced by its value
//! *before* the shell or JavaScript sees the text. When that value is text an outsider controls (an issue or pull
//! request title, a branch name, a commit message, a comment), it can close the quote and run its own commands.
//! The fix is to pass the value through an environment variable, which the shell reads as data:
//!
//! ```yaml
//! env:
//!   TITLE: ${{ github.event.pull_request.title }}
//! run: echo "$TITLE"
//! ```
//!
//! The list of risky contexts follows GitHub's "Security hardening for GitHub Actions" guidance. This is an exact,
//! rule-based check: it is also the baseline a learned script-risk model has to beat (docs/ML_ROADMAP.md, M4).

use crate::error::Result;
use crate::models::{rule_codes, Issue, Pipeline, Provider, Severity};
use regex::Regex;
use std::sync::OnceLock;

static EXPRESSION: OnceLock<Regex> = OnceLock::new();
static RISKY: OnceLock<Regex> = OnceLock::new();
static LIMITED: OnceLock<Regex> = OnceLock::new();

/// Contexts whose value an outsider can choose. Matched against the text inside one `${{ }}`.
const RISKY_CONTEXTS: &str = concat!(
    r"github\.event\.(issue|pull_request|discussion)\.(title|body)",
    r"|github\.event\.pull_request\.head\.(ref|label|repo\.default_branch)",
    r"|github\.event\.(comment|review|review_comment)\.body",
    r"|github\.event\.pages(\.\*|\[[^\]]*\])\.page_name",
    r"|github\.event\.(head_commit|commits(\.\*|\[[^\]]*\]))\.(message|(author|committer)\.(email|name))",
    r"|github\.event\.workflow_run\.(head_branch|head_commit\.(message|(author|committer)\.(email|name)))",
    r"|github\.head_ref",
);

/// Contexts only someone with push, dispatch or write access can set: a branch or tag name, a `workflow_dispatch`
/// input, a `repository_dispatch` payload. Still pasted into the script before it runs, so the same fix applies, but the
/// attacker needs more than an open pull request. Reported at Info level. Chosen from fix commits (ml/README.md, M4):
/// authors moved these to `env:` far more often than they left them (about 80% on the training repositories).
const LIMITED_CONTEXTS: &str = concat!(
    r"github\.event\.client_payload\.[\w.\-]+",
    r"|github\.event\.inputs\.[\w.\-]+",
    r"|github\.ref_name",
);

/// The risky `${{ }}` expressions in `text`, each once, as written.
pub fn risky_expressions(text: &str) -> Vec<String> {
    let expr = EXPRESSION.get_or_init(|| Regex::new(r"\$\{\{(.*?)\}\}").unwrap());
    let risky = RISKY.get_or_init(|| Regex::new(RISKY_CONTEXTS).unwrap());
    let mut found: Vec<String> = Vec::new();
    for m in expr.captures_iter(text) {
        let inner = m[1].trim();
        if risky.is_match(inner) && !found.iter().any(|f| f == inner) {
            found.push(inner.to_string());
        }
    }
    found
}

/// Expressions in the limited-contexts list (and not in the main list), each once, as written.
pub fn limited_expressions(text: &str) -> Vec<String> {
    let expr = EXPRESSION.get_or_init(|| Regex::new(r"\$\{\{(.*?)\}\}").unwrap());
    let risky = RISKY.get_or_init(|| Regex::new(RISKY_CONTEXTS).unwrap());
    let limited = LIMITED.get_or_init(|| Regex::new(LIMITED_CONTEXTS).unwrap());
    let mut found: Vec<String> = Vec::new();
    for m in expr.captures_iter(text) {
        let inner = m[1].trim();
        if !risky.is_match(inner) && limited.is_match(inner) && !found.iter().any(|f| f == inner) {
            found.push(inner.to_string());
        }
    }
    found
}

pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();
    if pipeline.provider != Provider::GitHubActions {
        return Ok(issues);
    }
    for job in &pipeline.jobs {
        for (index, step) in job.steps.iter().enumerate() {
            let github_script = step
                .uses
                .as_deref()
                .is_some_and(|u| u.starts_with("actions/github-script"));
            let scripts = [
                ("run", step.run.clone()),
                (
                    "script",
                    github_script
                        .then(|| {
                            step.with_inputs
                                .as_ref()
                                .and_then(|w| w.get("script"))
                                .and_then(|s| s.as_str())
                                .map(String::from)
                        })
                        .flatten(),
                ),
            ];
            for (field, text) in scripts {
                let Some(text) = text else { continue };
                let kinds = [
                    (false, risky_expressions(&text)),
                    (true, limited_expressions(&text)),
                ];
                for (limited, expression) in kinds
                    .into_iter()
                    .flat_map(|(limited, list)| list.into_iter().map(move |e| (limited, e)))
                {
                    let (line, col) = pipeline.step_line(&job.id, index, field);
                    issues.push(Issue::for_job_with_code(
                        if limited {
                            Severity::Info
                        } else {
                            Severity::Warning
                        },
                        &format!(
                            "Job '{}' puts '${{{{ {expression} }}}}' straight into a {} script: {}",
                            job.id,
                            if field == "run" { "shell" } else { "JavaScript" },
                            if !limited {
                                "whoever controls that text can run commands"
                            } else {
                                "only someone with push, dispatch or write access can set it, but it is pasted into the script before it runs"
                            }
                        ),
                        &job.id,
                        line,
                        col,
                        Some(format!(
                            "Pass it through an environment variable and read the variable in the script:\nenv:\n  VALUE: ${{{{ {expression} }}}}\nrun: echo \"$VALUE\""
                        )),
                        rule_codes::SCRIPT_INJECTION,
                    ));
                }
            }
        }
    }
    Ok(issues)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_outsider_controlled_values() {
        let text = r#"echo "${{ github.event.pull_request.title }}" && git checkout ${{ github.head_ref }}"#;
        assert_eq!(
            risky_expressions(text),
            ["github.event.pull_request.title", "github.head_ref"]
        );
        assert_eq!(
            risky_expressions("echo ${{ github.event.head_commit.message }} ${{ github.event.commits[0].author.email }}").len(),
            2
        );
    }

    #[test]
    fn ignores_values_the_author_controls() {
        for safe in [
            "echo ${{ github.sha }}",
            "echo ${{ github.event.pull_request.number }}",
            "echo ${{ secrets.TOKEN }} ${{ matrix.os }} ${{ env.FOO }}",
            "echo ${{ github.event.pull_request.head.sha }}",
            "echo ${{ github.event_name }} ${{ github.ref_name }}",
            "echo no expression here",
        ] {
            assert!(risky_expressions(safe).is_empty(), "{safe}");
        }
    }

    #[test]
    fn limited_contexts_are_listed_separately() {
        let text = "echo ${{ github.ref_name }} ${{ github.event.inputs.tag }} ${{ github.event.client_payload.version }} ${{ github.head_ref }}";
        assert_eq!(risky_expressions(text), ["github.head_ref"]);
        assert_eq!(
            limited_expressions(text),
            [
                "github.ref_name",
                "github.event.inputs.tag",
                "github.event.client_payload.version"
            ]
        );
        assert!(limited_expressions(
            "echo ${{ github.ref }} ${{ github.ref_type }} ${{ inputs.tag }}"
        )
        .is_empty());
    }

    #[test]
    fn reports_each_expression_once() {
        let text = "echo ${{ github.head_ref }}; echo ${{github.head_ref}}";
        assert_eq!(risky_expressions(text).len(), 1);
    }
}
