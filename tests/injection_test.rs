//! PC029: outsider-controlled `${{ }}` values written into scripts.

use pipechecker::{audit_content, AuditOptions, Config};

const VULNERABLE: &str = "name: CI
on: pull_request
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    permissions:
      contents: read
    steps:
      - name: greet
        run: echo \"Title ${{ github.event.pull_request.title }}\"
      - name: branch
        run: git checkout -b 'pr/${{ github.head_ref }}'
";

const SAFE: &str = "name: CI
on: pull_request
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    permissions:
      contents: read
    steps:
      - name: greet
        env:
          TITLE: ${{ github.event.pull_request.title }}
        run: echo \"Title $TITLE\"
      - uses: actions/checkout@v4
        with:
          ref: ${{ github.event.pull_request.head.ref }}
      - name: guarded
        if: github.head_ref == 'main'
        run: echo ${{ github.sha }} ${{ github.event.pull_request.number }}
";

fn pc029(content: &str) -> Vec<String> {
    audit_content(content, AuditOptions::default())
        .unwrap()
        .issues
        .into_iter()
        .filter(|i| i.rule_code == Some("PC029"))
        .map(|i| i.message)
        .collect()
}

#[test]
fn flags_each_outsider_controlled_value_in_a_run_script() {
    let found = pc029(VULNERABLE);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found
        .iter()
        .any(|m| m.contains("github.event.pull_request.title")));
    assert!(found.iter().any(|m| m.contains("github.head_ref")));
}

#[test]
fn the_environment_variable_pattern_and_non_script_uses_are_quiet() {
    assert!(pc029(SAFE).is_empty(), "{:?}", pc029(SAFE));
}

#[test]
fn reaches_github_script_but_not_other_providers() {
    let script = "name: CI
on: issues
jobs:
  triage:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    permissions:
      issues: write
    steps:
      - uses: actions/github-script@v7
        with:
          script: |
            console.log(`${{ github.event.issue.title }}`)
";
    assert_eq!(pc029(script).len(), 1);
    let gitlab = "stages: [build]
build:
  stage: build
  script:
    - echo ${{ github.head_ref }}
";
    assert!(pc029(gitlab).is_empty());
}

#[test]
fn branch_names_and_dispatch_inputs_are_info_not_warnings() {
    let workflow = "name: CI
on: workflow_dispatch
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    permissions:
      contents: read
    steps:
      - run: echo ${{ github.ref_name }} ${{ github.event.inputs.tag }}
";
    let issues: Vec<_> = audit_content(workflow, AuditOptions::default())
        .unwrap()
        .issues
        .into_iter()
        .filter(|i| i.rule_code == Some("PC029"))
        .collect();
    assert_eq!(issues.len(), 2, "{issues:?}");
    assert!(issues
        .iter()
        .all(|i| i.severity == pipechecker::Severity::Info));
}

#[test]
fn can_be_switched_off_by_rule_code() {
    let config: Config = serde_yaml::from_str("rules:\n  PC029: off\n").unwrap();
    let mut issues = audit_content(VULNERABLE, AuditOptions::default())
        .unwrap()
        .issues;
    config.apply_levels(&mut issues);
    assert!(issues.iter().all(|i| i.rule_code != Some("PC029")));
}
