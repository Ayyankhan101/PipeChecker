//! Jobs that call a reusable workflow (job-level `uses:`) legitimately have no
//! `steps`, `runs-on` or `timeout-minutes`. They must not trigger PC003, PC011 or PC013.
//! Found by a neural network that learned to reproduce these false positives (see ml/README.md).

use pipechecker::{audit_content, AuditOptions};

const WORKFLOW: &str = r#"
name: CI
on: push
permissions:
  contents: read
jobs:
  call:
    uses: ./.github/workflows/reusable.yml
    with:
      env: prod
    secrets: inherit
  plain:
    steps:
      - run: echo hi
"#;

fn codes_for(job: &str) -> Vec<&'static str> {
    let options = AuditOptions {
        check_docker_images: false,
        ..AuditOptions::default()
    };
    let result = audit_content(WORKFLOW, options).unwrap();
    result
        .issues
        .iter()
        .filter(|i| i.location.as_ref().and_then(|l| l.job.as_deref()) == Some(job))
        .filter_map(|i| i.rule_code)
        .collect()
}

#[test]
fn reusable_call_job_is_not_flagged_for_missing_steps_runner_or_timeout() {
    let codes = codes_for("call");
    for code in ["PC003", "PC011", "PC013"] {
        assert!(
            !codes.contains(&code),
            "{code} fired on a reusable call: {codes:?}"
        );
    }
}

#[test]
fn ordinary_job_is_still_flagged() {
    let codes = codes_for("plain");
    for code in ["PC011", "PC013"] {
        assert!(
            codes.contains(&code),
            "{code} should fire on a plain job: {codes:?}"
        );
    }
}
