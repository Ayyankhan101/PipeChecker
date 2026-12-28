const DOCS: &[&str] = &[
    "README.md",
    "docs/START_HERE.md",
    ".github/actions/pipecheck/README.md",
    ".github/workflows/action-smoke.yml",
];

#[test]
fn install_instructions_name_this_version_and_no_branch() {
    let tag = format!("v{}", env!("CARGO_PKG_VERSION"));
    for doc in DOCS {
        let text = std::fs::read_to_string(doc).unwrap();
        assert!(
            !text.contains("pipecheck@main"),
            "{doc} tells users to follow a branch"
        );
        for (i, _) in text.match_indices("pipecheck@") {
            let rest = &text[i + "pipecheck@".len()..];
            assert!(
                rest.starts_with(&tag),
                "{doc}: Action pinned to something other than {tag}"
            );
        }
    }
    let readme = std::fs::read_to_string("README.md").unwrap();
    assert!(
        readme.contains(&format!("rev: {tag}")),
        "README pre-commit snippet is not at {tag}"
    );
    let smoke = std::fs::read_to_string(".github/workflows/action-smoke.yml").unwrap();
    assert!(
        smoke.contains(&format!("= \"{tag}\"")),
        "action-smoke.yml expects another version"
    );
    // the same release is named a third time, without the `v`, in the --version check
    assert!(
        smoke.contains(&format!("\"pipechecker {}\"", env!("CARGO_PKG_VERSION"))),
        "action-smoke.yml expects another --version output"
    );
}

#[test]
fn the_pre_commit_entry_matches_the_files_pipechecker_reads() {
    let hooks = std::fs::read_to_string(".pre-commit-hooks.yaml").unwrap();
    let files = hooks
        .lines()
        .find_map(|l| l.trim().strip_prefix("files: "))
        .unwrap()
        .trim_matches('\'');
    let re = regex::Regex::new(files).unwrap();
    for hit in [
        ".github/workflows/ci.yml",
        ".github/workflows/release.yaml",
        ".gitlab-ci.yml",
        ".circleci/config.yml",
    ] {
        assert!(re.is_match(hit), "{hit}");
    }
    for miss in ["docs/ci.yml", ".github/dependabot.yml", "src/main.rs"] {
        assert!(!re.is_match(miss), "{miss}");
    }
}
