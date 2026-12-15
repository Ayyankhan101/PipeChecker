//! `add_comment` must work for every real finding: the comment silences it, nothing else about the file changes,
//! and the file still parses the same way.

use pipechecker::suppress::add_comment;
use pipechecker::{audit_content, AuditOptions};

#[test]
fn every_finding_in_every_fixture_can_be_silenced_without_breaking_the_file() {
    let mut tried = 0;
    for provider in ["github", "gitlab", "circleci"] {
        for entry in std::fs::read_dir(format!("tests/fixtures/{provider}"))
            .unwrap()
            .flatten()
        {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("yml") {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            let Ok(before) = audit_content(&source, AuditOptions::default()) else {
                continue;
            };
            for issue in &before.issues {
                let Some(code) = issue.rule_code else {
                    continue;
                };
                let s = add_comment(&source, issue)
                    .unwrap_or_else(|e| panic!("{}: {code}: {e}", path.display()));
                // exactly one line was added, and it is the comment
                let new_lines: Vec<&str> = s.text.lines().collect();
                let old_lines: Vec<&str> = source.lines().collect();
                assert_eq!(new_lines.len(), old_lines.len() + 1, "{}", path.display());
                assert_eq!(new_lines[s.line - 1], s.comment);
                let mut without = new_lines.clone();
                without.remove(s.line - 1);
                assert_eq!(without, old_lines);
                // the file reads the same, and the finding is gone
                let doc: Result<serde_yaml::Value, _> = serde_yaml::from_str(&source);
                let doc_after: Result<serde_yaml::Value, _> = serde_yaml::from_str(&s.text);
                assert_eq!(doc.is_ok(), doc_after.is_ok());
                if let (Ok(a), Ok(b)) = (doc, doc_after) {
                    assert_eq!(a, b, "{}: the comment changed the document", path.display());
                }
                let after = audit_content(&s.text, AuditOptions::default()).unwrap();
                let job = |i: &pipechecker::Issue| i.location.as_ref().and_then(|l| l.job.clone());
                assert!(
                    !after
                        .issues
                        .iter()
                        .any(|i| i.rule_code == Some(code) && job(i) == job(issue)),
                    "{}: {code} still reported after `{}`",
                    path.display(),
                    s.comment
                );
                tried += 1;
            }
        }
    }
    assert!(tried >= 50, "only {tried} findings tried");
}
