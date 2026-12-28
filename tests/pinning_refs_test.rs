//! PC031 (an action follows a branch) and PC032 (an action is not pinned to a full commit), next to PC009.

use pipechecker::{audit_content, AuditOptions, Config, Issue, Severity};

/// Lines: 6 `checkout@v4` (a tag), 7 `@MAIN`, 8 quoted `@main`, 9 a full commit, 10 a short hash, 11 a local action,
/// 12 a Docker image, 14 a reusable workflow on `@main`.
const WF: &str = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - uses: owner/tool@MAIN\n      - uses: \"owner/other@main\"\n      - uses: owner/pinned@0123456789abcdef0123456789abcdef01234567\n      - uses: owner/short@a1b2c3d\n      - uses: ./local\n      - uses: docker://alpine:3.20\n  call:\n    uses: owner/repo/.github/workflows/x.yml@main\n";

const PIN_CODES: [&str; 3] = ["PC009", "PC031", "PC032"];

/// The findings of one workflow, after the config's levels are applied the way the command line applies them
/// (the default config when none is given, so rules that are off by default are dropped).
fn issues(yaml: &str, config: Option<&str>, options: AuditOptions) -> Vec<Issue> {
    let mut result = audit_content(yaml, options).unwrap();
    let config: Config = match config {
        Some(text) => serde_yaml::from_str(text).unwrap(),
        None => Config::default(),
    };
    config.apply_levels(&mut result.issues);
    result.issues
}

/// `(rule code, line)` of every PC009, PC031 and PC032 finding, sorted by line, then code.
fn codes(yaml: &str, config: Option<&str>) -> Vec<(String, usize)> {
    let options = AuditOptions {
        check_docker_images: true,
        ..AuditOptions::default()
    };
    let mut found: Vec<(String, usize)> = issues(yaml, config, options)
        .iter()
        .filter_map(|i| {
            let code = i.rule_code.filter(|c| PIN_CODES.contains(c))?;
            Some((code.to_string(), i.location.as_ref()?.line))
        })
        .collect();
    found.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    found
}

#[test]
fn a_branch_ref_is_flagged_once_on_its_own_line() {
    let found = codes(WF, None);
    assert_eq!(
        found,
        [
            ("PC031".into(), 7),
            ("PC031".into(), 8),
            ("PC031".into(), 14)
        ]
    );
}

#[test]
fn pc031_is_info_so_strict_runs_do_not_fail() {
    let options = AuditOptions {
        check_docker_images: true,
        ..AuditOptions::default()
    };
    let found: Vec<Issue> = issues(WF, None, options)
        .into_iter()
        .filter(|i| i.rule_code == Some("PC031"))
        .collect();
    assert_eq!(found.len(), 3, "{found:?}");
    for issue in &found {
        assert_eq!(issue.severity, Severity::Info, "{issue:?}");
    }
    let message = &found[0].message;
    assert_eq!(
        message,
        "Job 'build' uses an action that follows a branch: owner/tool@MAIN"
    );
    // `PC031: warning` raises it, for a team that wants a failing check
    let raised: Vec<Issue> = issues(WF, Some("rules:\n  PC031: warning\n"), options)
        .into_iter()
        .filter(|i| i.rule_code == Some("PC031"))
        .collect();
    assert_eq!(raised.len(), 3, "{raised:?}");
    assert!(raised.iter().all(|i| i.severity == Severity::Warning));
}

#[test]
fn pc032_is_off_until_asked_and_never_doubles_pc031() {
    assert!(
        !codes(WF, None).iter().any(|f| f.0 == "PC032"),
        "PC032 is off by default"
    );
    let found = codes(WF, Some("rules:\n  PC032: info\n"));
    let pc032: Vec<usize> = found
        .iter()
        .filter(|f| f.0 == "PC032")
        .map(|f| f.1)
        .collect();
    assert_eq!(pc032, [6, 10]);
    assert_eq!(found.iter().filter(|f| f.0 == "PC031").count(), 3);
}

#[test]
fn pc032_names_the_tag_and_the_fix() {
    let options = AuditOptions {
        check_docker_images: true,
        ..AuditOptions::default()
    };
    let found = issues(WF, Some("rules:\n  PC032: info\n"), options);
    let first = found
        .iter()
        .find(|i| i.rule_code == Some("PC032"))
        .expect("a PC032 finding");
    assert_eq!(first.severity, Severity::Info);
    assert_eq!(
        first.message,
        "Job 'build' uses an action that is not pinned to a full commit: actions/checkout@v4"
    );
    let suggestion = first.suggestion.as_deref().unwrap();
    assert!(
        suggestion.contains("uses: actions/checkout@<40-character commit> # v4"),
        "{suggestion}"
    );
}

/// A tag, a branch and a short commit cannot be told apart from the text of the ref, so the advice names all of them.
#[test]
fn pc032_advice_is_the_same_for_a_tag_a_short_commit_and_a_branch() {
    let wf = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: owner/one@v4\n      - uses: owner/two@a1b2c3d\n      - uses: owner/three@release/v1\n";
    let options = AuditOptions::default();
    let found: Vec<Issue> = issues(wf, Some("rules:\n  PC032: info\n"), options)
        .into_iter()
        .filter(|i| i.rule_code == Some("PC032"))
        .collect();
    let advice: Vec<(&str, &str)> = found
        .iter()
        .map(|i| (i.message.as_str(), i.suggestion.as_deref().unwrap()))
        .collect();
    let expected = |name: &str, git_ref: &str| {
        (
            format!("Job 'a' uses an action that is not pinned to a full commit: {name}@{git_ref}"),
            format!("A tag or a branch can be moved to different code, and a short commit is not a fixed pin. Pin the full commit SHA and keep the ref in a comment, for example: uses: {name}@<40-character commit> # {git_ref}"),
        )
    };
    let expected = [
        expected("owner/one", "v4"),
        expected("owner/two", "a1b2c3d"),
        expected("owner/three", "release/v1"),
    ];
    assert_eq!(advice.len(), 3, "{advice:?}");
    for (got, want) in advice.iter().zip(&expected) {
        assert_eq!(got.0, want.0);
        assert_eq!(got.1, want.1);
    }
}

/// The starter files `--init` writes for GitHub Actions. The two other templates are GitLab and CircleCI.
const GITHUB_STARTERS: [&str; 6] = ["node", "rust", "docker", "python", "go", "java"];

fn template(name: &str) -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("templates")
        .join(format!("{name}.yml"));
    std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .replace("\r\n", "\n")
}

#[test]
fn no_starter_follows_a_branch_pc031_names_or_a_release_branch() {
    for name in GITHUB_STARTERS {
        let text = template(name);
        let result = audit_content(&text, AuditOptions::default()).unwrap();
        let moving: Vec<&str> = result
            .issues
            .iter()
            .filter(|i| i.rule_code == Some("PC031"))
            .map(|i| i.message.as_str())
            .collect();
        assert!(moving.is_empty(), "{name}.yml: {moving:?}");
    }
    // no starter, for any provider, tells a user to follow a `release/...` branch: it is not a pin
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("templates");
    for entry in std::fs::read_dir(&folder).unwrap() {
        let path = entry.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("@release/"),
            "{} names a release branch",
            path.display()
        );
    }
}

/// PC031 only knows the branches in `MOVING_REFS`, so `@v1.14.3` or `@release/v1` would pass the test above. With PC032
/// on, the publish action of the Python starter must not be reported at all: it is pinned to a full commit.
#[test]
fn the_python_starter_pins_its_publish_action_to_a_full_commit() {
    let text = template("python");
    assert!(text.contains("pypa/gh-action-pypi-publish@"), "{text}");
    let found = issues(
        &text,
        Some("rules:\n  PC032: info\n"),
        AuditOptions::default(),
    );
    let loose: Vec<&str> = found
        .iter()
        .filter(|i| i.message.contains("pypa/gh-action-pypi-publish"))
        .map(|i| i.message.as_str())
        .collect();
    assert!(loose.is_empty(), "{loose:?}");
    // the same audit does see a loose ref, so the check above is not blind
    let loose_text = text.replace(
        "gh-action-pypi-publish@7245906fb61fa33a13554f9d5fb856fe61758086",
        "gh-action-pypi-publish@v1.14.3",
    );
    let found = issues(
        &loose_text,
        Some("rules:\n  PC032: info\n"),
        AuditOptions::default(),
    );
    assert!(
        found.iter().any(|i| i.rule_code == Some("PC032")
            && i.message.contains("gh-action-pypi-publish@v1.14.3")),
        "{found:?}"
    );
}

#[test]
fn the_same_action_twice_gets_two_different_lines() {
    let wf = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: owner/tool@main\n      - run: echo hi\n      - uses: owner/tool@main\n";
    assert_eq!(codes(wf, None), [("PC031".into(), 6), ("PC031".into(), 8)]);
}

#[test]
fn a_step_with_a_name_first_is_found_on_its_uses_line() {
    let wf = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - name: Build\n        uses: owner/tool@main\n";
    assert_eq!(codes(wf, None), [("PC031".into(), 7)]);
}

#[test]
fn a_longer_ref_with_the_same_start_does_not_take_the_line() {
    let wf = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: owner/tool@main-x\n      - uses: owner/tool@main\n";
    assert_eq!(
        codes(wf, Some("rules:\n  PC032: info\n")),
        [("PC032".into(), 6), ("PC031".into(), 7)]
    );
}

#[test]
fn no_pinning_switches_the_new_rules_off() {
    let on = AuditOptions {
        check_docker_images: true,
        ..AuditOptions::default()
    };
    let both = Some("rules:\n  PC032: info\n");
    let seen = |options: AuditOptions| -> Vec<&'static str> {
        issues(WF, both, options)
            .iter()
            .filter_map(|i| i.rule_code)
            .filter(|c| PIN_CODES.contains(c))
            .collect()
    };
    let with_pinning = seen(on);
    assert!(with_pinning.contains(&"PC031"), "{with_pinning:?}");
    assert!(with_pinning.contains(&"PC032"), "{with_pinning:?}");

    // `--no-pinning`
    let off = AuditOptions {
        check_docker_images: false,
        ..on
    };
    assert_eq!(seen(off), Vec::<&str>::new());

    // `docker_latest_tag: false` in the config
    let mut rules = Config::default().rules;
    rules.docker_latest_tag = false;
    let off = AuditOptions {
        rules: Some(rules),
        ..on
    };
    assert_eq!(seen(off), Vec::<&str>::new());
}

#[test]
fn an_action_without_any_version_is_still_pc009_only() {
    let wf = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/setup-node\n";
    let found = codes(wf, Some("rules:\n  PC032: info\n"));
    assert_eq!(
        found.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
        ["PC009"]
    );
}

#[test]
fn refs_that_cannot_be_judged_are_left_alone() {
    // an expression, an empty ref, and a full commit written in capitals
    let wf = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: owner/tool@${{ matrix.ref }}\n      - uses: owner/empty@\n      - uses: owner/up@0123456789ABCDEF0123456789ABCDEF01234567\n";
    assert_eq!(codes(wf, Some("rules:\n  PC032: info\n")), []);
}

#[test]
fn a_job_named_like_a_trigger_gets_its_own_lines() {
    // `release:` under `on:` comes first in the file; the job is further down
    let wf = "on:\n  release:\n    types: [published]\njobs:\n  release:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: owner/tool@main\n      - run: echo hi\n      - uses: owner/tool@main\n";
    assert_eq!(codes(wf, None), [("PC031".into(), 8), ("PC031".into(), 10)]);
}

#[test]
fn a_job_named_like_an_outputs_key_gets_its_own_lines() {
    // line 6 is `backend:` under the first job's `outputs:`; the job called `backend` starts on line 9
    let wf = "on: push\njobs:\n  changes:\n    runs-on: ubuntu-latest\n    outputs:\n      backend: ${{ steps.filter.outputs.backend }}\n    steps:\n      - run: echo hi\n  backend:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: owner/tool@main\n";
    assert_eq!(codes(wf, None), [("PC031".into(), 12)]);
}

#[test]
fn a_dispatch_input_named_like_a_job_does_not_take_its_findings() {
    let wf = "on:\n  workflow_dispatch:\n    inputs:\n      deploy:\n        description: x\njobs:\n  deploy:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: owner/tool@main\n";
    assert_eq!(codes(wf, None), [("PC031".into(), 10)]);
}
