//! Findings on GitLab CI and CircleCI files that told people to fix something that was right. Each test has the case
//! that must stay quiet and, next to it, the mistake that must still be reported.

use pipechecker::{audit_content, AuditOptions, Issue, Severity};

fn issues(yaml: &str) -> Vec<Issue> {
    let options = AuditOptions {
        check_docker_images: true,
        ..AuditOptions::default()
    };
    audit_content(yaml, options).unwrap().issues
}

/// The messages of one rule.
fn messages(yaml: &str, code: &str) -> Vec<String> {
    issues(yaml)
        .into_iter()
        .filter(|i| i.rule_code == Some(code))
        .map(|i| i.message)
        .collect()
}

const NONE: [&str; 0] = [];

/// A CircleCI step has no version: the one of an orb is written once, under `orbs:`.
#[test]
fn a_circleci_step_is_not_an_action_without_a_version() {
    let yaml = r#"
version: 2.1
orbs:
  node: circleci/node@7.1.0
jobs:
  build:
    docker:
      - image: cimg/node:24.1
    steps:
      - checkout:
          path: ~/app
      - restore_cache:
          keys: [v1-deps]
      - node/install-packages:
          pkg-manager: npm
      - setup_remote_docker:
          docker_layer_caching: true
      - when:
          condition: << pipeline.parameters.deploy >>
          steps: [checkout]
      - persist_to_workspace:
          root: .
          paths: [dist]
workflows:
  main:
    jobs: [build]
"#;
    assert_eq!(messages(yaml, "PC009"), NONE);
}

#[test]
fn a_github_action_without_a_version_is_still_reported() {
    let yaml = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout\n";
    assert_eq!(
        messages(yaml, "PC009"),
        ["Job 'build' uses action without version: actions/checkout"]
    );
}

#[test]
fn a_circleci_job_with_any_kind_of_executor_has_one() {
    for executor in [
        "executor: node/default",
        "executor: {name: node/default, tag: '24.1'}",
        "macos: {xcode: 16.2.0}",
        "machine: true",
        "docker: [{image: 'cimg/base:2026.01'}]",
    ] {
        let yaml = format!("version: 2.1\njobs:\n  build:\n    {executor}\n    steps: [checkout]\nworkflows:\n  main:\n    jobs: [build]\n");
        assert_eq!(messages(&yaml, "PC027"), NONE, "{executor}");
    }
    let yaml = "version: 2.1\njobs:\n  build:\n    steps: [checkout]\nworkflows:\n  main:\n    jobs: [build]\n";
    assert_eq!(
        messages(yaml, "PC027"),
        ["Job 'build' has no executor specified"]
    );
}

/// An orb brings its own jobs, so a config can do without a `jobs:` section.
#[test]
fn a_circleci_config_that_runs_only_orb_jobs_is_not_empty() {
    let yaml = |jobs: &str| {
        format!("version: 2.1\norbs:\n  node: circleci/node@7.1.0\nworkflows:\n  main:\n    jobs:\n{jobs}")
    };
    for jobs in [
        "      - node/test\n",
        "      - node/test:\n          name: unit tests\n",
        "      - hold:\n          type: approval\n      - node/test:\n          requires: [hold]\n",
    ] {
        assert_eq!(messages(&yaml(jobs), "PC001"), NONE, "{jobs}");
    }
    // nothing defines these
    for jobs in [
        "      - build\n",
        "      - hold:\n          type: approval\n",
    ] {
        assert_eq!(
            messages(&yaml(jobs), "PC001"),
            ["Pipeline has no jobs defined"],
            "{jobs}"
        );
    }
}

/// The jobs can all be in the included files.
#[test]
fn a_gitlab_file_that_includes_its_jobs_is_not_empty() {
    for include in [
        "include:\n  - local: ci/jobs.yml\n",
        "include:\n  - project: group/templates\n    file: ci.yml\nvariables:\n  A: b\n",
        "include: ci/jobs.yml\nworkflow:\n  rules:\n    - if: $CI_COMMIT_TAG\n",
    ] {
        let yaml = format!("stages: [test]\n{include}");
        assert_eq!(messages(&yaml, "PC001"), NONE, "{yaml}");
    }
    for yaml in [
        "stages: [test]\n",
        "stages: [test]\ninclude: []\n",
        "stages: [test]\n.hidden:\n  script: [make]\n",
    ] {
        let found = messages(yaml, "PC001");
        for message in [
            "Pipeline has no jobs defined",
            "GitLab CI has no jobs defined",
        ] {
            assert!(found.iter().any(|m| m == message), "{yaml}: {found:?}");
        }
    }
}

/// A job can get its script from a job of the same name, or from a parent, in an included file.
#[test]
fn a_gitlab_job_without_a_script_is_a_note_when_a_file_is_included() {
    let levels = |yaml: &str| -> Vec<(Severity, String)> {
        issues(yaml)
            .into_iter()
            .filter(|i| i.rule_code == Some("PC003"))
            .map(|i| (i.severity, i.message))
            .collect()
    };
    let jobs = "sast:\n  stage: test\ndeploy:\n  extends: .deploy-template\n";
    let said = |severity: Severity| {
        vec![
            (severity.clone(), "Job 'sast' has no steps".to_string()),
            (severity, "Job 'deploy' has no steps".to_string()),
        ]
    };
    assert_eq!(
        levels(&format!(
            "stages: [test]\ninclude:\n  - template: Security/SAST.gitlab-ci.yml\n{jobs}"
        )),
        said(Severity::Info)
    );
    assert_eq!(
        levels(&format!("stages: [test]\n{jobs}")),
        said(Severity::Warning)
    );
}

/// `executor:` names an executor, and this name has no tag to add.
#[test]
fn the_name_of_a_circleci_executor_is_not_an_image() {
    for executor in [
        "executor: win/default",
        "executor: {name: win/default, size: large}",
    ] {
        let yaml = format!("version: 2.1\njobs:\n  build:\n    {executor}\n    steps: [checkout]\nworkflows:\n  main:\n    jobs: [build]\n");
        assert_eq!(messages(&yaml, "PC010"), NONE, "{executor}");
    }
}

/// A variable at the end of an image's name can hold the tag, as `${{ }}` can on GitHub.
#[test]
fn an_image_that_ends_in_a_variable_may_have_a_tag() {
    let gitlab = |image: &str| {
        format!("stages: [test]\nbuild:\n  image: \"{image}\"\n  services: [\"{image}\"]\n  script: [make]\n")
    };
    let circleci = |image: &str| {
        format!("version: 2.1\njobs:\n  build:\n    docker:\n      - image: \"{image}\"\n      - image: \"{image}\"\n    steps: [checkout]\nworkflows:\n  main:\n    jobs: [build]\n")
    };
    for image in [
        "$IMAGE",
        "${IMAGE}",
        "registry.example.com/$IMAGE",
        "$CI_REGISTRY/app${SUFFIX}",
    ] {
        assert_eq!(messages(&gitlab(image), "PC010"), NONE, "GitLab {image}");
        assert_eq!(
            messages(&circleci(image), "PC010"),
            NONE,
            "CircleCI {image}"
        );
    }
    for image in ["<< parameters.image >>", "cimg/<<parameters.image>>"] {
        assert_eq!(
            messages(&circleci(image), "PC010"),
            NONE,
            "CircleCI {image}"
        );
    }
    // the variable is not at the end, or GitLab sets it and it never holds a tag
    for image in [
        "$CI_REGISTRY/app",
        "$CI_REGISTRY_IMAGE",
        "${CI_REGISTRY_IMAGE}",
        "node",
        "$IMAGE:latest",
    ] {
        assert_eq!(messages(&gitlab(image), "PC010").len(), 2, "GitLab {image}");
    }
    for image in [
        "$REGISTRY/app",
        "<< parameters.registry >>/app",
        "node",
        "<< parameters.image >>:latest",
    ] {
        assert_eq!(
            messages(&circleci(image), "PC010").len(),
            2,
            "CircleCI {image}"
        );
    }
}

/// GitHub does not fill in `$NAME` there.
#[test]
fn a_dollar_sign_in_a_github_image_changes_nothing() {
    let yaml = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    container: $IMAGE\n    steps:\n      - run: make\n";
    assert_eq!(
        messages(yaml, "PC010"),
        ["Job 'build' uses Docker image without explicit tag in container: $IMAGE"]
    );
}
