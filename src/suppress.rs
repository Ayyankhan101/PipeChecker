//! Inline suppression: let a project say "I know, leave this one alone" next to the code it is about.
//!
//! ```yaml
//! jobs:
//!   # pipechecker: ignore PC011        <- on the job's line, or the comment lines right above it
//!   build:                              #    silences PC011 for every finding in this job
//! ```
//!
//! `# pipechecker: ignore-file PC011` anywhere in the file silences that code for the whole file.
//! Only named codes count; there is no "ignore everything" form on purpose.

use crate::models::Issue;
use regex::Regex;
use std::collections::HashSet;
use std::sync::OnceLock;

fn marker() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"#\s*pipechecker:\s*(ignore-file|ignore)\b([^\n]*)").expect("valid regex")
    })
}

/// The `PCnnn` codes at the start of the text after the directive (commas or spaces between them).
fn codes_in(rest: &str) -> Vec<String> {
    rest.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .take_while(|t| {
            t.len() == 5 && t.starts_with("PC") && t[2..].bytes().all(|b| b.is_ascii_digit())
        })
        .map(str::to_string)
        .collect()
}

/// Codes silenced by comments on line `line` (1-based) or in the unbroken run of comment-only lines above it.
fn codes_for_line(lines: &[&str], line: usize, per_line: &[Vec<String>]) -> Vec<String> {
    let mut found = per_line[line - 1].clone();
    let mut i = line - 1; // 0-based index of `line`; walk upwards over comment-only lines
    while i > 0 {
        i -= 1;
        if !lines[i].trim_start().starts_with('#') {
            break;
        }
        found.extend(per_line[i].iter().cloned());
    }
    found
}

/// 1-based line of the key that starts job `job`, if the source has one.
fn job_line(lines: &[&str], job: &str) -> Option<usize> {
    let keys = [
        format!("{job}:"),
        format!("\"{job}\":"),
        format!("'{job}':"),
    ];
    // a `with:` input or a workflow_dispatch input can share the job's name: job keys are the shallowest
    lines
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            let t = l.trim_start();
            keys.iter().any(|k| t.starts_with(k.as_str()))
        })
        .min_by_key(|(i, l)| (l.len() - l.trim_start().len(), *i))
        .map(|(i, _)| i + 1)
}

/// Drop every finding the file's own comments silence.
pub(crate) fn apply(source: &str, issues: &mut Vec<Issue>) {
    if !source.contains("pipechecker:") {
        return;
    }
    let lines: Vec<&str> = source.lines().collect();
    let mut per_line: Vec<Vec<String>> = vec![Vec::new(); lines.len()];
    let mut whole_file: HashSet<String> = HashSet::new();
    for (i, l) in lines.iter().enumerate() {
        if let Some(c) = marker().captures(l) {
            let codes = codes_in(&c[2]);
            if &c[1] == "ignore-file" {
                whole_file.extend(codes);
            } else {
                per_line[i] = codes;
            }
        }
    }
    if whole_file.is_empty() && per_line.iter().all(Vec::is_empty) {
        return;
    }
    issues.retain(|issue| {
        let Some(code) = issue.rule_code else {
            return true;
        };
        if whole_file.contains(code) {
            return false;
        }
        let Some(loc) = &issue.location else {
            return true;
        };
        let on_issue_line = loc.line > 0 && loc.line <= lines.len();
        let header = loc
            .job
            .as_deref()
            .filter(|j| !j.is_empty())
            .and_then(|j| job_line(&lines, j));
        let silenced_at = |line: usize| {
            codes_for_line(&lines, line, &per_line)
                .iter()
                .any(|c| c == code)
        };
        !(on_issue_line && silenced_at(loc.line) || header.is_some_and(silenced_at))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Issue, Severity};

    fn issue(code: &'static str, job: &str, line: usize) -> Issue {
        Issue::for_job_with_code(Severity::Warning, "m", job, line, 1, None, code)
    }

    const SRC: &str = "jobs:\n  # pipechecker: ignore PC011, PC014 -- we know\n  build:\n    runs-on: x\n    steps:\n      - run: a\n  other:\n    runs-on: x\n";

    #[test]
    fn codes_stop_at_the_first_word_that_is_not_a_code() {
        assert_eq!(codes_in(" PC011, PC014 -- we know"), ["PC011", "PC014"]);
        assert_eq!(codes_in(" PC01"), Vec::<String>::new());
        assert_eq!(codes_in(""), Vec::<String>::new());
    }

    #[test]
    fn a_comment_above_a_job_covers_the_whole_job_only() {
        let mut v = vec![
            issue("PC011", "build", 3),
            issue("PC014", "build", 6),
            issue("PC008", "build", 6),
            issue("PC011", "other", 7),
        ];
        apply(SRC, &mut v);
        let left: Vec<_> = v
            .iter()
            .map(|i| {
                (
                    i.rule_code.unwrap(),
                    i.location.as_ref().unwrap().job.clone().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            left,
            [
                ("PC008", "build".to_string()),
                ("PC011", "other".to_string())
            ]
        );
    }

    #[test]
    fn a_line_with_no_job_is_matched_by_line_alone() {
        let src = "a: 1\n# pipechecker: ignore PC017\nb: 2\nc: 3\n";
        let mut v = vec![issue("PC017", "", 3), issue("PC017", "", 4)];
        apply(src, &mut v);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].location.as_ref().unwrap().line, 4);
    }

    #[test]
    fn ignore_file_needs_no_location() {
        let src = "# pipechecker: ignore-file PC021\nname: x\n";
        let mut v = vec![
            Issue::with_code(Severity::Info, "m", None, "PC021"),
            Issue::with_code(Severity::Info, "m", None, "PC012"),
        ];
        apply(src, &mut v);
        assert_eq!(v.len(), 1);
    }

    #[test]
    fn a_blank_line_breaks_the_comment_run() {
        let src = "jobs:\n  # pipechecker: ignore PC011\n\n  build:\n    x: 1\n";
        let mut v = vec![issue("PC011", "build", 4)];
        apply(src, &mut v);
        assert_eq!(
            v.len(),
            1,
            "a comment separated by a blank line is not attached to the job"
        );
    }

    #[test]
    fn an_input_with_the_jobs_name_is_not_taken_for_the_job() {
        let src = "on:\n  workflow_dispatch:\n    inputs:\n      build:\n        type: boolean\njobs:\n  # pipechecker: ignore PC011\n  build:\n    runs-on: x\n";
        let mut v = vec![issue("PC011", "build", 8)];
        apply(src, &mut v);
        assert!(
            v.is_empty(),
            "the comment above the real job header must apply"
        );
    }

    #[test]
    fn files_without_markers_are_untouched() {
        let mut v = vec![issue("PC011", "build", 3)];
        apply("jobs:\n  build:\n", &mut v);
        assert_eq!(v.len(), 1);
    }
}
