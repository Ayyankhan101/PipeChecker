//! Extended parser tests for GitLab CI — edge cases

use pipechecker::parsers::{detect_provider, parse};

#[test]
fn test_image_object_with_entrypoint() {
    let yaml = r#"
image:
  name: node:20
  entrypoint: ["/bin/bash"]

build:
  stage: build
  script:
    - npm test
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    assert_eq!(
        pipeline.jobs[0].container_image,
        Some("node:20".to_string())
    );
}

#[test]
fn test_services_full_object_with_alias() {
    let yaml = r#"
image: node:20

build:
  stage: build
  services:
    - name: postgres:15
      alias: db
      entrypoint: ["docker-entrypoint.sh"]
  script:
    - npm test
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    let job = &pipeline.jobs[0];
    assert_eq!(job.service_images, vec!["postgres:15"]);
}

#[test]
fn test_trigger_project_branch_syntax() {
    let yaml = r#"
image: node:20

stages:
  - build

build:
  stage: build
  script:
    - npm test
  trigger:
    project: group/other-project
    branch: main
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    // The parsing should succeed; trigger details are ignored for now.
    assert!(!pipeline.jobs.is_empty());
}

#[test]
fn test_before_script_after_script_array() {
    let yaml = r#"
image: node:20

before_script:
  - apt-get update
  - apt-get install -y build-essential

build:
  stage: build
  script:
    - npm test
  after_script:
    - echo done
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    // Parser currently does not convert before_script/after_script into steps, but they should not crash.
    assert!(!pipeline.jobs.is_empty());
}

#[test]
fn test_needs_and_dependencies_both() {
    let yaml = r#"
image: node:20

stages:
  - build

build:
  stage: build
  needs: [test]
  dependencies: [test]
  script:
    - npm test
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    let job = &pipeline.jobs[0];
    assert!(job.depends_on.contains(&"test".to_string()));
}

#[test]
fn test_invalid_reserved_key_as_job() {
    // Top-level 'stages' is reserved; should not be parsed as a job
    let yaml = r#"
stages:
  - build
  - test

build:
  stage: build
  script:
    - echo build
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    // 'stages' should not be a job; only 'build' should be job
    assert_eq!(pipeline.jobs.len(), 1);
    assert_eq!(pipeline.jobs[0].id, "build");
}

#[test]
fn test_job_with_variables_and_script() {
    let yaml = r#"
image: node:20

variables:
  NODE_OPTIONS: --max-old-space-size=4096

build:
  stage: build
  variables:
    DEBUG: true
  script:
    - npm test
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    assert_eq!(pipeline.jobs.len(), 1);
    // global env should include NODE_OPTIONS
    assert!(pipeline.env.iter().any(|e| e.key == "NODE_OPTIONS"));
    // job env includes DEBUG
    let job = &pipeline.jobs[0];
    assert!(job.env.iter().any(|e| e.key == "DEBUG"));
}

#[test]
fn test_gitlab_trigger_with_strategy() {
    let yaml = r#"
image: node:20

stages:
  - build

build:
  stage: build
  script:
    - npm test
  trigger:
    project: group/other
    branch: main
    strategy: depend
"#;
    let provider = detect_provider(yaml).unwrap();
    let pipeline = parse(yaml, provider).unwrap();
    // Parsing should succeed; trigger details not modeled yet
    assert!(!pipeline.jobs.is_empty());
}

// ---------------------------------------------------------------------------
// `extends`, merged the way GitLab documents it
// ---------------------------------------------------------------------------

fn gitlab_job(yaml: &str, id: &str) -> pipechecker::models::Job {
    let pipeline = pipechecker::parsers::gitlab::parse(yaml).unwrap();
    pipeline.jobs.into_iter().find(|j| j.id == id).unwrap()
}

fn runs(job: &pipechecker::models::Job) -> Vec<&str> {
    job.steps.iter().filter_map(|s| s.run.as_deref()).collect()
}

fn env_of(job: &pipechecker::models::Job) -> Vec<(&str, &str)> {
    let mut env: Vec<_> = job
        .env
        .iter()
        .map(|e| (e.key.as_str(), e.value.as_str()))
        .collect();
    env.sort_unstable();
    env
}

fn gitlab_codes(yaml: &str) -> Vec<&'static str> {
    pipechecker::audit_content(yaml, pipechecker::AuditOptions::default())
        .unwrap()
        .issues
        .iter()
        .filter_map(|i| i.rule_code)
        .collect()
}

#[test]
fn the_last_parent_wins() {
    let yaml = |parents: &str| {
        format!(
            ".long:\n  timeout: 90 minutes\n.short:\n  timeout: 10 minutes\nbuild:\n  extends: [{parents}]\n  script: make\n"
        )
    };
    let minutes = |parents: &str| gitlab_job(&yaml(parents), "build").timeout_minutes;
    assert_eq!(minutes(".long, .short"), Some(10));
    assert_eq!(minutes(".short, .long"), Some(90));
}

#[test]
fn nested_mappings_merge_and_lists_are_replaced() {
    let yaml = r#".one:
  variables:
    A: one
    B: one
  script: [echo one, echo one again]
.two:
  variables:
    B: two
    C: two
  script: [echo two]
build:
  extends: [.one, .two]
  variables:
    C: child
  script: [echo child]
inherits:
  extends: [.one, .two]
"#;
    let build = gitlab_job(yaml, "build");
    assert_eq!(env_of(&build), [("A", "one"), ("B", "two"), ("C", "child")]);
    assert_eq!(runs(&build), ["echo child"]);
    assert_eq!(runs(&gitlab_job(yaml, "inherits")), ["echo two"]);
}

#[test]
fn the_child_wins_and_null_removes() {
    let yaml = r#".base:
  image: node:24
  script: echo base
  variables:
    KEEP: base
no-image:
  extends: .base
  image: null
no-script:
  extends: .base
  script: null
empty-variables:
  extends: .base
  variables: {}
other-image:
  extends: .base
  image: node:26
"#;
    assert_eq!(gitlab_job(yaml, "no-image").container_image, None);
    assert_eq!(runs(&gitlab_job(yaml, "no-image")), ["echo base"]);
    assert!(gitlab_job(yaml, "no-script").steps.is_empty());
    assert_eq!(
        env_of(&gitlab_job(yaml, "empty-variables")),
        [("KEEP", "base")]
    );
    let other = gitlab_job(yaml, "other-image");
    assert_eq!(other.container_image.as_deref(), Some("node:26"));
}

#[test]
fn a_parent_that_extends_is_followed() {
    let yaml = r#"stages: [build]
build:
  extends: .mid
  stage: build
.mid:
  extends: .root
  variables:
    LEVEL: mid
.root:
  image: node:24
  script: make
  variables:
    LEVEL: root
    ROOT: "yes"
"#;
    let build = gitlab_job(yaml, "build");
    assert_eq!(runs(&build), ["make"]);
    assert_eq!(build.container_image.as_deref(), Some("node:24"));
    assert_eq!(env_of(&build), [("LEVEL", "mid"), ("ROOT", "yes")]);
    assert!(!gitlab_codes(yaml).contains(&"PC003"));
}

#[test]
fn extends_that_loops_ends() {
    let yaml = r#".a:
  extends: .b
  image: node:24
.b:
  extends: .a
  script: make
build:
  extends: .a
  timeout: 10 minutes
self:
  extends: self
  script: echo self
"#;
    let build = gitlab_job(yaml, "build");
    assert_eq!(build.timeout_minutes, Some(10));
    assert_eq!(runs(&build), ["make"]);
    assert_eq!(runs(&gitlab_job(yaml, "self")), ["echo self"]);
}

/// `.t0` to `.t<last>`, each extending the one before, and a job extending the last.
fn chain(last: usize, reversed: bool) -> String {
    let mut entries: Vec<String> = (1..=last)
        .map(|n| format!(".t{n}:\n  extends: .t{}\n", n - 1))
        .collect();
    entries.insert(0, ".t0:\n  script: make\n".to_string());
    entries.push(format!("build:\n  extends: .t{last}\n"));
    if reversed {
        entries.reverse();
    }
    entries.concat()
}

#[test]
fn eleven_levels_are_followed_in_any_order_and_a_very_long_chain_ends() {
    for reversed in [false, true] {
        // eleven templates above the job: GitLab's limit
        assert_eq!(
            runs(&gitlab_job(&chain(10, reversed), "build")),
            ["make"],
            "reversed: {reversed}"
        );
        assert!(gitlab_job(&chain(11, reversed), "build").steps.is_empty());
        gitlab_job(&chain(5000, reversed), "build");
    }
}

#[test]
fn templates_that_share_parents_are_resolved_once() {
    // Followed path by path this is 8^10 merges, and the test would not finish.
    let mut yaml = String::new();
    for level in 0..10 {
        for n in 0..8 {
            yaml.push_str(&format!(".l{level}n{n}:\n  image: node:24\n"));
            if level > 0 {
                let parents: Vec<String> = (0..8).map(|p| format!(".l{}n{p}", level - 1)).collect();
                yaml.push_str(&format!("  extends: [{}]\n", parents.join(", ")));
            } else {
                yaml.push_str(&format!("  script: echo {n}\n"));
            }
        }
    }
    yaml.push_str("build:\n  extends: [.l9n0, .l9n7]\n");
    assert_eq!(runs(&gitlab_job(&yaml, "build")), ["echo 7"]);
}
