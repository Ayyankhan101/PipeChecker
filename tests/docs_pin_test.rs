use pipechecker::{discover_workflows, DiscoveryOptions};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

const ROOT: &str = env!("CARGO_MANIFEST_DIR");

/// Everything that tells people (or a smoke test) which release of the Action to use.
const DOCS: &[&str] = &[
    "README.md",
    "docs/START_HERE.md",
    ".github/actions/pipecheck/README.md",
    ".github/workflows/action-smoke.yml",
];

/// The documents people read. `ci.yml` and `macos.yml` name an older release on purpose and are not here.
const READ_BY_PEOPLE: &[&str] = &[
    "README.md",
    "docs/START_HERE.md",
    ".github/actions/pipecheck/README.md",
];

fn read(path: &str) -> String {
    fs::read_to_string(Path::new(ROOT).join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// Why `text` does not pin the Action to `tag`, or `None` when it does. The text must pin it at least once, and every
/// `pipecheck@` must be followed by exactly the tag: not a branch, not another release, not `v0.7.50` or `v0.7.5-rc1`.
fn pin_problem(doc: &str, text: &str, tag: &str) -> Option<String> {
    const PIN: &str = "pipecheck@";
    if !text.contains(PIN) {
        return Some(format!("{doc} never pins the Action (no `{PIN}{tag}`)"));
    }
    for (i, _) in text.match_indices(PIN) {
        let rest = &text[i + PIN.len()..];
        let Some(after) = rest.strip_prefix(tag) else {
            let used: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
            return Some(format!("{doc}: Action pinned to `{used}`, not to {tag}"));
        };
        if after.starts_with(|c: char| c.is_ascii_digit() || c == '.' || c == '-') {
            let used: String = rest.chars().take_while(|c| !c.is_whitespace()).collect();
            return Some(format!(
                "{doc}: Action pinned to `{used}`, which is not exactly {tag}"
            ));
        }
    }
    None
}

/// Why a release number in `text` (after `version:`, or as a backticked `@v1.2.3`) is not `tag`, or `None`.
fn version_problem(doc: &str, text: &str, tag: &str) -> Option<String> {
    let mentions = regex::Regex::new(r"version:\s*(v\d+\.\d+\.\d+)|`@(v\d+\.\d+\.\d+)`").unwrap();
    for caps in mentions.captures_iter(text) {
        let named = caps.get(1).or_else(|| caps.get(2)).unwrap().as_str();
        if named != tag {
            return Some(format!(
                "{doc} names release {named} ({}), not {tag}",
                caps.get(0).unwrap().as_str()
            ));
        }
    }
    None
}

#[test]
fn install_instructions_name_this_version_and_no_branch() {
    let tag = format!("v{}", env!("CARGO_PKG_VERSION"));
    for doc in DOCS {
        if let Some(problem) = pin_problem(doc, &read(doc), &tag) {
            panic!("{problem}");
        }
    }
    for doc in READ_BY_PEOPLE {
        if let Some(problem) = version_problem(doc, &read(doc), &tag) {
            panic!("{problem}");
        }
    }
    let readme = read("README.md");
    assert!(
        readme.contains(&format!("rev: {tag}")),
        "README pre-commit snippet is not at {tag}"
    );
    let smoke = read(".github/workflows/action-smoke.yml");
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
fn the_pin_check_catches_a_missing_loose_or_wrong_pin() {
    let tag = "v0.7.5";
    let good = "uses: A/B/.github/actions/pipecheck@v0.7.5\nuses: A/B/.github/actions/pipecheck@v0.7.5 # x\n";
    assert_eq!(pin_problem("t", good, tag), None);
    assert_eq!(pin_problem("t", "pipecheck@v0.7.5", tag), None);
    for bad in [
        "no action in this text",
        "uses: x/pipecheck@main",
        "uses: x/pipecheck@v0.7.4",
        "uses: x/pipecheck@v0.7.50",
        "uses: x/pipecheck@v0.7.5-rc1",
        "uses: x/pipecheck@v0.7.5.1",
        "uses: x/pipecheck@v0.7.5\nuses: x/pipecheck@main",
    ] {
        assert!(pin_problem("t", bad, tag).is_some(), "accepted: {bad}");
    }

    let good = "with: { strict: \"true\", version: v0.7.5 } and `@v0.7.5`";
    assert_eq!(version_problem("t", good, tag), None);
    assert_eq!(version_problem("t", "no release named", tag), None);
    for bad in [
        "version: v0.7.4",
        "with: { version: v0.7.50 }",
        "use `@v0.6.9` instead",
        "`@v0.7.5` and `@v0.7.4`",
    ] {
        assert!(version_problem("t", bad, tag).is_some(), "accepted: {bad}");
    }
}

/// The command that finds a release's commit names this release in both documents that show it. It is `git rev-list`
/// and not `git rev-parse v0.7.5^{commit}`, which cmd.exe and zsh with EXTENDED_GLOB do not read as written.
#[test]
fn the_command_that_finds_the_release_commit_names_this_release() {
    let tag = format!("v{}", env!("CARGO_PKG_VERSION"));
    let command = regex::Regex::new(r"git rev-list -n 1 (v\d+\.\d+\.\d+)").unwrap();
    for doc in ["README.md", ".github/actions/pipecheck/README.md"] {
        let text = read(doc);
        assert!(!text.contains("^{commit}"), "{doc} uses `^{{commit}}`");
        let named: Vec<&str> = command
            .captures_iter(&text)
            .map(|c| c.get(1).unwrap().as_str())
            .collect();
        assert!(!named.is_empty(), "{doc} has no `git rev-list -n 1 {tag}`");
        assert!(
            named.iter().all(|n| *n == tag),
            "{doc}: `git rev-list -n 1` names {named:?}, not {tag}"
        );
    }
}

/// The places that show a library user the `pipechecker = { version = "X", default-features = false }` line.
const LIBRARY_DOCS: &[&str] = &["README.md", "docs/PACKAGE_README.md", "src/lib.rs"];

/// Why the `pipechecker = { version = "X" ... }` lines of `text` are not all at `version`, or `None` when they are.
/// The text must hold at least one such line, so removing the library note fails too. A crate docs line starts with
/// `//!`, which the pattern allows.
fn library_line_problem(doc: &str, text: &str, version: &str) -> Option<String> {
    let line = regex::Regex::new(
        r#"(?m)^[\s/!]*pipechecker\s*=\s*(?:\{[^}\n]*?\bversion\s*=\s*)?"([^"]*)""#,
    )
    .unwrap();
    let mut seen = 0;
    for caps in line.captures_iter(text) {
        seen += 1;
        let named = caps.get(1).unwrap().as_str();
        if named != version {
            return Some(format!(
                "{doc}: the library line names version {named} ({}), not {version}",
                caps.get(0).unwrap().as_str().trim()
            ));
        }
    }
    (seen == 0)
        .then(|| format!("{doc} has no `pipechecker = {{ version = \"{version}\" ... }}` line"))
}

#[test]
fn the_library_dependency_line_is_at_this_version_in_every_doc_that_shows_it() {
    let version = env!("CARGO_PKG_VERSION");
    for doc in LIBRARY_DOCS {
        if let Some(problem) = library_line_problem(doc, &read(doc), version) {
            panic!("{problem}");
        }
    }
}

#[test]
fn the_library_line_check_catches_a_missing_or_old_version() {
    let good = "```toml\npipechecker = { version = \"0.7.5\", default-features = false }\n```\n";
    assert_eq!(library_line_problem("t", good, "0.7.5"), None);
    assert_eq!(
        library_line_problem(
            "t",
            "//! pipechecker = { version = \"0.7.5\", default-features = false }\n",
            "0.7.5"
        ),
        None
    );
    assert_eq!(
        library_line_problem(
            "t",
            "pipechecker = { default-features = false, version = \"0.7.5\" }\n",
            "0.7.5"
        ),
        None
    );
    assert_eq!(
        library_line_problem("t", "pipechecker = \"0.7.5\"\n", "0.7.5"),
        None
    );
    for bad in [
        "no dependency line here",
        "pipechecker = { version = \"0.7.4\", default-features = false }\n",
        "//! pipechecker = { version = \"0.7.50\" }\n",
        "pipechecker = \"0.7\"\n",
        "pipechecker = { version = \"0.7.5\" }\npipechecker = { version = \"0.7.4\" }\n",
    ] {
        assert!(
            library_line_problem("t", bad, "0.7.5").is_some(),
            "accepted: {bad}"
        );
    }
    // another crate's line is not this line
    assert!(library_line_problem("t", "serde = { version = \"1.0\" }\n", "0.7.5").is_some());
}

/// A scratch folder holding the one file `path`; true when `discover_workflows` (what `--all` uses) finds that file.
fn pipechecker_reads(path: &str) -> bool {
    static N: AtomicUsize = AtomicUsize::new(0);
    let root: PathBuf = std::env::temp_dir().join(format!(
        "pipechecker-docs-pin-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&root);
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "name: x\n").unwrap();
    let found = discover_workflows(&root, &DiscoveryOptions::default());
    let _ = fs::remove_dir_all(&root);
    found.iter().any(|f| f.ends_with(path))
}

#[test]
fn the_pre_commit_pattern_matches_exactly_the_files_pipechecker_reads() {
    let hooks = read(".pre-commit-hooks.yaml");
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
        assert!(re.is_match(hit), "the pattern misses {hit}");
        assert!(pipechecker_reads(hit), "PipeChecker does not read {hit}");
    }
    for miss in [
        "docs/ci.yml",
        ".github/dependabot.yml",
        ".github/workflows/sub/ci.yml",
        "src/main.rs",
        ".pre-commit-config.yaml",
        // PipeChecker looks for these two by their `.yml` name only
        ".gitlab-ci.yaml",
        ".circleci/config.yaml",
    ] {
        assert!(!re.is_match(miss), "the pattern matches {miss}");
        assert!(!pipechecker_reads(miss), "PipeChecker reads {miss}");
    }
}

#[test]
fn the_pre_commit_entry_stops_a_commit_on_warnings_like_install_hook() {
    let hooks = read(".pre-commit-hooks.yaml");
    let args = hooks
        .lines()
        .find_map(|l| l.trim().strip_prefix("args: "))
        .unwrap();
    assert_eq!(args, "[--all, --strict]");
}
