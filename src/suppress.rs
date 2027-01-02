//! Inline suppression: let a project say "I know, leave this one alone" next to the code it is about.
//!
//! ```yaml
//! jobs:
//!   # pipechecker: ignore PC011        <- on the job's line, or the comment lines right above it
//!   build:                              #    silences PC011 for every finding in this job
//! ```
//!
//! In a GitHub Actions file a comment on the first line of a step, or in the comment lines right above it, silences that
//! code for every finding in the step (its `uses:`, `run:`, `with:` and `env:` lines):
//!
//! ```yaml
//!     steps:
//!       # pipechecker: ignore PC009     <- above the step's first line
//!       - name: build
//!         uses: owner/action              #    silenced
//! ```
//!
//! `# pipechecker: ignore-file PC011` anywhere in the file silences that code for the whole file.
//! Only named codes count; there is no "ignore everything" form on purpose.

use crate::models::Issue;
use regex::Regex;
use std::collections::{HashMap, HashSet};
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
///
/// A file with a top-level `jobs:` key (GitHub Actions, CircleCI) has the job there: a trigger, an `outputs:` key or an
/// input of the same name is not it. Any other file is searched by name, and the shallowest line wins.
fn job_line(source: &str, lines: &[&str], job: &str) -> Option<usize> {
    if let Some((index, _)) = crate::lines::job_header(source, job) {
        return Some(index + 1);
    }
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

/// A comment added to a file so that one finding stops being reported.
pub struct Suppression {
    /// The whole file with the comment line in it; every other byte is as it was.
    pub text: String,
    /// The 1-based line the comment takes in `text`.
    pub line: usize,
    /// The comment, without its line ending.
    pub comment: String,
    /// What it silences, in words.
    pub scope: String,
}

/// The byte order mark of `source`, or nothing, and the text after it. A new first line goes between the two.
fn split_mark(source: &str) -> (&str, &str) {
    let text = crate::lines::without_mark(source);
    (&source[..source.len() - text.len()], text)
}

/// `source` with `comment` as a new line before the 0-based line `at`, in the file's own line-ending style.
fn insert_line(source: &str, at: usize, comment: &str) -> String {
    let eol = if source.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let offset: usize = source.split_inclusive('\n').take(at).map(str::len).sum();
    let mut out = String::with_capacity(source.len() + comment.len() + 2);
    out.push_str(&source[..offset]);
    // a last line with no ending needs one before something follows it
    if offset == source.len() && offset > 0 && !source.ends_with('\n') {
        out.push_str(eol);
    }
    out.push_str(comment);
    out.push_str(eol);
    out.push_str(&source[offset..]);
    out
}

/// Add the comment that silences `issue`, the way this module reads them: above the finding's job when it has one
/// (silencing that code for every finding in the job), otherwise `ignore-file` at the top. A line inside a
/// multi-line value is never touched. The result is checked by running the same matching `apply` uses, so a
/// comment that would not work is never returned.
pub fn add_comment(source: &str, issue: &Issue) -> Result<Suppression, String> {
    let (mark, source) = split_mark(source);
    let code = issue
        .rule_code
        .ok_or("this finding has no rule code, so no comment can name it")?;
    let lines: Vec<&str> = source.lines().collect();
    let job = issue
        .location
        .as_ref()
        .and_then(|l| l.job.as_deref())
        .filter(|j| !j.is_empty());
    let mut tries: Vec<(usize, String, String)> = Vec::new();
    if let Some((job, header)) = job.and_then(|j| job_line(source, &lines, j).map(|h| (j, h))) {
        let indent: String = lines[header - 1]
            .chars()
            .take_while(|c| c.is_whitespace())
            .collect();
        tries.push((
            header - 1,
            format!("{indent}# pipechecker: ignore {code}"),
            format!("{code} for every finding in job '{job}'"),
        ));
    }
    tries.push((
        0,
        format!("# pipechecker: ignore-file {code}"),
        format!("{code} everywhere in this file"),
    ));
    for (at, comment, scope) in tries {
        let text = insert_line(source, at, &comment);
        let mut probe = vec![issue.clone()];
        // these comments sit above a job or at the top of the file, which the other rules cover without the step rule
        apply(&text, &mut probe, false);
        if probe.is_empty() {
            return Ok(Suppression {
                text: format!("{mark}{text}"),
                line: at + 1,
                comment,
                scope,
            });
        }
    }
    Err("no comment would silence this finding".into())
}

/// Comments that silence every finding in `issues` at once: one per job (or one `ignore-file` line when a finding has
/// no job), each placed the way [`add_comment`] places it. `lines` of the result are in the returned file.
pub struct BatchSuppression {
    /// The whole file with the comments in it; every other byte is as it was.
    pub text: String,
    /// Each comment with the 1-based line it takes in `text`, top to bottom.
    pub comments: Vec<(usize, String)>,
    /// What each comment silences, in words, in the same order.
    pub scopes: Vec<String>,
}

/// Add the comments that silence all of `issues` (findings of one file). Positions are found in `source` as it is
/// and inserted bottom-up, so no insertion moves another one. A file-wide comment makes the per-job ones redundant.
/// The caller checks the result by auditing `text`; `add_comment` only vouches for each finding on its own.
pub fn add_comments(source: &str, issues: &[Issue]) -> Result<BatchSuppression, String> {
    let (mark, source) = split_mark(source);
    let mut at: std::collections::BTreeMap<usize, (String, String)> = Default::default();
    for issue in issues {
        let s = add_comment(source, issue)?;
        at.entry(s.line - 1).or_insert((s.comment, s.scope));
    }
    if at.is_empty() {
        return Err("no findings to silence".into());
    }
    if at.values().any(|(c, _)| c.contains("ignore-file")) {
        at.retain(|_, (c, _)| c.contains("ignore-file"));
    }
    let mut text = source.to_string();
    for (line, (comment, _)) in at.iter().rev() {
        text = insert_line(&text, *line, comment);
    }
    let comments = at
        .iter()
        .enumerate()
        .map(|(rank, (line, (comment, _)))| (line + 1 + rank, comment.clone()))
        .collect();
    let scopes = at.values().map(|(_, scope)| scope.clone()).collect();
    Ok(BatchSuppression {
        text: format!("{mark}{text}"),
        comments,
        scopes,
    })
}

/// Drop every finding the file's own comments silence. `by_step` is the rule for GitHub Actions files, see [`split`].
pub(crate) fn apply(source: &str, issues: &mut Vec<Issue>, by_step: bool) {
    let _ = split(source, issues, by_step);
}

/// Like [`apply`], and hands back the findings the comments silenced, in their order.
///
/// A comment silences a finding when it is on the finding's line or in the unbroken run of comment-only lines above
/// it, or the same for the line of the finding's job. With `by_step` (a GitHub Actions file) it also does when it is on
/// the first line of the step the finding is in, or above that line: the finding is on a line of that step's list
/// item. A job whose steps cannot be matched to lines, and a finding that is in no step, only get the first two.
pub(crate) fn split(source: &str, issues: &mut Vec<Issue>, by_step: bool) -> Vec<Issue> {
    if !source.contains("pipechecker:") {
        return Vec::new();
    }
    let source = crate::lines::without_mark(source);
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
        return Vec::new();
    }
    // the steps of each job, read when the first finding in it needs them
    let mut steps: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
    let keeps = |issue: &Issue| {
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
        let job = loc.job.as_deref().filter(|j| !j.is_empty());
        let header = job.and_then(|j| job_line(source, &lines, j));
        let silenced_at = |line: usize| {
            codes_for_line(&lines, line, &per_line)
                .iter()
                .any(|c| c == code)
        };
        if on_issue_line && silenced_at(loc.line) || header.is_some_and(silenced_at) {
            return false;
        }
        let Some(job) = job.filter(|_| by_step && on_issue_line) else {
            return true;
        };
        if !steps.contains_key(job) {
            steps.insert(job.to_string(), crate::lines::step_spans(source, job));
        }
        let step = steps[job]
            .iter()
            .find(|(first, last)| (*first..=*last).contains(&loc.line));
        !step.is_some_and(|(first, _)| silenced_at(*first))
    };
    let (kept, silenced) = std::mem::take(issues).into_iter().partition(keeps);
    *issues = kept;
    silenced
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Issue, Severity};

    fn issue(code: &'static str, job: &str, line: usize) -> Issue {
        Issue::for_job_with_code(Severity::Warning, "m", job, line, 1, None, code)
    }

    /// The tests below are about the comments of a GitHub Actions file, so the rule for its steps is on.
    fn apply(source: &str, issues: &mut Vec<Issue>) {
        super::apply(source, issues, true);
    }

    fn found(code: &'static str, job: &str) -> Issue {
        issue(code, job, 4)
    }

    const FLOW: &str = "name: x\non: push\njobs:\n  # keep this one\n  build:\n    runs-on: x\n    steps:\n      - run: a\n  other:\n    runs-on: x\n";

    #[test]
    fn a_job_finding_gets_a_comment_right_above_the_job_at_its_indent() {
        let s = add_comment(FLOW, &found("PC011", "build")).unwrap();
        assert_eq!(s.line, 5);
        assert_eq!(s.comment, "  # pipechecker: ignore PC011");
        assert!(s.scope.contains("job 'build'"));
        assert_eq!(
            s.text,
            FLOW.replace("  build:", "  # pipechecker: ignore PC011\n  build:")
        );
        let mut v = vec![
            found("PC011", "build"),
            found("PC014", "build"),
            found("PC011", "other"),
        ];
        apply(&s.text, &mut v);
        let left: Vec<_> = v.iter().map(|i| i.rule_code.unwrap()).collect();
        assert_eq!(left, ["PC014", "PC011"]);
    }

    #[test]
    fn a_finding_with_no_job_gets_ignore_file_at_the_top() {
        let no_job = Issue::with_code(Severity::Info, "m", None, "PC021");
        let s = add_comment(FLOW, &no_job).unwrap();
        assert_eq!(s.line, 1);
        assert_eq!(s.comment, "# pipechecker: ignore-file PC021");
        assert!(s
            .text
            .starts_with("# pipechecker: ignore-file PC021\nname: x\n"));
        assert_eq!(&s.text[s.comment.len() + 1..], FLOW);
    }

    #[test]
    fn a_job_that_cannot_be_found_falls_back_to_the_whole_file() {
        let s = add_comment(FLOW, &found("PC011", "vanished")).unwrap();
        assert_eq!(s.line, 1);
        assert!(s.scope.contains("everywhere in this file"));
    }

    #[test]
    fn crlf_files_get_a_crlf_comment_and_nothing_else_changes() {
        let crlf = FLOW.replace('\n', "\r\n");
        let s = add_comment(&crlf, &found("PC011", "build")).unwrap();
        assert_eq!(
            s.text,
            crlf.replace("  build:", "  # pipechecker: ignore PC011\r\n  build:")
        );
    }

    #[test]
    fn a_file_with_no_final_newline_stays_valid() {
        let src = "build:\n  runs-on: x";
        let no_job = Issue::with_code(Severity::Info, "m", None, "PC021");
        let s = add_comment(src, &no_job).unwrap();
        assert_eq!(
            s.text,
            "# pipechecker: ignore-file PC021\nbuild:\n  runs-on: x"
        );
        assert!(add_comment("", &no_job).unwrap().text.ends_with('\n'));
    }

    #[test]
    fn a_finding_without_a_code_is_refused() {
        let plain = Issue::for_job_with_code(Severity::Info, "m", "build", 4, 1, None, "PC011");
        let mut codeless = plain.clone();
        codeless.rule_code = None;
        assert!(add_comment(FLOW, &codeless).is_err());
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

    #[test]
    fn split_hands_back_what_apply_removes() {
        let src = "jobs:\n  # pipechecker: ignore PC011\n  build:\n    steps: []\n  other:\n    steps: []\n";
        let make = || {
            vec![
                issue("PC011", "build", 3),
                issue("PC011", "other", 5),
                issue("PC014", "build", 3),
            ]
        };
        let (mut applied, mut split) = (make(), make());
        apply(src, &mut applied);
        let silenced = super::split(src, &mut split, true);
        assert_eq!(applied.len(), split.len());
        assert_eq!(silenced.len(), 1);
        assert_eq!(silenced[0].rule_code, Some("PC011"));
        assert_eq!(
            silenced[0].location.as_ref().unwrap().job.as_deref(),
            Some("build")
        );
        assert!(super::split("jobs: {}\n", &mut make(), true).is_empty());
    }

    #[test]
    fn one_comment_per_job_goes_in_without_moving_the_others() {
        let src = "jobs:\n  one:\n    steps: []\n  two:\n    steps: []\n  three:\n    steps: []\n";
        let issues = [
            issue("PC011", "one", 2),
            issue("PC011", "three", 6),
            issue("PC011", "one", 3),
        ];
        let b = add_comments(src, &issues).unwrap();
        assert_eq!(b.comments.len(), 2, "two jobs, three findings");
        let lines: Vec<&str> = b.text.lines().collect();
        for (line, comment) in &b.comments {
            assert_eq!(
                lines[line - 1],
                comment,
                "the reported line holds the comment"
            );
        }
        // every other line is as it was, in order
        let kept: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|l| !l.contains("pipechecker:"))
            .collect();
        assert_eq!(kept, src.lines().collect::<Vec<_>>());
        // the job it is above is the job it names
        assert!(lines[b.comments[0].0].trim_start().starts_with("one:"));
        assert!(lines[b.comments[1].0].trim_start().starts_with("three:"));
        let mut probe: Vec<Issue> = vec![
            issue("PC011", "one", b.comments[0].0 + 2),
            issue("PC011", "three", b.comments[1].0 + 2),
            issue("PC011", "two", 6),
        ];
        apply(&b.text, &mut probe);
        assert_eq!(probe.len(), 1);
        assert_eq!(
            probe[0].location.as_ref().unwrap().job.as_deref(),
            Some("two")
        );
    }

    #[test]
    fn a_finding_with_no_job_makes_one_file_wide_comment_enough() {
        let src = "jobs:\n  one:\n    steps: []\n";
        let mut no_job = issue("PC021", "x", 0);
        no_job.location = None;
        let issues = [issue("PC021", "one", 2), no_job];
        let b = add_comments(src, &issues).unwrap();
        assert_eq!(b.comments.len(), 1);
        assert_eq!(
            b.comments[0],
            (1, "# pipechecker: ignore-file PC021".to_string())
        );
        assert!(add_comments(src, &[]).is_err());
    }

    #[test]
    fn crlf_files_get_crlf_batch_comments() {
        let src = "jobs:\r\n  one:\r\n    steps: []\r\n  two:\r\n    steps: []\r\n";
        let b = add_comments(src, &[issue("PC011", "one", 2), issue("PC011", "two", 4)]).unwrap();
        assert!(b.text.lines().count() == 7);
        assert!(
            !b.text.replace("\r\n", "").contains('\n'),
            "no bare line feeds"
        );
    }

    // a job named like a trigger: the comment has to reach the job under `jobs:`, not the trigger of that name

    #[test]
    fn a_comment_above_a_job_named_like_a_trigger_reaches_the_job() {
        let src = "on:\n  release:\n    types: [published]\njobs:\n  # pipechecker: ignore PC011\n  release:\n    runs-on: x\n";
        let mut v = vec![found("PC011", "release"), found("PC014", "release")];
        apply(src, &mut v);
        let left: Vec<_> = v.iter().map(|i| i.rule_code.unwrap()).collect();
        assert_eq!(left, ["PC014"]);
    }

    #[test]
    fn a_comment_above_the_trigger_does_not_reach_the_job_of_that_name() {
        let src = "on:\n  # pipechecker: ignore PC011\n  release:\n    types: [published]\njobs:\n  release:\n    runs-on: x\n";
        let mut v = vec![found("PC011", "release")];
        apply(src, &mut v);
        assert_eq!(v.len(), 1);
    }

    #[test]
    fn the_comment_that_add_comment_writes_for_such_a_job_goes_above_the_job() {
        let src = "on:\n  release:\n    types: [published]\njobs:\n  release:\n    runs-on: x\n";
        let s = add_comment(src, &found("PC011", "release")).unwrap();
        assert_eq!(s.line, 5);
        assert_eq!(s.comment, "  # pipechecker: ignore PC011");
    }

    #[test]
    fn a_job_named_like_an_outputs_key_or_an_input_is_the_one_under_jobs() {
        let src = "on:\n  workflow_dispatch:\n    inputs:\n      build:\n        type: string\njobs:\n  a:\n    outputs:\n      build: x\n  # pipechecker: ignore PC011\n  build:\n    runs-on: x\n";
        let mut v = vec![found("PC011", "build")];
        apply(src, &mut v);
        assert!(v.is_empty());
    }

    #[test]
    fn a_circleci_file_keeps_its_job_level_ignore_comment() {
        // CircleCI has a top-level `jobs:` key too; the workflow of the same name comes after the job
        // a checkout on Windows has \r\n line ends; the pattern below has \n
        let original = include_str!("../tests/fixtures/circleci/secrets.yml").replace("\r\n", "\n");
        let job = "  deploy:\n    docker:";
        assert!(original.contains(job), "the fixture has no job `deploy`");
        let src = original.replace(job, "  # pipechecker: ignore PC006\n  deploy:\n    docker:");
        let mut v = vec![found("PC006", "deploy"), found("PC011", "deploy")];
        // production never turns the step rule on for these providers
        super::apply(&src, &mut v, false);
        let left: Vec<_> = v.iter().map(|i| i.rule_code.unwrap()).collect();
        assert_eq!(left, ["PC011"]);
    }

    #[test]
    fn a_gitlab_file_keeps_its_job_level_ignore_comment() {
        // no top-level `jobs:` key: the job is found the old way
        let original = include_str!("../tests/fixtures/gitlab/secrets.yml").replace("\r\n", "\n");
        let job = "deploy_job:\n";
        assert!(
            original.contains(job),
            "the fixture has no job `deploy_job`"
        );
        let src = original.replace(job, "# pipechecker: ignore PC006\ndeploy_job:\n");
        let mut v = vec![found("PC006", "deploy_job"), found("PC011", "deploy_job")];
        // production never turns the step rule on for these providers
        super::apply(&src, &mut v, false);
        let left: Vec<_> = v.iter().map(|i| i.rule_code.unwrap()).collect();
        assert_eq!(left, ["PC011"]);
    }

    // a comment on the first line of a step, or above it, covers the whole step

    /// Job `build` with two steps: lines 5-7 and 8-9. The comment on line 4 is above the first step.
    const STEPS: &str = "jobs:\n  build:\n    steps:\n      # pipechecker: ignore PC009\n      - uses: a\n        with:\n          k: v\n      - uses: b\n        with:\n";

    fn left(src: &str, by_step: bool, list: Vec<Issue>) -> Vec<usize> {
        let mut v = list;
        super::apply(src, &mut v, by_step);
        v.iter()
            .map(|i| i.location.as_ref().unwrap().line)
            .collect()
    }

    #[test]
    fn the_step_rule_covers_every_line_of_the_step_below_the_comment_and_no_other_step() {
        let all = || {
            vec![
                issue("PC009", "build", 5),
                issue("PC009", "build", 7),
                issue("PC009", "build", 8),
                issue("PC009", "build", 9),
            ]
        };
        assert_eq!(left(STEPS, true, all()), [8, 9]);
        // a code the comment does not name, and a job the comment is not in
        assert_eq!(
            left(
                STEPS,
                true,
                vec![issue("PC006", "build", 7), issue("PC009", "other", 7)]
            ),
            [7, 7]
        );
    }

    #[test]
    fn the_step_rule_is_for_github_actions_files_only() {
        // CircleCI has a top-level `jobs:` with `steps:` too, and its lines are not to be trusted: the caller turns the rule off
        let list = || vec![issue("PC009", "build", 7)];
        assert!(left(STEPS, true, list()).is_empty());
        assert_eq!(left(STEPS, false, list()), [7]);
    }

    #[test]
    fn the_step_rule_leaves_a_finding_outside_every_step_to_the_older_rules() {
        // line 3 is the `steps:` key and line 4 the comment: no step holds them
        let src =
            "jobs:\n  build:\n    steps:\n      # pipechecker: ignore PC009\n      - uses: a\n";
        assert_eq!(left(src, true, vec![issue("PC009", "build", 3)]), [3]);
        assert_eq!(left(src, true, vec![issue("PC009", "build", 0)]), [0]);
        assert_eq!(left(src, true, vec![issue("PC009", "build", 99)]), [99]);
        // flow style: no step has a line, nothing changes
        let flow = "jobs:\n  build:\n    # pipechecker: ignore PC009\n    runs-on: x\n    steps: [{uses: a}]\n";
        assert_eq!(left(flow, true, vec![issue("PC009", "build", 5)]), [5]);
    }

    #[test]
    fn the_step_rule_needs_the_comment_on_the_first_line_or_directly_above_it() {
        let trailing = "jobs:\n  build:\n    steps:\n      - uses: a # pipechecker: ignore PC009\n        with:\n          k: v\n";
        assert!(left(trailing, true, vec![issue("PC009", "build", 6)]).is_empty());
        let blank = "jobs:\n  build:\n    steps:\n      # pipechecker: ignore PC009\n\n      - uses: a\n        with:\n          k: v\n";
        assert_eq!(left(blank, true, vec![issue("PC009", "build", 8)]), [8]);
        // the comment is inside the step, below its first line: it covers the line under it, as before, and no more
        let inside = "jobs:\n  build:\n    steps:\n      - uses: a\n        with:\n          # pipechecker: ignore PC009\n          k: v\n          l: w\n";
        assert_eq!(
            left(
                inside,
                true,
                vec![issue("PC009", "build", 7), issue("PC009", "build", 8)]
            ),
            [8]
        );
    }

    #[test]
    fn many_findings_in_one_big_job_each_get_the_answer_of_their_own_step() {
        // every second step has the comment above it; the finding of each is on its `with:` line
        let mut src = String::from("jobs:\n  build:\n    steps:\n");
        let (mut list, mut kept_lines, mut written) = (Vec::new(), Vec::new(), 3);
        for n in 0..300 {
            if n % 2 == 0 {
                src.push_str("      # pipechecker: ignore PC009\n");
                written += 1;
            }
            src.push_str(&format!("      - uses: a{n}\n        with:\n"));
            list.push(issue("PC009", "build", written + 2));
            if n % 2 == 1 {
                kept_lines.push(written + 2);
            }
            written += 2;
        }
        let kept = left(&src, true, list);
        assert_eq!(kept.len(), 150, "the steps without a comment keep theirs");
        assert_eq!(
            kept, kept_lines,
            "exactly the findings of the uncommented steps"
        );
    }
}
