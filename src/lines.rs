//! Where things are in a GitHub Actions workflow's text, found without parsing it again.
//!
//! The parsed workflow knows what a job and a step hold, not where they are written. These functions read the text
//! to find the line of one step, of one key in a step, or of one entry of an `env:` or `with:` block, so a finding is
//! reported on its own line and not on the line of the job it sits in. Lines are 1-based, as in a finding; a column is
//! the 1-based position of the first character that is not a space on that line.

/// `text` without the byte order mark (U+FEFF) that some Windows editors write at the start of a file. The mark is not
/// part of the YAML, but the YAML reader counts it as a column, so the first key no longer lines up with the others.
pub(crate) fn without_mark(text: &str) -> &str {
    text.strip_prefix('\u{feff}').unwrap_or(text)
}

/// The indent of `line` (the length of its leading white space) and its text after that.
fn split_indent(line: &str) -> (usize, &str) {
    let text = line.trim_start();
    (line.len() - text.len(), text)
}

/// A blank line or a comment says nothing about where a block starts or ends.
fn is_structure(text: &str) -> bool {
    !text.is_empty() && !text.starts_with('#')
}

/// The first line of a list item: `- ...`, or a dash alone on its line.
fn is_item_start(text: &str) -> bool {
    text == "-" || text.starts_with("- ") || text.starts_with("-\t")
}

/// `text` after an optional `- `, and how many columns that took: `- uses: a` is `("uses: a", 2)`.
fn after_dash(text: &str) -> (&str, usize) {
    match text.strip_prefix("- ") {
        Some(rest) => {
            let entry = rest.trim_start();
            (entry, text.len() - entry.len())
        }
        None => (text, 0),
    }
}

/// True when `entry` starts with the key `key` and its colon: `uses: a` names `uses`, `uses-x: a` and `usesx: a` do not.
fn names_key(entry: &str, key: &str) -> bool {
    entry.strip_prefix(key).is_some_and(colon_ends_key)
}

/// `rest` is a colon and then the end of the line or white space: what follows the name in `key: value`.
fn colon_ends_key(rest: &str) -> bool {
    rest.strip_prefix(':')
        .is_some_and(|after| after.is_empty() || after.starts_with(char::is_whitespace))
}

/// Like `names_key`, and also for the key written in single or double quotes: `"MY-KEY": x` names `MY-KEY`.
fn names_entry(entry: &str, key: &str) -> bool {
    names_key(entry, key)
        || ['"', '\''].into_iter().any(|quote| {
            entry
                .strip_prefix(quote)
                .and_then(|rest| rest.strip_prefix(key))
                .and_then(|rest| rest.strip_prefix(quote))
                .is_some_and(colon_ends_key)
        })
}

/// True when `text` is the `steps:` key of a job: nothing after it, or only a comment, or an anchor (`&name`, any run
/// of characters that are not white space) and then nothing or a comment. `steps: *name` and `steps: [..]` are not.
fn is_steps_key(text: &str) -> bool {
    let Some(rest) = text.strip_prefix("steps:") else {
        return false;
    };
    let rest = rest.trim_start();
    let rest = match rest.strip_prefix('&') {
        Some(anchor) => anchor.trim_start_matches(|c: char| !c.is_whitespace()),
        None => rest,
    };
    let rest = rest.trim_start();
    rest.is_empty() || rest.starts_with('#')
}

/// 0-based index and indent of a job's header line (`build:`, `"build":` or `'build':`) directly under the top-level
/// `jobs:` key.
///
/// The job indent is the indent of the first line after `jobs:`; only a line at exactly that indent counts, so a key
/// of the same name deeper down (an `outputs:` entry, a `with:` input) or above `jobs:` (a trigger such as
/// `release:`, a `workflow_dispatch` input) is never taken for the job. The search ends at the next top-level key.
/// `None` when there is no top-level `jobs:` or no such job under it (a flow-style `jobs: {..}`, for example).
pub fn job_header(source: &str, job_id: &str) -> Option<(usize, usize)> {
    let mut lines = source.lines().enumerate().filter(|(_, line)| {
        let trimmed = line.trim_start();
        !trimmed.is_empty() && !trimmed.starts_with('#')
    });
    lines.find(|(_, line)| {
        line.strip_prefix("jobs:")
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    })?;
    let names = [
        job_id.to_string(),
        format!("\"{job_id}\""),
        format!("'{job_id}'"),
    ];
    let mut job_indent = None;
    for (idx, line) in lines {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        if indent == 0 {
            return None;
        }
        if indent != *job_indent.get_or_insert(indent) {
            continue;
        }
        let is_header = names.iter().any(|name| {
            trimmed
                .strip_prefix(name.as_str())
                .and_then(|rest| rest.strip_prefix(':'))
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
        });
        if is_header {
            return Some((idx, indent));
        }
    }
    None
}

/// 1-based (first, last) line of each item of the `steps:` list of job `job_id`, in order.
/// Empty when the job, or a block-style `steps:` list in it, cannot be found.
///
/// `steps:` is the key of the job itself (at the indent of the job's other keys), alone on its line or followed by a
/// comment. The items are the lines that start with `- ` (or a lone `-`) at the indent of the first one; an item
/// reaches its last line that is not blank or a comment. A list that is not indented under `steps:` is read too. The
/// list ends at the first line that is less indented than its items, or at the same indent and not an item. Lines of
/// a block scalar are more indented than the items, so a `- uses: x` inside `run: |` starts nothing.
pub fn step_spans(source: &str, job_id: &str) -> Vec<(usize, usize)> {
    let Some((header, job_indent)) = job_header(source, job_id) else {
        return Vec::new();
    };
    let mut lines = source
        .lines()
        .enumerate()
        .skip(header + 1)
        .map(|(idx, line)| (idx, split_indent(line)))
        .filter(|(_, (_, text))| is_structure(text));

    // the `steps:` key of the job: the first line at the indent of the job's own keys that is exactly `steps:`
    let mut key_indent = None;
    let mut steps_indent = None;
    for (_, (indent, text)) in lines.by_ref() {
        if indent <= job_indent {
            return Vec::new();
        }
        if indent != *key_indent.get_or_insert(indent) {
            continue;
        }
        if is_steps_key(text) {
            steps_indent = Some(indent);
            break;
        }
    }
    let Some(steps_indent) = steps_indent else {
        return Vec::new();
    };

    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut item_indent = None;
    for (idx, (indent, text)) in lines {
        let line = idx + 1;
        let Some(items) = item_indent else {
            // the first line after `steps:` must start the first item
            if indent < steps_indent || !is_item_start(text) {
                return Vec::new();
            }
            item_indent = Some(indent);
            spans.push((line, line));
            continue;
        };
        if indent < items || (indent == items && !is_item_start(text)) {
            break;
        }
        if indent == items {
            spans.push((line, line));
        } else if let Some(span) = spans.last_mut() {
            span.1 = line;
        }
    }
    spans
}

/// The 0-based line, the indent and the column of the key itself of the line in `first..=last` that is the key `key`:
/// the shallowest such line, the first of them when two are as shallow. A step's own `env:` wins over an `env:` input
/// nested in its `with:`.
fn find_key(source: &str, first: usize, last: usize, key: &str) -> Option<(usize, usize, usize)> {
    let first = first.max(1);
    if last < first {
        return None;
    }
    let mut best: Option<(usize, usize, usize)> = None;
    for (idx, line) in source
        .lines()
        .enumerate()
        .skip(first - 1)
        .take(last - first + 1)
    {
        let (indent, text) = split_indent(line);
        let (entry, dash) = after_dash(text);
        if names_key(entry, key) && best.is_none_or(|(_, _, column)| indent + dash < column) {
            best = Some((idx, indent, indent + dash));
        }
    }
    best
}

/// 1-based (line, column) of the first line in `first..=last` that is the key `key`
/// (the line's text, after an optional `- `, starts with `key:`).
///
/// When the key is written more than once in the range, the shallowest one is taken, so a step's own `uses:` or
/// `env:` is found before one that is an input under its `with:`. The column is that of the first character on the
/// line, which is the dash for `- uses: x`.
pub fn key_in(source: &str, first: usize, last: usize, key: &str) -> Option<(usize, usize)> {
    find_key(source, first, last, key).map(|(idx, indent, _)| (idx + 1, indent + 1))
}

/// 1-based (line, column) of `key` as an entry of the block that the line at 0-based `parent_idx` opens, whose own key
/// is at column `parent_col`. The entries are the lines at the indent of the first line of the block; a deeper line
/// is part of an entry's value. Stops at 0-based line `last_idx`.
fn entry_of(
    source: &str,
    parent_idx: usize,
    parent_col: usize,
    last_idx: usize,
    key: &str,
) -> Option<(usize, usize)> {
    let mut entries = None;
    for (idx, line) in source
        .lines()
        .enumerate()
        .skip(parent_idx + 1)
        .take_while(|(idx, _)| *idx <= last_idx)
    {
        let (indent, text) = split_indent(line);
        if !is_structure(text) {
            continue;
        }
        if indent <= parent_col {
            break;
        }
        if indent == *entries.get_or_insert(indent) && names_entry(text, key) {
            return Some((idx + 1, indent + 1));
        }
    }
    None
}

/// Like `key_in`, for `key` nested one level under `parent:` inside `first..=last`
/// (an entry of `env:` or `with:`): more indented than `parent`, before the block of `parent` ends. The entries are
/// the lines at the indent of the block's first line; a deeper line belongs to an entry's value, so a `token:` inside
/// a `script: |` is not the entry `token`.
pub fn entry_in(
    source: &str,
    first: usize,
    last: usize,
    parent: &str,
    key: &str,
) -> Option<(usize, usize)> {
    let (idx, _, column) = find_key(source, first, last, parent)?;
    entry_of(source, idx, column, last.saturating_sub(1), key)
}

/// 1-based (line, column) of the first character of line `line`'s text: the column of its first character that is
/// not a space. `(0, 0)` for a line the file does not have.
pub fn line_start(source: &str, line: usize) -> (usize, usize) {
    line.checked_sub(1)
        .and_then(|idx| source.lines().nth(idx))
        .map_or((0, 0), |text| (line, split_indent(text).0 + 1))
}

/// 0-based line and indent of the key `key` that belongs to the job itself (a line at the indent of the job's own keys,
/// not one of its steps).
fn job_key_idx(source: &str, job_id: &str, key: &str) -> Option<(usize, usize)> {
    let (header, job_indent) = job_header(source, job_id)?;
    let mut job_keys = None;
    for (idx, line) in source.lines().enumerate().skip(header + 1) {
        let (indent, text) = split_indent(line);
        if !is_structure(text) {
            continue;
        }
        if indent <= job_indent {
            return None;
        }
        if indent == *job_keys.get_or_insert(indent) && names_key(text, key) {
            return Some((idx, indent));
        }
    }
    None
}

/// 1-based (line, column) of the key `key` that belongs to the job itself (not to one of its steps).
pub fn job_key(source: &str, job_id: &str, key: &str) -> Option<(usize, usize)> {
    job_key_idx(source, job_id, key).map(|(idx, indent)| (idx + 1, indent + 1))
}

/// Like `entry_in`, for `key` under the job's own `parent:` block (not inside its steps).
pub fn job_entry(source: &str, job_id: &str, parent: &str, key: &str) -> Option<(usize, usize)> {
    let (idx, indent) = job_key_idx(source, job_id, parent)?;
    entry_of(source, idx, indent, usize::MAX, key)
}

/// True when a line takes its text from an anchor: an alias item (`- *name`), a value that is an alias
/// (`uses: *name`) or a merge key (`<<: *name`).
fn takes_text_from_an_anchor(line: &str) -> bool {
    let (_, text) = split_indent(line);
    let (entry, _) = after_dash(text);
    entry.starts_with('*')
        || entry.starts_with("<<:")
        || entry
            .split_once(':')
            .is_some_and(|(_, value)| value.trim_start().starts_with('*'))
}

/// True when every step with a `uses:` value has that value written in its own lines (`spans` and `uses` are in step
/// order). A step that takes text from an anchor (see `takes_text_from_an_anchor`) has no text of its own to compare
/// and is not judged. A step list that is read wrongly (a quoted value that runs over a less indented line ends the
/// list early and shifts every later step) fails this for the step that lands on another step's lines.
pub fn spans_match_uses(source: &str, spans: &[(usize, usize)], uses: &[Option<&str>]) -> bool {
    let (Some(&(first, _)), Some(&(_, last))) = (spans.first(), spans.last()) else {
        return true;
    };
    let text: Vec<&str> = source
        .lines()
        .skip(first - 1)
        .take(last - first + 1)
        .collect();
    spans.iter().zip(uses).all(|(&(from, to), value)| {
        let Some(value) = value else { return true };
        let own = &text[from.saturating_sub(first).min(text.len())
            ..(to + 1).saturating_sub(first).min(text.len())];
        own.iter()
            .any(|line| line.contains(value) || takes_text_from_an_anchor(line))
    })
}

/// 1-based (line, column) of the top-level (unindented) key `key`.
pub fn top_key(source: &str, key: &str) -> Option<(usize, usize)> {
    top_key_idx(source, key).map(|idx| (idx + 1, 1))
}

fn top_key_idx(source: &str, key: &str) -> Option<usize> {
    source
        .lines()
        .position(|line| split_indent(line).0 == 0 && names_key(line, key))
}

/// 1-based (line, column) of `key` under the top-level `parent:` block.
pub fn top_entry(source: &str, parent: &str, key: &str) -> Option<(usize, usize)> {
    entry_of(source, top_key_idx(source, parent)?, 0, usize::MAX, key)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The text of 1-based line `n`.
    fn text(source: &str, n: usize) -> &str {
        source.lines().nth(n - 1).unwrap()
    }

    // --- job_header (moved from models.rs, with its tests) ---

    #[test]
    fn job_header_needs_a_top_level_jobs_key() {
        assert_eq!(job_header("on: push\nbuild:\n  steps: []\n", "build"), None);
        // `jobs:` nested under something else is not the top-level key
        assert_eq!(
            job_header("x:\n  jobs:\n    build:\n      a: 1\n", "build"),
            None
        );
    }

    #[test]
    fn job_header_returns_the_line_index_and_indent_and_takes_quoted_ids() {
        let src = "on: push\njobs:\n  # first\n  \"build\":\n    steps: []\n  'test':\n    steps: []\n  lint: # why\n    steps: []\n";
        assert_eq!(job_header(src, "build"), Some((3, 2)));
        assert_eq!(job_header(src, "test"), Some((5, 2)));
        assert_eq!(job_header(src, "lint"), Some((7, 2)));
        assert_eq!(job_header(src, "missing"), None);
    }

    #[test]
    fn job_header_does_not_match_a_longer_job_id_that_starts_the_same() {
        let src = "on: push\njobs:\n  build-docs:\n    steps: []\n  build:\n    steps: []\n";
        assert_eq!(job_header(src, "build"), Some((4, 2)));
        assert_eq!(
            job_header("on: push\njobs:\n  build-docs:\n    steps: []\n", "build"),
            None
        );
    }

    #[test]
    fn job_header_ignores_a_same_named_key_nested_deeper_or_outside_jobs() {
        let src = "on:\n  build:\n    x: 1\njobs:\n  a:\n    outputs:\n      build: y\n  build:\n    steps: []\nenv:\n  later: 1\n";
        assert_eq!(job_header(src, "build"), Some((7, 2)));
        // a key after `jobs:` ends is not a job
        let src = "jobs:\n  a:\n    steps: []\nenv:\n  late:\n    x: 1\n";
        assert_eq!(job_header(src, "late"), None);
    }

    #[test]
    fn job_header_reads_windows_line_endings_and_a_comment_after_jobs() {
        let src = "on: push\r\njobs:\r\n  build:\r\n    steps: []\r\n";
        assert_eq!(job_header(src, "build"), Some((2, 2)));
        let src = "on: push\njobs: # the jobs\n  build:\n    steps: []\n";
        assert_eq!(job_header(src, "build"), Some((2, 2)));
        let src = "on: push\r\njobs: # the jobs\r\n  build:\r\n    steps: []\r\n";
        assert_eq!(job_header(src, "build"), Some((2, 2)));
    }

    // --- step_spans ---

    #[test]
    fn three_plain_steps_get_one_line_each() {
        let src = "on: push\njobs:\n  build:\n    runs-on: x\n    steps:\n      - uses: a/b@v1\n      - run: make\n      - uses: c/d@v2\n";
        assert_eq!(step_spans(src, "build"), [(6, 6), (7, 7), (8, 8)]);
    }

    #[test]
    fn a_step_spans_all_its_keys_and_blank_or_comment_lines_belong_to_none() {
        let src = "\
on: push
jobs:
  build:
    steps:
      - uses: a/b@v1
      # a comment between steps

      - name: second
        uses: c/d@v2
        with:
          x: 1

        # a comment inside the second step
        env:
          Y: 2
      - run: make
";
        // the second step ends on its last key, not on the blank line or the comment after it
        assert_eq!(step_spans(src, "build"), [(5, 5), (8, 15), (16, 16)]);
        // and a comment right before the next step is not part of the step before
        let src = "jobs:\n  build:\n    steps:\n      - run: a\n        env:\n          X: 1\n      # next\n      - run: b\n";
        assert_eq!(step_spans(src, "build"), [(4, 6), (8, 8)]);
    }

    #[test]
    fn a_step_whose_first_key_is_name_starts_on_that_line() {
        let src = "jobs:\n  build:\n    steps:\n      - name: first\n        uses: a/b@v1\n      - name: second\n        run: make\n";
        assert_eq!(step_spans(src, "build"), [(4, 5), (6, 7)]);
        assert_eq!(text(src, 4), "      - name: first");
    }

    #[test]
    fn a_lone_dash_item_starts_on_its_dash() {
        let src = "jobs:\n  build:\n    steps:\n      -\n        uses: a/b@v1\n      -\n        run: make\n";
        assert_eq!(step_spans(src, "build"), [(4, 5), (6, 7)]);
    }

    #[test]
    fn a_block_scalar_holding_a_list_item_does_not_start_a_step() {
        let src = "jobs:\n  build:\n    steps:\n      - run: |\n          echo one\n          - uses: fake/step\n      - uses: a/b@v1\n";
        assert_eq!(step_spans(src, "build"), [(4, 6), (7, 7)]);
    }

    #[test]
    fn a_flow_style_steps_list_gives_nothing() {
        let src = "jobs:\n  build:\n    steps: [{uses: a/b}]\n";
        assert!(step_spans(src, "build").is_empty());
        // and so does a job with no steps at all
        let src = "jobs:\n  build:\n    uses: o/r/.github/workflows/x.yml@v1\n";
        assert!(step_spans(src, "build").is_empty());
    }

    #[test]
    fn steps_followed_by_a_comment_still_list_the_steps() {
        let src = "jobs:\n  build:\n    steps: # the steps\n      # first, check out\n      - uses: a/b@v1\n";
        assert_eq!(step_spans(src, "build"), [(5, 5)]);
    }

    #[test]
    fn a_second_job_has_its_own_steps_at_its_own_indent() {
        let src = "jobs:\n  first:\n    steps:\n      - run: a\n      - run: b\n  second:\n    steps:\n    - run: c\n    - run: d\n    - run: e\n";
        assert_eq!(step_spans(src, "first"), [(4, 4), (5, 5)]);
        // the list of `second` is not indented under `steps:`; it ends where the job does
        assert_eq!(step_spans(src, "second"), [(8, 8), (9, 9), (10, 10)]);
    }

    #[test]
    fn an_unindented_list_ends_at_the_next_key_of_the_job() {
        let src = "jobs:\n  build:\n    steps:\n    - run: a\n    - run: b\n    env:\n      X: 1\n  other:\n    steps:\n    - run: c\n";
        assert_eq!(step_spans(src, "build"), [(4, 4), (5, 5)]);
        assert_eq!(step_spans(src, "other"), [(10, 10)]);
    }

    #[test]
    fn a_job_named_like_a_trigger_is_found_under_jobs() {
        let src = "on:\n  release:\n    types: [published]\njobs:\n  release:\n    steps:\n      - run: a\n      - run: b\n";
        assert_eq!(step_spans(src, "release"), [(7, 7), (8, 8)]);
    }

    #[test]
    fn a_job_id_that_starts_another_is_not_confused_with_it() {
        let src = "jobs:\n  build-docs:\n    steps:\n      - run: docs\n  build:\n    steps:\n      - run: a\n      - run: b\n";
        assert_eq!(step_spans(src, "build"), [(7, 7), (8, 8)]);
        assert_eq!(step_spans(src, "build-docs"), [(4, 4)]);
        assert!(step_spans(src, "bui").is_empty());
    }

    #[test]
    fn windows_line_endings_give_the_same_spans() {
        let unix = "jobs:\n  build:\n    steps:\n      - name: a\n        uses: a/b@v1\n\n      - run: |\n          echo\n";
        let windows = unix.replace('\n', "\r\n");
        assert_eq!(step_spans(unix, "build"), [(4, 5), (7, 8)]);
        assert_eq!(step_spans(&windows, "build"), step_spans(unix, "build"));
    }

    #[test]
    fn a_file_that_ends_without_a_newline_keeps_its_last_step() {
        let src = "jobs:\n  build:\n    steps:\n      - run: a\n      - run: b";
        assert_eq!(step_spans(src, "build"), [(4, 4), (5, 5)]);
    }

    #[test]
    fn a_missing_job_or_a_file_without_jobs_gives_nothing() {
        assert!(step_spans("jobs:\n  a:\n    steps:\n      - run: a\n", "b").is_empty());
        assert!(step_spans("on: push\n", "a").is_empty());
        assert!(step_spans("", "a").is_empty());
    }

    #[test]
    fn a_steps_key_deeper_in_the_job_is_not_the_jobs_steps() {
        let src = "jobs:\n  build:\n    outputs:\n      steps:\n        - not a step\n    steps:\n      - run: a\n";
        assert_eq!(step_spans(src, "build"), [(7, 7)]);
    }

    // --- key_in ---

    #[test]
    fn key_in_finds_the_key_after_the_dash_and_on_later_lines() {
        let src =
            "jobs:\n  b:\n    steps:\n      - name: n\n        uses: a/b@v1\n      - run: make\n";
        assert_eq!(key_in(src, 4, 5, "uses"), Some((5, 9)));
        assert_eq!(key_in(src, 4, 5, "name"), Some((4, 7)));
        assert_eq!(key_in(src, 6, 6, "run"), Some((6, 7)));
        // not in the range
        assert_eq!(key_in(src, 4, 5, "run"), None);
        assert_eq!(key_in(src, 6, 6, "uses"), None);
    }

    #[test]
    fn key_in_wants_the_whole_key_and_a_colon() {
        let src = "      - uses-not: x\n        usesx: y\n        uses : z\n        uses: ok\n";
        assert_eq!(key_in(src, 1, 4, "uses"), Some((4, 9)));
        assert_eq!(key_in(src, 1, 3, "uses"), None);
    }

    #[test]
    fn key_in_prefers_the_steps_own_key_to_one_nested_in_a_block() {
        let src = "      - uses: a/b@v1\n        with:\n          uses: nested\n          env: nested\n        env:\n          X: 1\n";
        assert_eq!(key_in(src, 1, 6, "uses"), Some((1, 7)));
        assert_eq!(key_in(src, 1, 6, "env"), Some((5, 9)));
        // a key that only exists nested is still found: `script` of github-script lives under `with:`
        let src = "      - uses: actions/github-script@v7\n        with:\n          script: |\n            return 1\n";
        assert_eq!(key_in(src, 1, 4, "script"), Some((3, 11)));
    }

    #[test]
    fn key_in_takes_the_steps_own_key_over_text_inside_its_block_scalar() {
        let src = "      - run: |\n          run: not a key\n          uses: nor this\n      - uses: a/b@v1\n";
        assert_eq!(key_in(src, 1, 3, "run"), Some((1, 7)));
    }

    #[test]
    fn key_in_clamps_a_range_past_the_end_and_a_zero_start() {
        let src = "- run: a\n";
        assert_eq!(key_in(src, 0, 99, "run"), Some((1, 1)));
        assert_eq!(key_in(src, 5, 9, "run"), None);
        assert_eq!(key_in(src, 3, 2, "run"), None);
    }

    // --- entry_in ---

    #[test]
    fn entry_in_finds_a_key_under_env() {
        let src = "      - uses: a/b@v1\n        env:\n          ONE: 1\n          TWO: 2\n        with:\n          x: 1\n";
        assert_eq!(entry_in(src, 1, 6, "env", "TWO"), Some((4, 11)));
        assert_eq!(entry_in(src, 1, 6, "env", "ONE"), Some((3, 11)));
        assert_eq!(entry_in(src, 1, 6, "with", "x"), Some((6, 11)));
    }

    #[test]
    fn entry_in_does_not_find_the_same_key_name_under_a_later_with() {
        let src = "      - uses: a/b@v1\n        env:\n          ONE: 1\n        with:\n          TOKEN: x\n";
        assert_eq!(entry_in(src, 1, 5, "env", "TOKEN"), None);
        assert_eq!(entry_in(src, 1, 5, "with", "TOKEN"), Some((5, 11)));
        assert_eq!(entry_in(src, 1, 5, "with", "ONE"), None);
    }

    #[test]
    fn entry_in_stays_inside_the_block_of_its_parent_and_the_range() {
        // `TWO` sits under `with:`, which follows the end of the `env:` block (a comment and a blank line between)
        let src = "      - run: a\n        env:\n          ONE: 1\n\n        # about with\n        with:\n          TWO: 2\n";
        assert_eq!(entry_in(src, 1, 7, "env", "TWO"), None);
        // a step range that stops before the entry
        assert_eq!(entry_in(src, 1, 2, "env", "ONE"), None);
        assert_eq!(entry_in(src, 1, 3, "env", "ONE"), Some((3, 11)));
    }

    #[test]
    fn entry_in_takes_a_parent_written_after_the_dash_and_a_flow_style_parent_gives_nothing() {
        let src = "      - env:\n          ONE: 1\n        run: a\n";
        assert_eq!(entry_in(src, 1, 3, "env", "ONE"), Some((2, 11)));
        let src = "      - run: a\n        env: {ONE: 1}\n";
        assert_eq!(entry_in(src, 1, 2, "env", "ONE"), None);
    }

    #[test]
    fn entry_in_does_not_look_inside_a_value_of_an_entry() {
        let src = "      - uses: a/b@v1\n        with:\n          script: |\n            token: inside the script\n          token: real\n";
        assert_eq!(entry_in(src, 1, 5, "with", "token"), Some((5, 11)));
    }

    // --- line_start ---

    #[test]
    fn line_start_is_the_first_character_that_is_not_a_space() {
        let src = "jobs:\n  build:\n      - run: a\n";
        assert_eq!(line_start(src, 1), (1, 1));
        assert_eq!(line_start(src, 3), (3, 7));
        assert_eq!(line_start(src, 4), (0, 0));
        assert_eq!(line_start(src, 0), (0, 0));
    }

    // --- top_key and top_entry ---

    #[test]
    fn top_key_is_a_key_in_the_first_column_only() {
        let src = "on: push\njobs:\n  a:\n    env:\n      X: 1\nenv:\n  Y: 2\n";
        assert_eq!(top_key(src, "env"), Some((6, 1)));
        assert_eq!(top_key(src, "jobs"), Some((2, 1)));
        assert_eq!(top_key("jobs:\n  a:\n    env:\n      X: 1\n", "env"), None);
        assert_eq!(top_key("environment: x\n", "env"), None);
    }

    #[test]
    fn top_entry_finds_a_workflow_env_key_and_not_the_same_name_in_a_job() {
        let src = "on: push\nenv:\n  # first\n  A: 1\n  B: 2\njobs:\n  a:\n    env:\n      C: 3\n";
        assert_eq!(top_entry(src, "env", "B"), Some((5, 3)));
        assert_eq!(top_entry(src, "env", "A"), Some((4, 3)));
        // `C` is in a job's env, not the workflow's
        assert_eq!(top_entry(src, "env", "C"), None);
        assert_eq!(top_entry("on: push\n", "env", "A"), None);
        // flow style: no line of its own
        assert_eq!(top_entry("env: {A: 1}\njobs: {}\n", "env", "A"), None);
    }

    #[test]
    fn top_entry_reads_windows_line_endings() {
        let src = "on: push\r\nenv:\r\n  A: 1\r\n  B: 2\r\n";
        assert_eq!(top_entry(src, "env", "B"), Some((4, 3)));
    }

    // --- job_entry ---

    #[test]
    fn job_entry_finds_the_jobs_own_env_and_not_a_steps() {
        let src = "jobs:\n  a:\n    steps:\n      - run: x\n        env:\n          K: 1\n    env:\n      K: 2\n      L: 3\n  b:\n    env:\n      K: 4\n";
        assert_eq!(job_entry(src, "a", "env", "K"), Some((8, 7)));
        assert_eq!(job_entry(src, "a", "env", "L"), Some((9, 7)));
        assert_eq!(job_entry(src, "b", "env", "K"), Some((12, 7)));
        // the steps' own env is not the job's
        let only_step = "jobs:\n  a:\n    steps:\n      - run: x\n        env:\n          K: 1\n";
        assert_eq!(job_entry(only_step, "a", "env", "K"), None);
        assert_eq!(job_entry(src, "a", "env", "missing"), None);
        assert_eq!(job_entry(src, "zzz", "env", "K"), None);
    }

    #[test]
    fn job_entry_finds_the_job_under_jobs_and_not_a_trigger_of_the_same_name() {
        let src =
            "on:\n  build:\n    env:\n      K: trigger\njobs:\n  build:\n    env:\n      K: job\n";
        assert_eq!(job_entry(src, "build", "env", "K"), Some((8, 7)));
    }

    // --- fix round 1: anchors, quoted entry keys, the job's own key, and the alignment guard ---

    #[test]
    fn steps_with_an_anchor_still_list_the_steps() {
        for steps_line in [
            "steps: &name",
            "steps:   &name",
            "steps: &name # the steps",
            "steps: &lint-build_steps",
            "steps: # the steps",
        ] {
            let src = format!(
                "jobs:\n  build:\n    {steps_line}\n      - uses: a/b@v1\n      - run: make\n"
            );
            assert_eq!(step_spans(&src, "build"), [(4, 4), (5, 5)], "{steps_line}");
        }
    }

    #[test]
    fn steps_with_an_alias_or_a_flow_list_or_a_value_give_nothing() {
        for steps_line in [
            "steps: *name",
            "steps: [{uses: a/b}]",
            "steps: &name [{uses: a/b}]",
            "steps: &name extra",
            "steps: x",
        ] {
            let src = format!("jobs:\n  build:\n    {steps_line}\n      - uses: a/b@v1\n");
            assert!(step_spans(&src, "build").is_empty(), "{steps_line}");
        }
    }

    #[test]
    fn a_folded_block_scalar_holding_a_list_item_does_not_start_a_step() {
        let src = "jobs:\n  build:\n    steps:\n      - run: >-\n          echo one\n          - uses: fake/step\n      - name: n\n        run: >\n          text\n            - uses: fake/two\n      - uses: a/b@v1\n";
        assert_eq!(step_spans(src, "build"), [(4, 6), (7, 10), (11, 11)]);
    }

    #[test]
    fn entry_in_matches_a_quoted_key() {
        let src = "      - uses: a/b@v1\n        env:\n          \"QUOTED-KEY\": 1\n          'SINGLE': 2\n          PLAIN: 3\n";
        assert_eq!(entry_in(src, 1, 5, "env", "QUOTED-KEY"), Some((3, 11)));
        assert_eq!(entry_in(src, 1, 5, "env", "SINGLE"), Some((4, 11)));
        assert_eq!(entry_in(src, 1, 5, "env", "PLAIN"), Some((5, 11)));
        // a quote has to close before the colon, and has to be the same quote
        let src = "      - uses: a/b@v1\n        env:\n          \"A: 1\n          'B\": 2\n";
        assert_eq!(entry_in(src, 1, 4, "env", "A"), None);
        assert_eq!(entry_in(src, 1, 4, "env", "B"), None);
    }

    #[test]
    fn job_entry_and_top_entry_match_a_quoted_key() {
        let src = "env:\n  \"TOP-KEY\": 1\njobs:\n  a:\n    env:\n      'JOB-KEY': 2\n";
        assert_eq!(top_entry(src, "env", "TOP-KEY"), Some((2, 3)));
        assert_eq!(job_entry(src, "a", "env", "JOB-KEY"), Some((6, 7)));
    }

    #[test]
    fn job_key_is_a_key_of_the_job_and_not_of_one_of_its_steps() {
        let src = "jobs:\n  a:\n    steps:\n      - run: x\n        env:\n          K: 1\n    env: {B: 2}\n  b:\n    steps:\n      - run: x\n        env:\n          K: 1\n";
        assert_eq!(job_key(src, "a", "env"), Some((7, 5)));
        assert_eq!(job_key(src, "a", "steps"), Some((3, 5)));
        // `b` has no `env:` of its own; the step's is not it
        assert_eq!(job_key(src, "b", "env"), None);
        assert_eq!(job_key(src, "zzz", "env"), None);
        // and it does not run into the next job
        assert_eq!(job_key(src, "a", "missing"), None);
    }

    #[test]
    fn a_step_list_that_the_scanner_reads_differently_than_the_parser_is_caught() {
        let src =
            "jobs:\n  b:\n    steps:\n      - uses: a/b@v1\n      - run: x\n        uses: c/d@v2\n";
        let spans = [(4, 4), (5, 6)];
        assert!(spans_match_uses(
            src,
            &spans,
            &[Some("a/b@v1"), Some("c/d@v2")]
        ));
        // a step with no `uses:` is not judged; the order of the steps is
        assert!(spans_match_uses(src, &spans, &[Some("a/b@v1"), None]));
        assert!(!spans_match_uses(
            src,
            &spans,
            &[Some("c/d@v2"), Some("a/b@v1")]
        ));
        // the value is written nowhere in the step's lines
        assert!(!spans_match_uses(
            src,
            &spans,
            &[Some("a/b@v1"), Some("x/y@v3")]
        ));
    }

    #[test]
    fn an_alias_item_is_not_judged_because_its_text_lives_in_its_anchor() {
        let src = "jobs:\n  b:\n    steps:\n      - &co\n        uses: a/b@v1\n      - *co\n      - uses: c/d@v2\n";
        let spans = [(4, 5), (6, 6), (7, 7)];
        assert!(spans_match_uses(
            src,
            &spans,
            &[Some("a/b@v1"), Some("a/b@v1"), Some("c/d@v2")]
        ));
        // a plain item that lacks its value is still caught next to an alias item
        assert!(!spans_match_uses(
            src,
            &spans,
            &[Some("a/b@v1"), Some("a/b@v1"), Some("zzz")]
        ));
    }

    #[test]
    fn a_uses_value_or_a_merge_that_is_an_alias_is_not_judged() {
        let src = "jobs:\n  b:\n    steps:\n      - uses: *rust\n        with:\n          x: 1\n      - <<: *base\n      - uses: c/d@v2\n";
        let spans = [(4, 6), (7, 7), (8, 8)];
        assert!(spans_match_uses(
            src,
            &spans,
            &[Some("dtolnay/rust@v1"), Some("e/f@v1"), Some("c/d@v2")]
        ));
        // a plain step beside them is still judged
        assert!(!spans_match_uses(
            src,
            &spans,
            &[Some("dtolnay/rust@v1"), Some("e/f@v1"), Some("zzz")]
        ));
    }
}
