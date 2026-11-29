//! Regression tests for two linter false positives found while training a model on its output
//! (see ml/README.md): local actions flagged PC009, and PC008 depending on job order.

use pipechecker::{audit_content, AuditOptions};

fn codes(yaml: &str, job: &str) -> Vec<&'static str> {
    let options = AuditOptions {
        check_docker_images: true,
        ..AuditOptions::default()
    };
    audit_content(yaml, options)
        .unwrap()
        .issues
        .iter()
        .filter(|i| i.location.as_ref().and_then(|l| l.job.as_deref()) == Some(job))
        .filter_map(|i| i.rule_code)
        .collect()
}

#[test]
fn local_action_is_not_reported_as_unversioned() {
    let yaml = r#"
on: push
permissions: read-all
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: ./.github/actions/setup
"#;
    assert!(!codes(yaml, "build").contains(&"PC009"));
}

#[test]
fn remote_action_without_version_is_still_reported() {
    let yaml = r#"
on: push
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout
"#;
    assert!(codes(yaml, "build").contains(&"PC009"));
}

#[test]
fn env_declared_in_another_job_does_not_hide_an_undeclared_reference() {
    // `consumer` reads FOO but only `producer` declares it, so PC008 must fire for `consumer`
    // no matter in which order the jobs are visited.
    let yaml = r#"
on: push
jobs:
  producer:
    runs-on: ubuntu-latest
    env:
      FOO: bar
    steps:
      - run: echo hi
  consumer:
    runs-on: ubuntu-latest
    steps:
      - run: echo ${{ env.FOO }}
"#;
    for _ in 0..20 {
        assert!(codes(yaml, "consumer").contains(&"PC008"));
        assert!(!codes(yaml, "producer").contains(&"PC008"));
    }
}
