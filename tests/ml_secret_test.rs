//! PC006 with the learned secret detector: what it adds, what it stops flagging, and the on/off switch.

use pipechecker::auditors::secrets::clearly_not_secret;
use pipechecker::{audit_content, AuditOptions, Rules};

const WORKFLOW_TEMPLATE: &str = r#"
on: push
permissions: read-all
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 20
    env:
      GITHUB_TOKEN: ${{ github.token }}
      GITLEAKS_SHA256: 551f0d4c1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5
      NODE_VERSION: "20.11.1"
    steps:
      - uses: actions/checkout@v4
      - uses: docker/login-action@v3
        with:
          username: ci-bot
          password: K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge
      - run: echo hi
        env:
          STRIPE_KEY: __STRIPE__
"#;

/// The fake key is assembled at run time so that no secret-shaped text sits in the source file.
fn workflow() -> String {
    let fake_key = ["sk", "live", "Zk3pQ8rT5vWn2YxB7mC4dF6h"].join("_");
    WORKFLOW_TEMPLATE.replace("__STRIPE__", &fake_key)
}

fn all_issues(ml: bool) -> Vec<pipechecker::models::Issue> {
    let options = AuditOptions {
        check_docker_images: false,
        rules: Some(Rules {
            ml_secret_detection: ml,
            ..Rules::default()
        }),
        ..AuditOptions::default()
    };
    audit_content(&workflow(), options).unwrap().issues
}

fn pc006_messages(ml: bool) -> Vec<String> {
    all_issues(ml)
        .into_iter()
        .filter(|i| i.rule_code == Some("PC006"))
        .map(|i| i.message)
        .collect()
}

#[test]
fn the_score_is_a_field_when_the_model_decided_and_absent_otherwise() {
    let with_model = all_issues(true);
    let pc006: Vec<_> = with_model
        .iter()
        .filter(|i| i.rule_code == Some("PC006"))
        .collect();
    assert!(!pc006.is_empty());
    for i in &pc006 {
        let score = i
            .ml_score
            .expect("a model-decided PC006 finding carries its score");
        assert!((0.0..=1.0).contains(&score), "{score}");
        // the field and the text in the message are the same number
        assert!(
            i.message
                .contains(&format!("(learned detector score {score:.2})")),
            "{}",
            i.message
        );
    }
    // exact, rule-based findings have no score, with the model on or off
    assert!(with_model
        .iter()
        .filter(|i| i.rule_code != Some("PC006"))
        .all(|i| i.ml_score.is_none()));
    // with the detector off the old heuristic decides, and there is no score to show
    assert!(all_issues(false).iter().all(|i| i.ml_score.is_none()));
}

#[test]
fn learned_detector_flags_real_looking_credentials_including_action_inputs() {
    let msgs = pc006_messages(true).join("\n");
    assert!(msgs.contains("STRIPE_KEY"), "{msgs}");
    assert!(msgs.contains("step input 'password'"), "{msgs}");
    assert!(msgs.contains("learned detector score"), "{msgs}");
}

#[test]
fn learned_detector_does_not_flag_references_hashes_or_versions() {
    let msgs = pc006_messages(true).join("\n");
    for name in [
        "GITHUB_TOKEN",
        "GITLEAKS_SHA256",
        "NODE_VERSION",
        "username",
    ] {
        assert!(
            !msgs.contains(name),
            "{name} should not be flagged:\n{msgs}"
        );
    }
}

#[test]
fn switching_it_off_restores_the_original_heuristic() {
    let msgs = pc006_messages(false).join("\n");
    // the old heuristic flags a `${{ github.token }}` reference and a hash, and never looks at `with:` inputs
    assert!(msgs.contains("GITHUB_TOKEN"), "{msgs}");
    assert!(msgs.contains("GITLEAKS_SHA256"), "{msgs}");
    assert!(!msgs.contains("step input"), "{msgs}");
    assert!(!msgs.contains("learned detector"), "{msgs}");
}

#[test]
fn exact_prefilter_rules() {
    for (key, value) in [
        ("TOKEN", ""),
        ("TOKEN", "${{ secrets.X }}"),
        ("TOKEN", "${{ github.token }}"),
        // an SSH key fingerprint, written as colon-separated hex (found on a real CircleCI file)
        (
            "submodule-fingerprint",
            "89:9b:ce:5b:89:61:a8:4e:be:36:a8:45:63:f5:8f:2d",
        ),
        ("API_KEY", "true"),
        ("PASSWORD", "12345"),
        ("TAG", "v1.2.3-rc1"),
        ("KEY", "./keys/ci.pem"),
        ("GIT_COMMIT", "3f2a9c1d4e5b6a7f8091a2b3c4d5e6f708192a3b"),
        ("RELEASE_SHA256", &"ab".repeat(32)),
        // a key fingerprint names a key; it does not open anything (found on a real GitLab file)
        ("fingerprint", "37D2C98789D8311948394E3E41E7044E1DBA2E89"),
        (
            "GPG_FINGERPRINT",
            "37d2c98789d8311948394e3e41e7044e1dba2e89",
        ),
        ("CFLAGS", "-Dfoo=bar -O2"),
        ("MAVEN_OPTS", "-Xmx2g -XX:+UseG1GC"),
        ("filters", "src:\n  - 'apps/**'"),
        ("REGEX", "^Microsoft.Terminal.*\\.msixbundle$ x"),
    ] {
        assert!(clearly_not_secret(key, value), "{key}={value}");
    }
    // a hex string under a credential-sounding key could be a real key, so it is left to the detector
    assert!(!clearly_not_secret(
        "API_KEY",
        "3f2a9c1d4e5b6a7f8091a2b3c4d5e6f708192a3b"
    ));
    assert!(!clearly_not_secret("PASSWORD", "hunter2!"));
    // credentials that legitimately contain spaces or a dash prefix are not skipped
    // built at run time so that no key header sits in the source file
    let pem_header = ["-----", "BEGIN", " RSA PRIVATE KEY", "-----\nMIIEow"].concat();
    assert!(!clearly_not_secret("KEY", &pem_header));
    assert!(!clearly_not_secret("AUTH", "Bearer abc123def456ghi789"));
}

/// The model was trained on GitHub Actions workflows. These files hold the same kinds of made-up values in GitLab CI
/// `variables:` and CircleCI `environment:`, and the learned detector must reach them and score them (see
/// ml/secrets/crossprovider.py for the measurement on real files).
fn pc006_on(path: &str) -> Vec<pipechecker::models::Issue> {
    let content = std::fs::read_to_string(path).unwrap();
    audit_content(&content, AuditOptions::default())
        .unwrap()
        .issues
        .into_iter()
        .filter(|i| i.rule_code == Some("PC006"))
        .collect()
}

#[test]
fn the_learned_detector_runs_on_gitlab_ci_variables() {
    let issues = pc006_on("tests/fixtures/gitlab/secrets.yml");
    let keys: Vec<&str> = issues.iter().map(|i| i.message.as_str()).collect();
    assert!(
        keys.iter().any(|m| m.contains("DEPLOY_PASSWORD")),
        "{keys:?}"
    );
    assert!(keys.iter().any(|m| m.contains("DATABASE_URL")), "{keys:?}");
    assert!(
        !keys
            .iter()
            .any(|m| m.contains("NODE_VERSION") || m.contains("BUILD_NAME")),
        "{keys:?}"
    );
    assert!(
        issues.iter().all(|i| i.ml_score.is_some_and(|s| s >= 0.2)),
        "{issues:?}"
    );
}

#[test]
fn the_learned_detector_runs_on_circleci_environment() {
    let issues = pc006_on("tests/fixtures/circleci/secrets.yml");
    let keys: Vec<&str> = issues.iter().map(|i| i.message.as_str()).collect();
    assert!(
        keys.iter().any(|m| m.contains("DEPLOY_PASSWORD")),
        "{keys:?}"
    );
    assert!(
        !keys
            .iter()
            .any(|m| m.contains("NODE_VERSION") || m.contains("BUILD_NAME")),
        "{keys:?}"
    );
    assert!(issues.iter().all(|i| i.ml_score.is_some()), "{issues:?}");
}
