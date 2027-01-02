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
    // nothing defines one of these: `nod` is not an orb of this config
    for jobs in [
        "      - build\n",
        "      - hold:\n          type: approval\n",
        "      - node/hold:\n          type: approval\n",
        "      - build\n      - node/test\n",
        "      - nod/test\n",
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
    let found = |yaml: &str| -> Vec<(Severity, String, String)> {
        issues(yaml)
            .into_iter()
            .filter(|i| i.rule_code == Some("PC003"))
            .map(|i| (i.severity, i.message, i.suggestion.unwrap()))
            .collect()
    };
    let jobs = "sast:\n  stage: test\ndeploy:\n  extends: .deploy-template\n";
    let expected = |severity: Severity, advice: &str| {
        ["sast", "deploy"].map(|job| {
            (
                severity.clone(),
                format!("Job '{job}' has no steps"),
                advice.to_string(),
            )
        })
    };
    assert_eq!(
        found(&format!(
            "stages: [test]\ninclude:\n  - template: Security/SAST.gitlab-ci.yml\n{jobs}"
        )),
        expected(
            Severity::Info,
            "Check that an included file gives this job its script"
        )
    );
    assert_eq!(
        found(&format!("stages: [test]\n{jobs}")),
        expected(Severity::Warning, "Add steps to perform work in this job")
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

/// `<<: *name` copies the keys of an anchor into a mapping. GitLab CI and CircleCI both apply it.
const CIRCLECI_MERGE: &str = r#"version: 2.1
base: &base
  docker:
    - image: node
shared: &shared
  <<: *base
  steps:
    - run: make
jobs:
  build:
    <<: *shared
  test:
    <<: *shared
    docker:
      - image: cimg/node:24.1
workflows:
  main:
    jobs: [build, test]
"#;

#[test]
fn a_circleci_job_gets_its_steps_and_its_executor_from_a_merge_key() {
    assert_eq!(messages(CIRCLECI_MERGE, "PC003"), NONE);
    assert_eq!(messages(CIRCLECI_MERGE, "PC027"), NONE);
}

/// What a merge brings in is checked as well. The finding is on the job that uses it; the job's own key wins.
#[test]
fn an_image_from_a_merge_key_is_checked_on_the_job_that_uses_it() {
    let found: Vec<Issue> = issues(CIRCLECI_MERGE)
        .into_iter()
        .filter(|i| i.rule_code == Some("PC010"))
        .collect();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0].message,
        "Job 'build' uses Docker image without explicit tag in container: node"
    );
    assert_eq!(found[0].location.as_ref().unwrap().line, 10);
}

/// A credential in the variables of an anchor is in every job that uses it.
#[test]
fn a_credential_from_a_merge_key_is_reported() {
    let token = ["9f8e7d6c5b4a39281706", "f5e4d3c2b1a098765432"].concat();
    let circleci = CIRCLECI_MERGE.replace(
        "    - image: node\n",
        &format!("    - image: node:24\n  environment:\n    API_TOKEN: {token}\n"),
    );
    let gitlab = format!(
        "stages: [test]\n.shared: &shared\n  API_TOKEN: {token}\nbuild:\n  variables:\n    <<: *shared\n    MODE: fast\n  script: [make]\n"
    );
    for (yaml, jobs) in [(circleci, 2), (gitlab, 1)] {
        let found = messages(&yaml, "PC006");
        assert_eq!(found.len(), jobs, "{yaml}: {found:?}");
        assert!(found[0].contains("'API_TOKEN'"), "{found:?}");
    }
}

/// The comment goes where the finding is, above the job. One at the anchor says nothing about the jobs.
#[test]
fn a_comment_above_the_job_silences_a_finding_from_a_merge_key() {
    let comment = |above: &str| {
        let indent = &above[..above.len() - above.trim_start().len()];
        CIRCLECI_MERGE.replacen(
            above,
            &format!("{indent}# pipechecker: ignore PC010\n{above}"),
            1,
        )
    };
    assert_eq!(messages(&comment("  build:\n"), "PC010"), NONE);
    assert_eq!(messages(&comment("    - image: node\n"), "PC010").len(), 1);
}

#[test]
fn a_gitlab_job_gets_its_script_from_a_merge_key() {
    let yaml = r#"stages: [test]
.base: &base
  image: node
  script: [make]
.more: &more
  <<: *base
  timeout: 10 minutes
.other: &other
  image: node:24
  tags: [docker]
.parent:
  <<: *more
one:
  <<: *more
two:
  <<: [*other, *base]
  timeout: 5 minutes
three:
  extends: .parent
  image: node:24
"#;
    assert_eq!(messages(yaml, "PC003"), NONE);
    assert_eq!(messages(yaml, "PC011"), NONE);
    // the first of a list wins, and a job's own key wins over all of them
    assert_eq!(
        messages(yaml, "PC010"),
        ["Job 'one' uses Docker image without explicit tag in container: node"]
    );
}

/// GitLab itself lets a merge win over a key written before it. PipeChecker follows the YAML rule.
#[test]
fn a_gitlab_jobs_own_key_wins_wherever_it_is_written() {
    let yaml = "stages: [test]\n.base: &base\n  image: node\n  script: [make]\nbuild:\n  image: node:24\n  <<: *base\n";
    assert_eq!(messages(yaml, "PC010"), NONE);
}

/// A name that is missing is a mistake, also when another entry of the workflow has a merge key.
#[test]
fn a_required_name_that_no_merge_key_brings_is_reported() {
    let yaml = |requires: &str| {
        format!(
            "version: 2.1\nshared: &shared\n  name: from-the-anchor\njobs:\n  build: &job\n    docker: [{{image: 'cimg/base:2026.01'}}]\n    steps: [checkout]\n  deploy:\n    <<: *job\nworkflows:\n  release:\n    jobs:\n      - build:\n          <<: *shared\n      - deploy:\n          requires: [{requires}]\n"
        )
    };
    assert_eq!(messages(&yaml("from-the-anchor"), "PC004"), NONE);
    assert_eq!(
        messages(&yaml("ghost"), "PC004"),
        ["Job 'deploy' depends on non-existent job 'ghost'"]
    );
}

/// GitHub has anchors but no merge keys, so nothing is merged there.
#[test]
fn a_merge_key_in_a_github_workflow_is_not_applied() {
    let yaml = "on: push\njobs:\n  build: &base\n    runs-on: ubuntu-latest\n    steps:\n      - run: make\n  test:\n    <<: *base\n";
    assert_eq!(
        messages(yaml, "PC013"),
        ["Job 'test' missing 'runs-on' or 'container'"]
    );
}
