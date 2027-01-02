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

/// `$/path` names an action or a reusable workflow in the same repository. GitHub does not allow a version on it.
#[test]
fn a_same_repository_reference_with_a_dollar_sign_is_not_reported_as_unversioned() {
    let yaml = r#"
on: push
permissions: read-all
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: $/.github/actions/setup
"#;
    assert!(!codes(yaml, "build").contains(&"PC009"));
}

/// A version there is a mistake, but not one that a release tag or a commit would fix, so no pinning advice.
#[test]
fn a_same_repository_reference_gets_no_advice_to_pin_it() {
    let yaml = r#"
on: push
permissions: read-all
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: $/.github/actions/setup@main
  call:
    uses: $/.github/workflows/release.yml@v1
"#;
    for (job, code) in [("build", "PC031"), ("call", "PC032")] {
        let found = codes(yaml, job);
        assert!(!found.contains(&code), "{job}: {found:?}");
    }
}

/// PC010 findings of a job with this container image and this service image.
fn image_findings(container: &str, service: &str) -> Vec<String> {
    let yaml = format!("on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    container: {container}\n    services:\n      db:\n        image: {service}\n    steps:\n      - run: echo hi\n");
    audit_content(&yaml, AuditOptions::default())
        .unwrap()
        .issues
        .into_iter()
        .filter(|i| i.rule_code == Some("PC010"))
        .map(|i| i.message)
        .collect()
}

/// The tag can be part of the value, which only GitHub knows.
#[test]
fn an_image_whose_name_ends_in_an_expression_is_not_reported_as_untagged() {
    for image in [
        "${{ matrix.image }}",
        "${{ fromJSON(inputs.container) }}",
        "ghcr.io/owner/${{ matrix.image }}",
        "node${{ matrix.suffix }}",
    ] {
        assert_eq!(
            image_findings(image, image),
            Vec::<String>::new(),
            "{image}"
        );
    }
}

#[test]
fn an_image_whose_tag_can_be_read_next_to_an_expression_is_still_reported() {
    for image in [
        "ghcr.io/x-${{ matrix.v }}:latest",
        "${{ env.REGISTRY }}/node",
    ] {
        assert_eq!(image_findings(image, image).len(), 2, "{image}");
    }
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

fn infos(yaml: &str) -> Vec<String> {
    audit_content(yaml, AuditOptions::default())
        .unwrap()
        .issues
        .into_iter()
        .map(|i| i.message)
        .collect()
}

#[test]
fn github_permissions_is_a_known_top_level_key() {
    let yaml = "on: push\npermissions:\n  contents: read\njobs:\n  a:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    steps:\n      - run: echo hi\n";
    assert!(
        !infos(yaml)
            .iter()
            .any(|m| m.contains("Unknown top-level key")),
        "{:?}",
        infos(yaml)
    );
}

#[test]
fn github_cache_mode_is_a_known_top_level_key() {
    let yaml = "on: push\ncache-mode: none\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n";
    assert!(
        !infos(yaml).iter().any(|m| m.contains("Unknown top-level")),
        "{:?}",
        infos(yaml)
    );
}

#[test]
fn gitlab_jobs_are_not_unknown_top_level_keys() {
    let yaml =
        "stages:\n  - build\nbuild:\n  stage: build\n  script:\n    - echo hi\nbogus_setting: 1\n";
    let messages = infos(yaml);
    assert!(
        !messages
            .iter()
            .any(|m| m.contains("Unknown top-level key") && m.contains("'build'")),
        "a job was reported as an unknown key: {messages:?}"
    );
    assert!(
        messages.iter().any(|m| m.contains("'bogus_setting'")),
        "a real unknown scalar key should still be reported: {messages:?}"
    );
}

#[test]
fn numeric_and_boolean_env_values_are_plain_text() {
    // `20` and `true` must reach the secret check as "20" and "true", not as Rust debug strings.
    let yaml = "on: push\nenv:\n  NODE_VERSION: 20\n  ENABLED: true\njobs:\n  a:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    steps:\n      - run: echo hi\n";
    let pipeline =
        pipechecker::parsers::parse(yaml, pipechecker::models::Provider::GitHubActions).unwrap();
    let get = |k: &str| {
        pipeline
            .env
            .iter()
            .find(|e| e.key == k)
            .unwrap()
            .value
            .clone()
    };
    assert_eq!(get("NODE_VERSION"), "20");
    assert_eq!(get("ENABLED"), "true");
}

/// The line and the message of every finding of this rule.
fn findings(yaml: &str, code: &str) -> Vec<(usize, String)> {
    audit_content(yaml, AuditOptions::default())
        .unwrap()
        .issues
        .into_iter()
        .filter(|i| i.rule_code == Some(code))
        .map(|i| (i.location.map_or(0, |l| l.line), i.message))
        .collect()
}

#[test]
fn an_undeclared_variable_is_reported_once_per_step() {
    let yaml = r#"
on: push
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - run: echo ${{ env.TAG }} ${{ env.SUM }} ${{ env.TAG }}
      - uses: owner/action@v1
        with:
          key: ${{ env.TAG }}
          path: ${{ env.TAG }}
"#;
    let reads = |name: &str| format!("Job 'build' references undeclared env var: {name}");
    assert_eq!(
        findings(yaml, "PC008"),
        [(7, reads("TAG")), (7, reads("SUM")), (9, reads("TAG"))]
    );
}

/// A workflow with one job `build`, whose line 5 is `key`.
fn job_with(key: &str) -> String {
    format!("on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    {key}\n    steps:\n      - run: make\n")
}

#[test]
fn a_timeout_that_is_not_a_whole_number_is_still_a_timeout() {
    for key in [
        "timeout-minutes: ${{ matrix.timeout || 30 }}",
        "timeout-minutes: ${{ fromJSON(needs.plan.outputs.minutes) }}",
        "timeout-minutes: 7.5",
        "timeout-minutes: '30'",
        "\"timeout-minutes\": ${{ inputs.minutes }}",
    ] {
        assert_eq!(findings(&job_with(key), "PC011"), [], "{key}");
    }
}

#[test]
fn a_job_with_no_timeout_or_one_that_is_not_a_time_is_reported() {
    for key in [
        "name: no timeout-minutes here",
        "timeout-minutes:",
        "timeout-minutes: null",
        "timeout-minutes: ''",
        "timeout-minutes: abc",
        "timeout-minutes: nan",
        "timeout-minutes: true",
        "timeout-minutes: []",
        "timeout-minutes: -5",
    ] {
        assert_eq!(findings(&job_with(key), "PC011").len(), 1, "{key}");
    }
    let step_only =
        job_with("name: x").replace("run: make", "run: make\n        timeout-minutes: 5");
    assert_eq!(findings(&step_only, "PC011").len(), 1);
}

/// A workflow with these triggers and no `concurrency:`.
fn triggered_by(on: &str) -> String {
    format!(
        "on: {on}\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: make\n"
    )
}

/// The group belongs in the workflow that calls this one: `github.workflow` is the name of the caller here, so the
/// group that PC021 suggests would be the caller's own.
#[test]
fn a_workflow_that_others_only_call_needs_no_concurrency_group() {
    for on in [
        "workflow_call",
        "[workflow_call]",
        "\n  workflow_call:",
        "\n  workflow_call:\n    inputs:\n      a:\n        type: string",
    ] {
        assert_eq!(findings(&triggered_by(on), "PC021"), [], "{on}");
    }
}

#[test]
fn a_workflow_with_another_trigger_still_needs_a_concurrency_group() {
    for on in [
        "push",
        "[workflow_call, push]",
        "\n  workflow_call:\n  workflow_dispatch:",
        "[]",
    ] {
        assert_eq!(findings(&triggered_by(on), "PC021").len(), 1, "{on}");
    }
}

/// A workflow that caches a folder under this key.
fn cached_under(key: &str) -> String {
    format!("on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/cache@v5\n        with:\n          path: out\n          key: {key}\n")
}

#[test]
fn a_cache_key_that_holds_a_hash_or_a_computed_value_is_not_static() {
    for key in [
        "deps-${{ hashFiles('Cargo.lock') }}",
        "deps-${{ hashfiles('Cargo.lock') }}",
        "${{ steps.key.outputs.key }}",
        "${{ steps['key'].outputs['key'] }}",
        "${{ steps[matrix.key_step].outputs.key }}",
        "primes-${{ runner.os }}-${{ github.run_id }}",
        "primes-${{ github.run_number }}",
        "build-${{ needs.plan.outputs.key }}",
        "build-${{ github.sha }}",
        "build-${{ github.event.pull_request.head.sha || github.ref }}",
        "llvm-${{ env.LLVM_VERSION }}-${{ env.LLVM_WIN64_SHA256 }}",
        "tool-${{ env.TOOL_SHA }}",
        "tool-${{ matrix.tool.digest }}",
        "tool-${{ inputs.source-hash }}",
    ] {
        assert_eq!(findings(&cached_under(key), "PC017"), [], "{key}");
    }
}

#[test]
fn a_cache_key_that_stays_the_same_when_the_content_changes_is_still_reported() {
    for key in [
        "apt-packages-v2",
        "${{ runner.os }}-build",
        "build-${{ github.ref }}",
        "node-sha256-${{ runner.os }}",
        "steps.key.outputs.key",
        "tests-${{ matrix.shard }}",
        "tests-${{ inputs.shared }}",
        "build-${{ env.BUILD_OUTPUTS }}",
        "build-${{ inputs.outputs-dir }}",
        "build-${{ vars.CACHE_HASH_SALT }}",
        "build-${{ env.HASH_SEED }}",
        "build-${{ inputs.hash-files }}",
        "build-${{ github.run_attempt }}",
        "build-${{ env.GITHUB_RUN_ID }}",
        "build-github.run_id",
        "tests-${{ format('sha-{0}', runner.os) }}",
        "42",
    ] {
        assert_eq!(findings(&cached_under(key), "PC017").len(), 1, "{key}");
    }
}
