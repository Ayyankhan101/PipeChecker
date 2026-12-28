//! Checkout credentials auditor (PC030, GitHub Actions only, off by default).
//!
//! `actions/checkout` keeps the job's `GITHUB_TOKEN` available to the rest of the job unless the step sets
//! `persist-credentials: false`. Every later step and action in the job can then use it. A job that only builds or
//! tests has no use for that, so this rule suggests switching it off for jobs where nothing needs it.
//!
//! About a third of public workflows check out without setting it, so the rule is off unless the config turns it on
//! (`PC030: info`). It was not gated on a precision study: the folder-comparison version failed its review (ml/README.md,
//! "Does a workflow's own folder tell us which differences are mistakes?"), and the plain version is too common to
//! be a default.
//!
//! A job is left alone when anything in it plausibly needs the credentials: a `git push`, `commit`, `tag`, `merge`,
//! `rebase`, `cherry-pick` or `am`, a `git fetch`, `pull`, `submodule`, `ls-remote` or `lfs` (a private repository needs the
//! token to read from it), `gh pr create` or `gh release`, an action that commits or opens a pull request, a
//! checkout with its own `token:` or `ssh-key:` or with `persist-credentials: true`, or `contents: write` (or
//! `write-all`) permission at the job or, when the job sets none, the workflow level.

use crate::error::Result;
use crate::models::{rule_codes, Issue, Job, Pipeline, Provider, Severity, Step};
use regex::Regex;
use serde_yaml::Value;
use std::sync::OnceLock;

static PUSHES: OnceLock<Regex> = OnceLock::new();

const PUSH_PATTERN: &str = concat!(
    r"(?i)git\s+(push|commit|tag|merge|rebase|cherry-pick|am|fetch|pull|submodule|ls-remote|lfs)\b",
    r"|gh\s+pr\s+create|gh\s+release",
    r"|git-auto-commit|create-pull-request|stefanzweifel|peter-evans|EndBug/add-and-commit",
);

fn is_checkout(step: &Step) -> bool {
    step.uses.as_deref().is_some_and(|u| {
        u.split('@')
            .next()
            .unwrap_or("")
            .eq_ignore_ascii_case("actions/checkout")
    })
}

fn input<'a>(step: &'a Step, key: &str) -> Option<&'a Value> {
    step.with_inputs.as_ref().and_then(|w| w.get(key))
}

fn text_of(v: &Value) -> String {
    match v {
        Value::Bool(b) => b.to_string(),
        Value::String(s) => s.trim().to_string(),
        other => format!("{other:?}"),
    }
}

/// `persist-credentials` as written on a checkout step: `Some(true)`, `Some(false)`, or `None` when it is absent or an
/// expression we cannot read.
fn persist_credentials(step: &Step) -> Option<bool> {
    let text = text_of(input(step, "persist-credentials")?).to_lowercase();
    match text.as_str() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

fn needs_credentials(step: &Step) -> bool {
    if is_checkout(step) {
        return input(step, "token").is_some()
            || input(step, "ssh-key").is_some()
            || persist_credentials(step) == Some(true);
    }
    let pushes = PUSHES.get_or_init(|| Regex::new(PUSH_PATTERN).unwrap());
    step.run.as_deref().is_some_and(|r| pushes.is_match(r))
        || step.uses.as_deref().is_some_and(|u| pushes.is_match(u))
}

/// Whether a `permissions:` value grants write access to repository contents.
fn grants_contents_write(perms: &Value) -> bool {
    match perms {
        Value::String(s) => s.trim() == "write-all",
        Value::Mapping(m) => m
            .get("contents")
            .is_some_and(|v| text_of(v).eq_ignore_ascii_case("write")),
        _ => false,
    }
}

/// Whether `job_id` can write repository contents: its own `permissions:` if it has one, else the workflow's.
fn job_can_write(doc: &Value, job_id: &str) -> bool {
    let job_perms = doc
        .get("jobs")
        .and_then(|j| j.get(job_id))
        .and_then(|j| j.get("permissions"));
    match job_perms {
        Some(p) => grants_contents_write(p),
        None => doc.get("permissions").is_some_and(grants_contents_write),
    }
}

/// Index of the first checkout step that does not mention `persist-credentials` at all. A value we cannot read (an
/// expression) counts as set, so the rule stays quiet about it.
fn first_unset_checkout(job: &Job) -> Option<usize> {
    job.steps
        .iter()
        .position(|s| is_checkout(s) && input(s, "persist-credentials").is_none())
}

pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();
    if pipeline.provider != Provider::GitHubActions {
        return Ok(issues);
    }
    let doc: Value = serde_yaml::from_str(&pipeline.source).unwrap_or(Value::Null);
    for job in &pipeline.jobs {
        let Some(checkout) = first_unset_checkout(job) else {
            continue;
        };
        if job.steps.iter().any(needs_credentials) || job_can_write(&doc, &job.id) {
            continue;
        }
        let (line, col) = pipeline.step_line(&job.id, checkout, "uses");
        issues.push(Issue::for_job_with_code(
            Severity::Info,
            &format!(
                "Job '{}' checks out the repository without 'persist-credentials: false', so its GITHUB_TOKEN stays available to every later step and action in the job, and nothing in the job pushes",
                job.id
            ),
            &job.id,
            line,
            col,
            Some("Add to the checkout step:\nwith:\n  persist-credentials: false".to_string()),
            rule_codes::CHECKOUT_CREDENTIALS,
        ));
    }
    Ok(issues)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers;

    fn found(yaml: &str) -> usize {
        let p = parsers::parse(yaml, Provider::GitHubActions).unwrap();
        audit(&p).unwrap().len()
    }

    fn job(steps: &str) -> String {
        format!("on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n{steps}")
    }

    #[test]
    fn no_checkout_no_finding() {
        assert_eq!(found(&job("      - run: make\n")), 0);
    }

    #[test]
    fn plain_checkout_is_flagged() {
        assert_eq!(
            found(&job(
                "      - uses: actions/checkout@v4\n      - run: make\n"
            )),
            1
        );
        assert_eq!(
            found(&job(
                "      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7\n"
            )),
            1
        );
    }

    #[test]
    fn false_as_bool_or_string_is_fine() {
        for v in ["false", "\"false\"", "'False'"] {
            let y = job(&format!(
                "      - uses: actions/checkout@v4\n        with:\n          persist-credentials: {v}\n"
            ));
            assert_eq!(found(&y), 0, "{v}");
        }
    }

    #[test]
    fn an_expression_value_is_left_alone() {
        let y = job(
            "      - uses: actions/checkout@v4\n        with:\n          persist-credentials: ${{ inputs.keep }}\n",
        );
        assert_eq!(found(&y), 0);
    }

    #[test]
    fn one_unset_checkout_among_two_is_flagged_once() {
        let y = job(concat!(
            "      - uses: actions/checkout@v4\n        with:\n          persist-credentials: false\n",
            "      - uses: actions/checkout@v4\n        with:\n          path: other\n"
        ));
        assert_eq!(found(&y), 1);
    }

    #[test]
    fn a_job_that_pushes_is_left_alone() {
        for run in [
            "git push origin main",
            "git commit -am x",
            "git tag v1 && git push --tags",
            "gh pr create -f",
            "gh release create v1",
        ] {
            let y = job(&format!(
                "      - uses: actions/checkout@v4\n      - run: {run}\n"
            ));
            assert_eq!(found(&y), 0, "{run}");
        }
    }

    #[test]
    fn a_job_that_reads_from_the_remote_later_is_left_alone() {
        for run in [
            "git fetch origin main",
            "git pull --rebase",
            "git submodule update --init",
            "git ls-remote origin",
            "git lfs pull",
        ] {
            let y = job(&format!(
                "      - uses: actions/checkout@v4\n      - run: {run}\n"
            ));
            assert_eq!(found(&y), 0, "{run}");
        }
    }

    #[test]
    fn an_action_that_commits_is_left_alone() {
        for action in [
            "peter-evans/create-pull-request@v6",
            "stefanzweifel/git-auto-commit-action@v5",
            "EndBug/add-and-commit@v9",
        ] {
            let y = job(&format!(
                "      - uses: actions/checkout@v4\n      - uses: {action}\n"
            ));
            assert_eq!(found(&y), 0, "{action}");
        }
    }

    #[test]
    fn a_checkout_with_its_own_token_or_key_or_true_is_left_alone() {
        for input in [
            "token: ${{ secrets.PAT }}",
            "ssh-key: ${{ secrets.KEY }}",
            "persist-credentials: true",
        ] {
            let y = job(&format!(
                "      - uses: actions/checkout@v4\n        with:\n          {input}\n"
            ));
            assert_eq!(found(&y), 0, "{input}");
        }
    }

    #[test]
    fn write_permission_exempts_the_job() {
        let at_job = "on: push\njobs:\n  b:\n    runs-on: x\n    permissions:\n      contents: write\n    steps:\n      - uses: actions/checkout@v4\n";
        let at_flow = "on: push\npermissions: write-all\njobs:\n  b:\n    runs-on: x\n    steps:\n      - uses: actions/checkout@v4\n";
        let narrowed = "on: push\npermissions: write-all\njobs:\n  b:\n    runs-on: x\n    permissions:\n      contents: read\n    steps:\n      - uses: actions/checkout@v4\n";
        let read_only = "on: push\npermissions:\n  contents: read\njobs:\n  b:\n    runs-on: x\n    steps:\n      - uses: actions/checkout@v4\n";
        assert_eq!(found(at_job), 0);
        assert_eq!(found(at_flow), 0);
        assert_eq!(
            found(narrowed),
            1,
            "the job's own permissions replace the workflow's"
        );
        assert_eq!(found(read_only), 1);
    }

    #[test]
    fn a_push_in_another_job_does_not_exempt_this_one() {
        let y = "on: push\njobs:\n  test:\n    runs-on: x\n    steps:\n      - uses: actions/checkout@v4\n  release:\n    runs-on: x\n    steps:\n      - uses: actions/checkout@v4\n      - run: git push\n";
        let p = parsers::parse(y, Provider::GitHubActions).unwrap();
        let issues = audit(&p).unwrap();
        assert_eq!(issues.len(), 1);
        assert!(issues[0].message.contains("'test'"));
    }

    #[test]
    fn other_providers_are_silent() {
        let y = "build:\n  script:\n    - git clone x\n";
        let p = parsers::parse(y, Provider::GitLabCI).unwrap();
        assert!(audit(&p).unwrap().is_empty());
    }
}
