//! A byte order mark (U+FEFF, which some Windows editors write at the start of a file) is not part of the workflow.
//! Found on a real file: PipeChecker 0.7.9 said that it held more than one document.

use pipechecker::{audit_content, fix, suppress, AuditOptions, Issue};

const MARK: char = '\u{feff}';

const GITHUB: &str = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/cache@v5\n        with:\n          path: out\n          key: fixed\n      - run: echo ${{ env.GONE }}\n";
const JOBS_FIRST: &str =
    "jobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: make\non: push\n";
const GITLAB: &str = "image: node:latest\nbuild:\n  script:\n    - make\n";
const CIRCLECI: &str = "version: 2.1\njobs:\n  build:\n    docker:\n      - image: node:latest\n    steps:\n      - run: make\n";

fn marked(text: &str) -> String {
    format!("{MARK}{text}")
}

fn audit(text: &str) -> Vec<Issue> {
    audit_content(text, AuditOptions::default())
        .unwrap_or_else(|e| panic!("{e}: {text:?}"))
        .issues
}

#[test]
fn a_file_with_a_mark_gets_the_same_findings_in_the_same_places() {
    for text in [
        GITHUB.to_string(),
        JOBS_FIRST.to_string(),
        GITLAB.to_string(),
        CIRCLECI.to_string(),
        format!("---\n{GITHUB}"),
        format!("# a comment\n{GITHUB}"),
        GITHUB.replace('\n', "\r\n"),
    ] {
        let without = audit(&text);
        assert!(!without.is_empty(), "nothing to compare: {text}");
        assert_eq!(
            format!("{:?}", audit(&marked(&text))),
            format!("{without:?}"),
            "{text}"
        );
    }
}

#[test]
fn a_comment_that_silences_a_rule_works_in_a_file_with_a_mark() {
    let whole_file = format!("# pipechecker: ignore-file PC017\n{GITHUB}");
    let one_job = JOBS_FIRST.replace("  build:", "  # pipechecker: ignore PC011\n  build:");
    for (text, code) in [(whole_file, "PC017"), (one_job, "PC011")] {
        let codes: Vec<_> = audit(&marked(&text))
            .iter()
            .filter_map(|i| i.rule_code)
            .collect();
        assert!(!codes.contains(&code), "{code} in {codes:?}");
    }
}

#[test]
fn a_comment_that_is_added_goes_after_the_mark() {
    for text in [GITHUB, JOBS_FIRST, GITLAB] {
        let issues = audit(text);
        for issue in &issues {
            assert_eq!(
                suppress::add_comment(&marked(text), issue).map(|s| (s.text, s.line)),
                suppress::add_comment(text, issue).map(|s| (marked(&s.text), s.line)),
            );
        }
        assert_eq!(
            suppress::add_comments(&marked(text), &issues).map(|s| (s.text, s.comments)),
            suppress::add_comments(text, &issues).map(|s| (marked(&s.text), s.comments)),
        );
    }
}

#[test]
fn a_fix_on_the_first_line_keeps_the_mark() {
    let text = marked(GITLAB);
    let result = fix::fix_content(&text);
    assert_eq!(result.fixed, 1);
    assert_eq!(
        fix::fixed_text(&text, &result),
        text.replace("node:latest", "node:24-alpine")
    );
    assert_eq!(
        fix::changed_lines(&text, &result),
        [(1, "image: node:24-alpine".to_string())]
    );
    let only_a_mark = MARK.to_string();
    let nothing = fix::fix_content(&only_a_mark);
    assert_eq!(fix::fixed_text(&only_a_mark, &nothing), only_a_mark);
}

#[test]
fn a_config_file_with_a_mark_is_read() {
    let path = std::env::temp_dir().join(format!("pipechecker-mark-{}.yml", std::process::id()));
    std::fs::write(
        &path,
        marked("ignore: [vendor.yml]\nrules:\n  PC011: off\n"),
    )
    .unwrap();
    let config = pipechecker::try_load_from(path.to_str().unwrap());
    std::fs::remove_file(&path).unwrap();
    assert_eq!(config.unwrap().ignore, ["vendor.yml"]);
}
