//! Extended parser tests for CircleCI — edge cases

use pipechecker::parsers::{detect_provider, parse};

#[test]
fn test_named_executor_not_defined() {
    let yaml = r#"
version: 2.1

executors:
  my-executor:
    docker:
      - image: node:20

jobs:
  build:
    executor: my-executor
    steps:
      - checkout

workflows:
  version: 2
  build:
    jobs:
      - build
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    // Parser captures as "executor:my-executor" marker string
    assert_eq!(
        pipeline.jobs[0].container_image,
        Some("executor:my-executor".to_string())
    );
}

#[test]
fn test_orb_with_parameters() {
    let yaml = r#"
version: 2.1

jobs:
  build:
    docker:
      - image: node:20
    steps:
      - my-orb/command@v1:
          input1: value1
          input2: value2

workflows:
  version: 2
  build:
    jobs:
      - build
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    let step = &pipeline.jobs[0].steps[0];
    assert_eq!(step.name, Some("my-orb/command@v1".to_string()));
    assert_eq!(step.uses, Some("my-orb/command@v1".to_string()));
    assert!(step.with_inputs.is_some());
}

#[test]
fn test_approval_step() {
    let yaml = r#"
version: 2.1

jobs:
  build:
    docker:
      - image: node:20
    steps:
      - type: approval
        when: << pipeline.parameters.run_approval >>

workflows:
  version: 2
  build:
    jobs:
      - build
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    // Approval step treated as custom orb-like step
    let step = &pipeline.jobs[0].steps[0];
    assert_eq!(step.name, Some("type".to_string()));
}

#[test]
fn test_workflow_requires_on_job() {
    let yaml = r#"
version: 2.1

jobs:
  test:
    docker:
      - image: node:20
    steps:
      - checkout
  build:
    docker:
      - image: node:20
    steps:
      - checkout
workflows:
  version: 2
  build:
    jobs:
      - test
      - build:
          requires:
            - test
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    // Job-level requires should set depends_on for 'build'
    let build_job = pipeline.jobs.iter().find(|j| j.id == "build").unwrap();
    assert!(build_job.depends_on.contains(&"test".to_string()));
}

#[test]
fn test_step_with_context() {
    let yaml = r#"
version: 2.1

jobs:
  build:
    docker:
      - image: node:20
    steps:
      - attach_workspace:
          at: ~/project

workflows:
  version: 2
  build:
    jobs:
      - build
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    let step = &pipeline.jobs[0].steps[0];
    assert_eq!(step.name, Some("attach_workspace".to_string()));
    assert!(step.with_inputs.is_some());
}

#[test]
fn test_step_with_type_and_name() {
    let yaml = r#"
version: 2.1

jobs:
  build:
    docker:
      - image: node:20
    steps:
      - say-hello:
          when: << pipeline.parameters.run_hello >>

workflows:
  version: 2
  build:
    jobs:
      - build
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    let step = &pipeline.jobs[0].steps[0];
    assert_eq!(step.name, Some("say-hello".to_string()));
}

#[test]
fn test_multiple_docker_images_in_job() {
    let yaml = r#"
version: 2.1

jobs:
  build:
    docker:
      - image: node:20
      - image: postgres:15
        alias: db
    steps:
      - checkout

workflows:
  version: 2
  build:
    jobs:
      - build
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    let job = &pipeline.jobs[0];
    assert_eq!(job.container_image, Some("node:20".to_string()));
    assert_eq!(job.service_images, vec!["postgres:15"]);
}

#[test]
fn test_job_without_workflow() {
    let yaml = r#"
version: 2.1

jobs:
  build:
    docker:
      - image: node:20
    steps:
      - checkout
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    // Job should be parsed even if not referenced in any workflow
    assert_eq!(pipeline.jobs.len(), 1);
    assert_eq!(pipeline.jobs[0].id, "build");
}

#[test]
fn test_circleci_named_executor_reference() {
    let yaml = r#"
version: 2.1

executors:
  my-executor:
    docker:
      - image: node:20

jobs:
  build:
    executor: my-executor
    steps:
      - checkout

workflows:
  version: 2
  build:
    jobs:
      - build
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    // Parser uses executor as marker
    assert_eq!(
        pipeline.jobs[0].container_image,
        Some("executor:my-executor".to_string())
    );
}

// ---------------------------------------------------------------------------
// Each workflow is its own graph
// ---------------------------------------------------------------------------

/// A config with these jobs under `jobs:` and this text under `workflows:`.
fn config(jobs: &[&str], workflows: &str) -> String {
    let jobs: String = jobs
        .iter()
        .map(|j| {
            format!(
                "  {j}:\n    docker:\n      - image: cimg/base:2026.01\n    steps:\n      - run: echo {j}\n"
            )
        })
        .collect();
    format!("version: 2.1\njobs:\n{jobs}workflows:\n{workflows}")
}

fn findings(yaml: &str, code: &str) -> Vec<pipechecker::Issue> {
    pipechecker::audit_content(yaml, pipechecker::AuditOptions::default())
        .unwrap()
        .issues
        .into_iter()
        .filter(|i| i.rule_code == Some(code))
        .collect()
}

fn messages(yaml: &str, code: &str) -> Vec<String> {
    findings(yaml, code)
        .into_iter()
        .map(|i| i.message)
        .collect()
}

fn needs(yaml: &str, job: &str) -> Vec<String> {
    let pipeline = parse(yaml, detect_provider(yaml).unwrap()).unwrap();
    let job = pipeline.jobs.iter().find(|j| j.id == job).unwrap();
    job.depends_on.clone()
}

const NONE: [&str; 0] = [];

#[test]
fn two_workflows_with_opposite_orders_are_not_a_cycle() {
    let yaml = config(
        &["a", "b"],
        "  first:\n    jobs:\n      - a\n      - b:\n          requires: [a]\n  second:\n    jobs:\n      - b\n      - a:\n          requires: [b]\n",
    );
    assert_eq!(messages(&yaml, "PC005"), NONE);
    assert_eq!(messages(&yaml, "PC004"), NONE);
}

#[test]
fn a_cycle_inside_one_workflow_is_reported() {
    let yaml = config(
        &["a", "b"],
        "  fine:\n    jobs:\n      - a\n  nightly:\n    jobs:\n      - a:\n          requires: [b]\n      - b:\n          requires: [a]\n",
    );
    let found = findings(&yaml, "PC005");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0].message,
        "Circular dependency detected: a -> b -> a"
    );
    assert_eq!(
        found[0].location.as_ref().unwrap().job.as_deref(),
        Some("a")
    );
    let advice = found[0].suggestion.as_deref().unwrap();
    assert!(advice.contains("workflow 'nightly'"), "{advice}");
}

#[test]
fn an_approval_step_and_a_name_alias_can_be_required() {
    let yaml = config(
        &["build", "deploy"],
        "  release:\n    jobs:\n      - build:\n          name: build-linux\n      - hold:\n          type: approval\n          requires: [build-linux]\n      - deploy:\n          requires: [hold]\n",
    );
    assert_eq!(messages(&yaml, "PC004"), NONE);
    assert_eq!(needs(&yaml, "deploy"), ["build"]);
}

#[test]
fn an_orb_job_can_be_required() {
    let yaml = config(
        &["deploy"],
        "  release:\n    jobs:\n      - node/test\n      - deploy:\n          requires: [node/test]\n",
    );
    assert_eq!(messages(&yaml, "PC004"), NONE);
    assert_eq!(needs(&yaml, "deploy"), NONE);
}

/// A job that was renamed under `jobs:` but not in the workflow: CircleCI refuses the file.
#[test]
fn a_listed_job_that_is_not_defined_is_reported() {
    let yaml = config(
        &["build", "deploy"],
        "  release:\n    jobs:\n      - build\n      - test:\n          requires: [build]\n      - deploy:\n          requires: [test]\n",
    );
    assert_eq!(
        messages(&yaml, "PC004"),
        ["Job 'deploy' depends on non-existent job 'test'"]
    );
    assert_eq!(needs(&yaml, "deploy"), ["test"]);

    // the advice names the job to define, not the name the step goes by
    let yaml = config(
        &["deploy"],
        "  release:\n    jobs:\n      - unit:\n          name: test\n      - deploy:\n          requires: [test]\n",
    );
    let found = findings(&yaml, "PC004");
    assert_eq!(found.len(), 1, "{found:?}");
    let advice = found[0].suggestion.as_deref().unwrap();
    assert!(advice.contains("'unit'"), "{advice}");
}

/// A merge key under `jobs:` can bring in jobs, so a job that is not spelled out there may still be defined.
#[test]
fn a_job_from_a_merge_key_is_not_called_missing() {
    let yaml = "version: 2.1\nx: &shared\n  test:\n    docker: [{image: 'cimg/base:2026.01'}]\n    steps: [checkout]\njobs:\n  <<: *shared\n  deploy:\n    docker: [{image: 'cimg/base:2026.01'}]\n    steps: [checkout]\nworkflows:\n  release:\n    jobs:\n      - test\n      - deploy:\n          requires: [test]\n";
    assert_eq!(messages(yaml, "PC004"), NONE);
}

#[test]
fn a_required_name_that_is_not_in_the_workflow_is_reported() {
    let yaml = config(
        &["deploy"],
        "  release:\n    jobs:\n      - deploy:\n          requires: [ghost]\n",
    );
    let found = findings(&yaml, "PC004");
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        found[0].message,
        "Job 'deploy' depends on non-existent job 'ghost'"
    );
    let advice = found[0].suggestion.as_deref().unwrap();
    assert!(advice.contains("workflow 'release'"), "{advice}");
    assert_eq!(needs(&yaml, "deploy"), ["ghost"]);
}

#[test]
fn a_job_of_another_workflow_is_named_as_such() {
    let yaml = config(
        &["build", "test", "deploy"],
        "  build-test:\n    jobs:\n      - build\n      - test:\n          requires: [build]\n  deploy-wf:\n    jobs:\n      - deploy:\n          requires: [test]\n",
    );
    assert_eq!(
        messages(&yaml, "PC004"),
        ["Job 'deploy' requires 'test', which is not in workflow 'deploy-wf'"]
    );
}

#[test]
fn names_circleci_makes_up_are_not_reported() {
    let cases = [
        (
            "matrix",
            "      - build:\n          matrix:\n            parameters:\n              os: [linux, mac]\n      - deploy:\n          requires: [build-linux]\n",
        ),
        (
            "matrix with a name",
            "      - build:\n          name: build-<<matrix.os>>\n          matrix:\n            parameters:\n              os: [linux, mac]\n      - deploy:\n          requires: [build-linux]\n",
        ),
        (
            "parameter in requires",
            "      - build\n      - deploy:\n          requires: [\"<< pipeline.parameters.first >>\"]\n",
        ),
        (
            "same job twice",
            "      - build\n      - build\n      - deploy:\n          requires: [build-1]\n",
        ),
        (
            "name from a merge key",
            "      - build:\n          <<: *shared\n      - deploy:\n          requires: [from-the-anchor]\n",
        ),
        (
            "job group",
            "      - checks\n      - deploy:\n          requires: [lint-in-the-group]\n",
        ),
    ];
    for (what, jobs) in cases {
        let yaml = format!(
            "shared: &shared\n  name: from-the-anchor\njob-groups:\n  checks:\n    jobs:\n      - build\n{}",
            config(&["build", "deploy"], &format!("  release:\n    jobs:\n{jobs}"))
        );
        assert_eq!(messages(&yaml, "PC004"), NONE, "{what}");
        // the dashboard draws a "missing job" box for a need that is not a job
        let unknown: Vec<String> = needs(&yaml, "deploy")
            .into_iter()
            .filter(|n| n != "build")
            .collect();
        assert_eq!(unknown, NONE, "{what}");
    }
}

#[test]
fn a_matrix_is_required_by_its_alias_or_its_job() {
    let yaml = config(
        &["build", "test", "deploy"],
        "  release:\n    jobs:\n      - build:\n          matrix:\n            alias: all-builds\n            parameters:\n              os: [linux, mac]\n      - test:\n          matrix:\n            parameters:\n              os: [linux, mac]\n      - deploy:\n          requires: [all-builds, test]\n",
    );
    assert_eq!(messages(&yaml, "PC004"), NONE);
    assert_eq!(needs(&yaml, "deploy"), ["build", "test"]);
}

#[test]
fn requires_with_a_status_is_read() {
    let yaml = config(
        &["build", "notify"],
        "  release:\n    jobs:\n      - build\n      - notify:\n          requires:\n            - build: [failed, canceled]\n",
    );
    assert_eq!(needs(&yaml, "notify"), ["build"]);
    let missing = yaml.replace("- build: [failed", "- ghost: [failed");
    assert_eq!(
        messages(&missing, "PC004"),
        ["Job 'notify' depends on non-existent job 'ghost'"]
    );
}

#[test]
fn approvals_that_wait_for_each_other_end() {
    let yaml = config(
        &["deploy"],
        "  release:\n    jobs:\n      - first:\n          type: approval\n          requires: [second]\n      - second:\n          type: approval\n          requires: [first]\n      - deploy:\n          requires: [first]\n",
    );
    assert_eq!(
        messages(&yaml, "PC005"),
        ["Circular dependency detected: first -> second -> first"]
    );
    assert_eq!(needs(&yaml, "deploy"), NONE);
}

#[test]
fn reordering_declarations_changes_nothing() {
    let one = config(
        &["a", "b", "c"],
        "  first:\n    jobs:\n      - a\n      - b:\n          requires: [a, ghost]\n  second:\n    jobs:\n      - c:\n          requires: [b]\n      - b:\n          requires: [c]\n",
    );
    let other = config(
        &["c", "b", "a"],
        "  second:\n    jobs:\n      - b:\n          requires: [c]\n      - c:\n          requires: [b]\n  first:\n    jobs:\n      - b:\n          requires: [ghost, a]\n      - a\n",
    );
    for code in ["PC004", "PC005"] {
        assert_eq!(messages(&one, code), messages(&other, code));
        assert_eq!(messages(&one, code).len(), 1, "{code}");
    }
}
