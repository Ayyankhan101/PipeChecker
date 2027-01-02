//! Auto-fix module - applies automatic fixes to workflow files
//!
//! Currently supported fixes:
//! - Pin unpinned GitHub Actions to their latest known SHA/version

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::{fs, io};

/// Known action version mappings (action_name -> pinned reference).
/// Majors checked against each action's latest release on 2026-12-01; actions that do not exist are not listed.
const KNOWN_ACTIONS: &[(&str, &str)] = &[
    ("actions/checkout", "actions/checkout@v7"),
    ("actions/setup-node", "actions/setup-node@v7"),
    ("actions/setup-python", "actions/setup-python@v7"),
    ("actions/upload-artifact", "actions/upload-artifact@v7"),
    ("actions/download-artifact", "actions/download-artifact@v8"),
    ("actions/cache", "actions/cache@v6"),
    (
        "actions/dependency-review-action",
        "actions/dependency-review-action@v5",
    ),
    ("actions/stale", "actions/stale@v11"),
    ("actions/labeler", "actions/labeler@v7"),
    ("actions/setup-java", "actions/setup-java@v6"),
    ("actions/setup-go", "actions/setup-go@v7"),
    ("actions/setup-dotnet", "actions/setup-dotnet@v6"),
    ("actions/github-script", "actions/github-script@v9"),
    (
        "actions/upload-pages-artifact",
        "actions/upload-pages-artifact@v5",
    ),
    ("azure/login", "azure/login@v3"),
    (
        "google-github-actions/auth",
        "google-github-actions/auth@v3",
    ),
    (
        "google-github-actions/setup-gcloud",
        "google-github-actions/setup-gcloud@v3",
    ),
    ("hashicorp/setup-terraform", "hashicorp/setup-terraform@v4"),
    (
        "slackapi/slack-github-action",
        "slackapi/slack-github-action@v4",
    ),
    (
        "peter-evans/create-pull-request",
        "peter-evans/create-pull-request@v8",
    ),
    (
        "peter-evans/commit-comment",
        "peter-evans/commit-comment@v4",
    ),
    ("EndBug/add-and-commit", "EndBug/add-and-commit@v11"),
    (
        "peaceiris/actions-gh-pages",
        "peaceiris/actions-gh-pages@v4",
    ),
    (
        "JamesIves/github-pages-deploy-action",
        "JamesIves/github-pages-deploy-action@v4",
    ),
    ("ruby/setup-ruby", "ruby/setup-ruby@v1"),
    ("erlef/setup-beam", "erlef/setup-beam@v1"),
    ("arduino/setup-arduino-cli", "arduino/setup-arduino-cli@v2"),
    (
        "aws-actions/amazon-ecr-login",
        "aws-actions/amazon-ecr-login@v2",
    ),
    (
        "aws-actions/configure-aws-credentials",
        "aws-actions/configure-aws-credentials@v6",
    ),
    ("docker/setup-qemu-action", "docker/setup-qemu-action@v4"),
    ("docker/metadata-action", "docker/metadata-action@v6"),
    (
        "docker/setup-buildx-action",
        "docker/setup-buildx-action@v4",
    ),
    ("docker/build-push-action", "docker/build-push-action@v7"),
    ("docker/login-action", "docker/login-action@v4"),
    ("github/codeql-action/init", "github/codeql-action/init@v4"),
    (
        "github/codeql-action/analyze",
        "github/codeql-action/analyze@v4",
    ),
    (
        "softprops/action-gh-release",
        "softprops/action-gh-release@v3",
    ),
];

/// The pinned reference `--fix` would use for an action (for example `actions/checkout` -> `actions/checkout@v7`).
pub(crate) fn known_pin(action: &str) -> Option<&'static str> {
    KNOWN_ACTIONS
        .iter()
        .find(|(name, _)| *name == action)
        .map(|(_, pin)| *pin)
}

/// Result of a fix operation
#[derive(Debug)]
pub struct FixResult {
    pub fixed: usize,
    /// The older mixed list: the new text of every line of the input, with a `⚠️` warning line placed before
    /// the line it is about. It is kept as it was for existing users of the library. Use `lines` for the file
    /// text and `warnings` for the warnings: a file line that happens to start with `⚠️` is not a warning.
    pub changes: Vec<String>,
    /// The new text of each line of the input: exactly one entry per input line, and no warnings.
    pub lines: Vec<String>,
    /// What could not be fixed, as plain text with no leading spaces and no marker, for example
    /// `Unknown action (no auto-fix available): some/action`.
    pub warnings: Vec<String>,
}

/// Known Docker image mappings (image:latest -> pinned reference), each a release line still supported on 2026-12-01
/// (source: endoflife.date) whose tag exists on Docker Hub.
const KNOWN_DOCKER_IMAGES: &[(&str, &str)] = &[
    ("node:latest", "node:24-alpine"),
    ("python:latest", "python:3.12-slim"),
    ("ruby:latest", "ruby:3.4-slim"),
    ("nginx:latest", "nginx:1.30-alpine"),
    ("postgres:latest", "postgres:16-alpine"),
    ("redis:latest", "redis:7-alpine"),
    ("mysql:latest", "mysql:8.4"),
    ("ubuntu:latest", "ubuntu:24.04"),
    ("alpine:latest", "alpine:3.23"),
    ("golang:latest", "golang:1.26-alpine"),
    ("rust:latest", "rust:1.100-slim"),
    ("maven:latest", "maven:3.9-eclipse-temurin-21"),
    ("gradle:latest", "gradle:9-jdk21"),
];

/// Attempt to auto-fix a workflow file
///
/// When `dry_run` is true, reports what would change without writing to disk.
/// Returns the number of fixes applied and a description of each change.
pub fn fix_file(path: &str, dry_run: bool) -> std::io::Result<FixResult> {
    fix_source(path, dry_run).map(|(_, result)| result)
}

/// Like `fix_file`, and also returns the text it read, which is the text from before any write.
/// The fix preview needs that text to show which lines changed.
pub fn fix_source(path: &str, dry_run: bool) -> std::io::Result<(String, FixResult)> {
    let content = fs::read_to_string(path)?;
    let result = fix_content(&content);

    if !dry_run && result.fixed > 0 {
        replace_file(Path::new(path), &fixed_text(&content, &result))?;
    }

    Ok((content, result))
}

/// Write `text` to the file at `path`, so that whatever goes wrong the file holds all of the old text or all of the new.
///
/// The text goes to a new file beside it, which then takes its name. A link stays a link: the file behind it is
/// replaced. Where a new file cannot stand in for the old one, the text is written into the old one, which a power cut
/// can leave half done: a file that is not a plain file, has a second name (hard link) or belongs to someone else, a
/// folder nobody may add files to, and a file mounted on its own into a container. The permission bits are kept; an
/// access list or an extended attribute of the old file is not.
pub(crate) fn replace_file(path: &Path, text: &str) -> io::Result<()> {
    let Ok(target) = path.canonicalize() else {
        return fs::write(path, text); // a new file: there is no old text to lose
    };
    let old = fs::metadata(&target)?;
    let Some(name) = target.file_name().filter(|_| old.is_file()) else {
        return fs::write(&target, text);
    };
    // a file that may not be written stays as it is, even in a folder where it could be replaced
    fs::OpenOptions::new().write(true).open(&target)?;
    // not `.yml`, so that nothing takes it for a workflow
    let beside = target.with_file_name(format!(
        ".{}.pipechecker-{}.tmp",
        name.to_string_lossy(),
        std::process::id()
    ));
    let mut new = match create_private(&beside) {
        Ok(new) => new,
        // no room for the new text: writing over the old file now would lose both
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
            ) =>
        {
            return Err(e)
        }
        Err(_) => return fs::write(&target, text),
    };
    let written = write_synced(&mut new, text, |new| new.sync_all());
    let stands_in = new.metadata().is_ok_and(|new| same_owner(&old, &new))
        && fs::set_permissions(&beside, old.permissions()).is_ok();
    drop(new);
    if written.is_ok() && stands_in && fs::rename(&beside, &target).is_ok() {
        return Ok(());
    }
    let _ = fs::remove_file(&beside);
    written?; // the same: a full disk
    fs::write(&target, text)
}

/// Make a new file that only its owner can read: the file it will replace may be closed to others.
fn create_private(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

/// Write all of `text`, then sync it. A drive that has no sync is no error; a write that failed always is one.
fn write_synced<W: Write>(
    out: &mut W,
    text: &str,
    sync: impl FnOnce(&W) -> io::Result<()>,
) -> io::Result<()> {
    out.write_all(text.as_bytes())?;
    sync(out).or_else(|e| if cannot_sync(&e) { Ok(()) } else { Err(e) })
}

/// Whether a sync failed only because the drive has none, as network drives on macOS do. The text itself was written.
fn cannot_sync(e: &io::Error) -> bool {
    use io::ErrorKind::{InvalidInput, Unsupported};
    // 45 is macOS's ENOTSUP and 25 is ENOTTY: Rust has no kind for them
    matches!(e.kind(), InvalidInput | Unsupported)
        || cfg!(unix) && matches!(e.raw_os_error(), Some(25 | 45))
}

/// Whether a file that was just made has the owner and group of the old one, and the old one has a single name.
#[cfg(unix)]
fn same_owner(old: &fs::Metadata, new: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    old.nlink() == 1 && old.uid() == new.uid() && old.gid() == new.gid()
}

#[cfg(not(unix))]
fn same_owner(_old: &fs::Metadata, _new: &fs::Metadata) -> bool {
    true
}

/// The file's new text for a fix of `content`: what `fix_file` writes.
/// Every line keeps the ending it had (`\n`, `\r\n` or none), so only the lines that were fixed change.
/// The terminal browser previews and writes exactly this.
pub fn fixed_text(content: &str, result: &FixResult) -> String {
    let lines = &result.lines;
    let segments: Vec<&str> = content.split_inclusive('\n').collect();
    // `fix_content` returns one line for each line of `content`, so these always match. If they ever did not,
    // writing a zipped result would cut the file short; leave it as it was instead.
    if lines.len() != segments.len() {
        debug_assert_eq!(lines.len(), segments.len());
        return content.to_string();
    }
    let mut out = String::with_capacity(content.len() + 16);
    for (segment, line) in segments.iter().zip(lines) {
        let ending = if segment.ends_with("\r\n") {
            "\r\n"
        } else if segment.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        out.push_str(line);
        out.push_str(ending);
    }
    out
}

/// The lines a fix of `content` rewrites, as `(line number from 1, new text)`. The new text has no leading
/// whitespace or line ending. This is what the fix preview prints: the rest of the file stays out of it.
pub fn changed_lines(content: &str, result: &FixResult) -> Vec<(usize, String)> {
    let fixed = fixed_text(content, result);
    let strip = |segment: &str| segment.trim_end_matches(['\r', '\n']).to_string();
    content
        .split_inclusive('\n')
        .zip(fixed.split_inclusive('\n'))
        .enumerate()
        .filter_map(|(i, (old, new))| {
            let new = strip(new);
            let shown = crate::lines::without_mark(&new).trim_start();
            (strip(old) != new).then(|| (i + 1, shown.to_string()))
        })
        .collect()
}

/// How many spaces start the line. A tab is not a space: YAML does not allow tabs as indentation.
fn leading_spaces(line: &str) -> usize {
    line.len() - line.trim_start_matches(' ').len()
}

/// Whether `value`, the text after `key:`, is a block scalar header: `|` or `>`, then at most one of `+` / `-` and
/// at most one digit in any order, then nothing but an optional comment (`| # note`).
fn is_block_header(value: &str) -> bool {
    let Some(rest) = value.trim().strip_prefix(['|', '>']) else {
        return false;
    };
    let header_len = rest
        .bytes()
        .take_while(|b| matches!(b, b'+' | b'-' | b'0'..=b'9'))
        .count();
    let (header, comment) = rest.split_at(header_len);
    let chomps = header.bytes().filter(|b| matches!(b, b'+' | b'-')).count();
    let comment_ok = comment.is_empty()
        || (comment.starts_with(char::is_whitespace) && comment.trim_start().starts_with('#'));
    chomps <= 1 && header.len() - chomps <= 1 && comment_ok
}

/// The text after the `:` of a `key: value` line, or `None` when `text` does not start with a key.
/// The key may be quoted; a quoted key is taken up to its first closing quote.
fn value_after_key(text: &str) -> Option<&str> {
    let colon = match text.chars().next()? {
        '#' => return None,
        quote @ ('"' | '\'') => text[1..].find(quote)? + 2,
        _ => text
            .match_indices(':')
            .map(|(i, _)| i)
            .find(|&i| text[i + 1..].chars().next().is_none_or(char::is_whitespace))?,
    };
    let value = text[colon..].strip_prefix(':')?;
    (colon > 0 && value.chars().next().is_none_or(char::is_whitespace)).then_some(value)
}

/// When `line` opens a block scalar, the column its content must be indented beyond; otherwise `None`.
/// An opener is `key: |`, `key: >-`, `key: |2` and the like with any number of `- ` in front, or a list item that
/// is the scalar itself (`- |`). The column is that of the key, or of the innermost `-` for `- |`.
fn block_scalar_column(line: &str) -> Option<usize> {
    let line = line.trim_end();
    let mut item = &line[leading_spaces(line)..];
    let mut dash = None;
    while let Some(rest) = item.strip_prefix("- ") {
        dash = Some(line.len() - item.len());
        item = rest.trim_start_matches(' ');
    }
    if is_block_header(item) {
        return dash;
    }
    value_after_key(item)
        .is_some_and(is_block_header)
        .then(|| line.len() - item.len())
}

/// Attempt to auto-fix workflow content
///
/// Text inside a block scalar (`run: |`, `script: >-`, `- |`) is script text, not workflow keys: those lines are
/// copied unchanged, with no fix and no warning, even when one starts with `uses:` or `image:`. A block scalar
/// ends at the first line that is not blank and not indented more than its key. A plain multi-line value with no
/// `|` or `>` is not recognised, nor an opener with an anchor or a tag in front of the `|`.
pub fn fix_content(content: &str) -> FixResult {
    let mut changes = Vec::new();
    let mut lines = Vec::new();
    let mut warnings = Vec::new();
    let mut fixed = 0;
    // the column a block scalar's content must be indented beyond, while inside one
    let mut block_column: Option<usize> = None;

    // Build a lookup map for known actions
    let action_map: HashMap<&str, &str> = KNOWN_ACTIONS.iter().cloned().collect();
    // Build a lookup map for known Docker images
    let docker_map: HashMap<&str, &str> = KNOWN_DOCKER_IMAGES.iter().cloned().collect();

    for written in content.lines() {
        // a byte order mark in front of the first line stays where it is
        let line = crate::lines::without_mark(written);
        let mark = &written[..written.len() - line.len()];
        if let Some(column) = block_column {
            if line.trim().is_empty() || leading_spaces(line) > column {
                changes.push(written.to_string());
                lines.push(written.to_string());
                continue;
            }
        }
        // a line that ends the block is checked like any other, and may open the next one
        block_column = block_scalar_column(line);

        let trimmed = line.trim_start();
        let indent = line.len() - line.trim_start().len();

        // Check for unpinned action references
        let uses_stripped = trimmed.strip_prefix("- ").unwrap_or(trimmed);
        if uses_stripped.starts_with("uses:") {
            let uses_value = uses_stripped
                .trim_start_matches("uses:")
                .trim()
                .trim_matches('"')
                .trim_matches('\'');

            if !uses_value.contains('@')
                && !uses_value.contains(':')
                && !crate::auditors::pinning::in_same_repository(uses_value)
            {
                if let Some(pinned) = action_map.get(uses_value) {
                    // keep the list dash of `- uses:`, or the file stops being valid YAML
                    let dash = if trimmed.starts_with("- ") { "- " } else { "" };
                    let new_line = format!("{mark}{}{}uses: {}", " ".repeat(indent), dash, pinned);
                    changes.push(new_line.clone());
                    lines.push(new_line);
                    fixed += 1;
                    continue;
                } else {
                    let warning = format!("Unknown action (no auto-fix available): {}", uses_value);
                    changes.push(format!("  ⚠️  {}", warning));
                    warnings.push(warning);
                    // The line itself stays; `changes` also lists it, after the warning.
                    changes.push(written.to_string());
                    lines.push(written.to_string());
                    continue;
                }
            }
        }

        // Check for Docker :latest tags in `image:` lines and in the one-line form `container: node:latest`
        let docker_key = ["- image:", "image:", "container:"]
            .into_iter()
            .find(|k| trimmed.starts_with(k));
        if let Some(key) = docker_key {
            let image_val = trimmed[key.len()..]
                .trim()
                .trim_matches('"')
                .trim_matches('\'');
            if let Some(pinned) = docker_map.get(image_val) {
                let new_line = format!("{mark}{}{} {}", " ".repeat(indent), key, pinned);
                changes.push(new_line.clone());
                lines.push(new_line);
                fixed += 1;
                continue;
            }
        }

        changes.push(written.to_string());
        lines.push(written.to_string());
    }

    FixResult {
        fixed,
        changes,
        lines,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn test_fix_unpinned_action() {
        let input = r#"name: CI
on: push
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout
      - uses: actions/setup-node
"#;
        let result = fix_content(input);
        assert_eq!(result.fixed, 2);
        assert!(result
            .changes
            .iter()
            .any(|c| c.contains("actions/checkout@v7")));
        assert!(result
            .changes
            .iter()
            .any(|c| c.contains("actions/setup-node@v7")));
    }

    #[test]
    fn fixed_output_is_still_valid_yaml_with_list_items_intact() {
        let input = "name: CI\non: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    container: node:latest\n    steps:\n      - uses: actions/checkout\n      - uses: actions/setup-node\n        with:\n          node-version: 24\n      - run: echo hi\n";
        let result = fix_content(input);
        assert_eq!(result.fixed, 3);
        let out = result.changes.join("\n");
        assert!(
            out.contains("      - uses: actions/checkout@v7"),
            "dash lost:\n{out}"
        );
        assert!(out.contains("      - uses: actions/setup-node@v7"));
        assert!(out.contains("    container: node:24-alpine"));
        let doc: serde_yaml::Value = serde_yaml::from_str(&out).expect("fixed file must parse");
        let steps = doc["jobs"]["build"]["steps"]
            .as_sequence()
            .expect("steps stay a list");
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0]["uses"], "actions/checkout@v7");
        assert_eq!(steps[1]["with"]["node-version"], 24);
    }

    #[test]
    fn fix_file_writes_a_file_the_linter_can_still_read() {
        let dir = std::env::temp_dir().join(format!("pipechecker_fix_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ci.yml");
        std::fs::write(
            &path,
            "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout\n      - run: echo hi\n",
        )
        .unwrap();
        let r = fix_file(path.to_str().unwrap(), false).unwrap();
        assert_eq!(r.fixed, 1);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with('\n'));
        assert!(crate::audit_content(&text, crate::AuditOptions::default()).is_ok());
    }

    #[test]
    fn test_skip_already_pinned() {
        let input = r#"      - uses: actions/checkout@v7
"#;
        let result = fix_content(input);
        assert_eq!(result.fixed, 0);
    }

    #[test]
    fn test_skip_local_actions() {
        let input = r#"      - uses: ./scripts/my-action
"#;
        let result = fix_content(input);
        assert_eq!(result.fixed, 0);
    }

    #[test]
    fn a_same_repository_reference_is_not_reported_as_an_unknown_action() {
        // GitHub's `$/path` form, like `./path`, names an action in the same repository and takes no version
        for input in [
            "      - uses: $/.github/actions/setup\n",
            "      - uses: ./.github/actions/setup\n",
        ] {
            let result = fix_content(input);
            assert_eq!(result.fixed, 0, "{input}");
            assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        }
    }

    #[test]
    fn test_fix_docker_latest() {
        let input = r#"name: CI
on: push
jobs:
  build:
    container:
      image: node:latest
    services:
      db:
        image: postgres:latest
"#;
        let result = fix_content(input);
        assert_eq!(result.fixed, 2);
        assert!(result.changes.iter().any(|c| c.contains("node:24-alpine")));
        assert!(result
            .changes
            .iter()
            .any(|c| c.contains("postgres:16-alpine")));
    }

    #[test]
    fn test_skip_already_pinned_docker() {
        let input = r#"    container:
      image: node:24-alpine
"#;
        let result = fix_content(input);
        assert_eq!(result.fixed, 0);
    }

    #[test]
    fn an_unknown_action_line_survives_a_fix_that_changes_other_lines() {
        let input = "on: push\njobs:\n  b:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout\n      - uses: some/unknown\n      - run: echo hi\n";
        let result = fix_content(input);
        assert_eq!(result.fixed, 1);
        assert!(result.changes.iter().any(|c| c.contains("Unknown action")));
        let text = fixed_text(input, &result);
        assert_eq!(
            text,
            "on: push\njobs:\n  b:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v7\n      - uses: some/unknown\n      - run: echo hi\n"
        );
    }

    #[test]
    fn fixed_text_is_what_fix_file_writes() {
        let dir =
            std::env::temp_dir().join(format!("pipechecker_fixed_text_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ci.yml");
        let input = "on: push\njobs:\n  a:\n    container: node:latest\n    steps:\n      - uses: actions/checkout\n      - uses: some/unknown\n";
        std::fs::write(&path, input).unwrap();
        let expected = fixed_text(input, &fix_content(input));
        fix_file(path.to_str().unwrap(), false).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crlf_file_keeps_its_line_endings_and_only_the_fixed_line_changes() {
        let input = "on: push\r\njobs:\r\n  b:\r\n    runs-on: ubuntu-latest\r\n    steps:\r\n      - uses: actions/checkout\r\n      - run: echo hi\r\n";
        let result = fix_content(input);
        assert_eq!(result.fixed, 1);
        assert_eq!(
            fixed_text(input, &result),
            input.replace("actions/checkout", "actions/checkout@v7")
        );
    }

    #[test]
    fn changed_lines_lists_only_what_the_fix_rewrites() {
        let src = "jobs:\n  build:\n    env:\n      DB_PASSWORD: value-that-must-not-print\n    steps:\n      - uses: actions/checkout\n      - uses: unknown-org/unknown-action\n";
        let r = fix_content(src);
        let changed = changed_lines(src, &r);
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].0, 6);
        assert!(changed[0].1.starts_with("- uses: actions/checkout@"));
        assert_eq!(
            r.warnings,
            ["Unknown action (no auto-fix available): unknown-org/unknown-action"]
        );
    }

    #[test]
    fn a_file_line_that_looks_like_a_warning_is_neither_a_warning_nor_dropped() {
        let src = "jobs:\n  build:\n    steps:\n      - uses: actions/checkout\n      - run: |\n          ⚠️ deploy value-that-must-not-print\n";
        let r = fix_content(src);
        assert!(r.warnings.is_empty());
        let changed = changed_lines(src, &r);
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].0, 4);
        assert!(changed[0].1.starts_with("- uses: actions/checkout@"));
        let text = fixed_text(src, &r);
        assert!(text.contains("\n          ⚠️ deploy value-that-must-not-print\n"));
        assert!(text.contains("- uses: actions/checkout@"));
    }

    #[test]
    fn fix_file_writes_when_a_file_line_looks_like_a_warning() {
        let dir =
            std::env::temp_dir().join(format!("pipechecker_warn_lookalike_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ci.yml");
        let input = "jobs:\n  a:\n    steps:\n      - uses: actions/checkout\n      - run: |\n          ⚠️ deploy value-that-must-not-print\n";
        std::fs::write(&path, input).unwrap();
        fix_file(path.to_str().unwrap(), false).unwrap();
        let after = std::fs::read_to_string(&path).unwrap();
        assert!(after.contains("- uses: actions/checkout@"), "{after}");
        assert!(
            after.contains("          ⚠️ deploy value-that-must-not-print\n"),
            "{after}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fix_source_returns_the_text_it_read_from_before_the_write() {
        let dir =
            std::env::temp_dir().join(format!("pipechecker_fix_source_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ci.yml");
        let input = "steps:\n  - uses: actions/checkout\n";
        std::fs::write(&path, input).unwrap();
        let (before, result) = fix_source(path.to_str().unwrap(), false).unwrap();
        assert_eq!(before, input);
        assert_eq!(changed_lines(&before, &result).len(), 1);
        assert_ne!(std::fs::read_to_string(&path).unwrap(), input);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn changed_lines_keeps_real_line_numbers_with_crlf_and_no_final_newline() {
        let src = "jobs:\r\n  build:\r\n    steps:\r\n      - uses: actions/checkout";
        let r = fix_content(src);
        assert_eq!(
            changed_lines(src, &r)
                .iter()
                .map(|c| c.0)
                .collect::<Vec<_>>(),
            [4]
        );
    }

    fn changed_numbers(src: &str) -> Vec<usize> {
        changed_lines(src, &fix_content(src))
            .iter()
            .map(|c| c.0)
            .collect()
    }

    #[test]
    fn text_inside_a_block_scalar_is_never_fixed_or_reported() {
        let src = "jobs:\n  build:\n    steps:\n      - run: |\n          uses: actions/checkout\n          image: node:latest\n          uses: unknown-org/unknown-action\n\n          container: node:latest\n        env:\n          A: b\n      - uses: actions/checkout\n";
        let r = fix_content(src);
        assert_eq!(r.fixed, 1);
        assert!(r.warnings.is_empty());
        assert_eq!(
            changed_lines(src, &r)
                .iter()
                .map(|c| c.0)
                .collect::<Vec<_>>(),
            [12]
        );
    }

    #[test]
    fn block_scalar_forms_are_all_recognised() {
        for opener in [
            "run: |",
            "run: >",
            "run: |-",
            "run: >+",
            "run: |2",
            "run: |-2",
            "run: |2-",
            "run: | # note",
            "script: |",
            "\"run\": |",
            "'run': >-",
        ] {
            let src =
                format!("job:\n  {opener}\n    uses: actions/checkout\n  image: node:latest\n");
            let r = fix_content(&src);
            assert_eq!(r.fixed, 1, "{opener}");
            assert_eq!(
                changed_lines(&src, &r)
                    .iter()
                    .map(|c| c.0)
                    .collect::<Vec<_>>(),
                [4],
                "{opener}"
            );
        }
    }

    #[test]
    fn a_value_that_only_contains_a_pipe_does_not_open_a_block() {
        let src = "steps:\n  - run: echo a | cat\n  - uses: actions/checkout\n";
        assert_eq!(
            changed_lines(src, &fix_content(src))
                .iter()
                .map(|c| c.0)
                .collect::<Vec<_>>(),
            [3]
        );
    }

    #[test]
    fn lines_that_look_almost_like_an_opener_do_not_open_a_block() {
        for opener in [
            "run: |x",
            "run: |--",
            "run: |22",
            "run: |# glued",
            "run: | text",
            "run: \"|\"",
            "run: echo |",
            "# run: |",
        ] {
            let src = format!("job:\n  {opener}\n    uses: actions/checkout\n");
            assert_eq!(changed_numbers(&src), [3], "{opener}");
        }
    }

    #[test]
    fn a_list_item_that_is_itself_a_block_scalar_is_script_text() {
        let src = "job:\n  script:\n    - |\n      uses: actions/checkout\n      image: node:latest\n\n      container: node:latest\n    - >-\n      uses: actions/checkout\n  image: node:latest\n";
        let r = fix_content(src);
        assert!(r.warnings.is_empty());
        assert_eq!(r.fixed, 1);
        assert_eq!(changed_numbers(src), [10]);
        // a `- |` item ends at the next `-` of the same list
        let src = "script:\n  - |\n    echo one\n  - uses: actions/checkout\n";
        assert_eq!(changed_numbers(src), [4]);
    }

    #[test]
    fn a_block_scalar_in_a_nested_list_is_recognised_too() {
        // `- - |`: the script text is content, and the next `-` of the inner list ends it
        let src = "script:\n  - - |\n      uses: actions/checkout\n      image: node:latest\n    - uses: actions/checkout\n";
        let r = fix_content(src);
        assert!(r.warnings.is_empty());
        assert_eq!(changed_numbers(src), [5]);
        // `- - run: |`: the key sits after both dashes, so a sibling key at that column is not content
        let src = "a:\n  - - run: |\n        x\n      uses: actions/checkout\n";
        assert_eq!(changed_numbers(src), [4]);
        assert_eq!(block_scalar_column("  - - |"), Some(4));
        assert_eq!(block_scalar_column("  - - run: |"), Some(6));
    }

    #[test]
    fn a_block_ends_at_a_line_that_is_not_indented_more_than_its_key() {
        // an empty block, a block followed by a sibling key, and a block followed by the next list item
        for src in [
            "steps:\n  - run: |\n  - uses: actions/checkout\n",
            "steps:\n  - run: |\n      echo a\n    uses: actions/checkout\n",
            "steps:\n  - run: |\n      echo a\n  - uses: actions/checkout\n",
            "steps:\n  - run: |\n\n\n  - uses: actions/checkout\n",
        ] {
            assert_eq!(
                changed_numbers(src).len(),
                1,
                "the line after the block is a key again:\n{src}"
            );
            assert_eq!(fix_content(src).fixed, 1, "{src}");
        }
        // a key at the same indent as the opener is a sibling, and the one after a `- key: |` opener is too
        let src = "a:\n  run: |\n    x: y\n  uses: actions/checkout\n";
        assert_eq!(changed_numbers(src), [4]);
    }

    #[test]
    fn an_opener_inside_a_block_is_content_and_does_not_end_it_early() {
        let src = "steps:\n  - run: |\n      first: |\n        uses: actions/checkout\n      second: >\n      uses: actions/checkout\n  - uses: actions/checkout\n";
        let r = fix_content(src);
        assert_eq!(r.fixed, 1);
        assert!(r.warnings.is_empty());
        assert_eq!(changed_numbers(src), [7]);
    }

    #[test]
    fn a_block_scalar_at_the_end_of_the_file_is_fine() {
        for src in [
            "steps:\n  - uses: actions/checkout\n  - run: |",
            "steps:\n  - uses: actions/checkout\n  - run: |\n",
            "steps:\n  - uses: actions/checkout\n  - run: |\n      uses: actions/checkout",
            "steps:\n  - uses: actions/checkout\n  - run: |\n      uses: actions/checkout\n\n",
        ] {
            let r = fix_content(src);
            assert_eq!(r.fixed, 1, "{src:?}");
            assert_eq!(r.lines.len(), src.lines().count(), "{src:?}");
            assert_eq!(changed_numbers(src), [2], "{src:?}");
        }
    }

    #[test]
    fn a_crlf_file_with_a_block_scalar_keeps_the_script_text_and_its_endings() {
        let src = "jobs:\r\n  b:\r\n    steps:\r\n      - run: |\r\n          uses: actions/checkout\r\n          image: node:latest\r\n\r\n      - uses: actions/checkout\r\n";
        let r = fix_content(src);
        assert_eq!(r.fixed, 1);
        assert!(r.warnings.is_empty());
        assert_eq!(
            fixed_text(src, &r),
            "jobs:\r\n  b:\r\n    steps:\r\n      - run: |\r\n          uses: actions/checkout\r\n          image: node:latest\r\n\r\n      - uses: actions/checkout@v7\r\n"
        );
        // a `\r` left at the end of the opener line does not stop it being recognised
        assert_eq!(block_scalar_column("      - run: |\r"), Some(8));
        assert_eq!(block_scalar_column("  run: >-  \r"), Some(2));
        assert_eq!(block_scalar_column("    - |\r"), Some(4));
    }

    #[test]
    fn a_block_scalar_with_extra_spaces_after_the_list_dash_ends_at_its_key_column() {
        // the key starts at column 6, so `image:` at column 6 is a sibling key, not script text
        let src = "steps:\n  -   run: |\n        uses: actions/checkout\n      image: node:latest\n  - uses: actions/checkout\n";
        assert_eq!(changed_numbers(src), [4, 5]);
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            failure_persistence: None,
            ..ProptestConfig::default()
        })]

        #[test]
        fn only_lines_outside_a_block_scalar_are_ever_changed(
            steps in proptest::collection::vec(
                (any::<bool>(), proptest::collection::vec(0usize..4, 0..4)),
                0..8,
            )
        ) {
            let mut text = String::from("jobs:\n  b:\n    steps:\n");
            let mut in_block = vec![false; 3];
            for (block, content) in &steps {
                if *block {
                    text.push_str("      - run: |\n");
                    in_block.push(false);
                    for kind in content {
                        text.push_str(match kind {
                            0 => "          uses: actions/checkout\n",
                            1 => "          image: node:latest\n",
                            2 => "\n",
                            _ => "          uses: unknown-org/unknown-action\n",
                        });
                        in_block.push(true);
                    }
                } else {
                    text.push_str("      - uses: actions/checkout\n");
                    in_block.push(false);
                }
            }
            let r = fix_content(&text);
            let outside = steps.iter().filter(|(block, _)| !block).count();
            prop_assert_eq!(r.lines.len(), text.lines().count());
            prop_assert_eq!(r.fixed, outside);
            prop_assert!(r.warnings.is_empty());
            let changed: Vec<usize> = changed_lines(&text, &r).iter().map(|c| c.0).collect();
            prop_assert_eq!(changed.len(), outside);
            for line in changed {
                prop_assert!(!in_block[line - 1], "line {} is inside a block", line);
            }
        }
    }

    /// A commit pin of `dtolnay/rust-toolchain` needs a `toolchain:` input that the fixer cannot add, and `@stable` is a
    /// branch (PC031), so the action is left alone and `--fix` says so.
    #[test]
    fn a_bare_rust_toolchain_is_left_alone_with_a_warning() {
        let input = "steps:\n  - uses: dtolnay/rust-toolchain\n";
        let result = fix_content(input);
        assert_eq!(result.fixed, 0);
        assert_eq!(fixed_text(input, &result), input);
        assert_eq!(
            result.warnings,
            ["Unknown action (no auto-fix available): dtolnay/rust-toolchain"]
        );
    }

    /// `--fix` must not write a pin that the linter then flags as PC031 (an action that follows a branch). The
    /// real audit runs on a one-step workflow for every target in the table, not a lookup in a list of branch names.
    #[test]
    fn no_pin_in_the_table_follows_a_branch() {
        let mut flagged = Vec::new();
        for (name, target) in KNOWN_ACTIONS {
            let yaml = format!(
                "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: {target}\n"
            );
            let result = crate::audit_content(&yaml, crate::AuditOptions::default()).unwrap();
            if result
                .issues
                .iter()
                .any(|i| i.rule_code == Some(crate::rule_codes::MOVING_ACTION_REF))
            {
                flagged.push(format!("{name} -> {target}"));
            }
        }
        assert!(
            flagged.is_empty(),
            "`--fix` writes a pin the linter flags as PC031: {flagged:?}"
        );
    }

    #[test]
    fn blank_lines_at_the_end_and_a_missing_final_newline_are_kept() {
        let blank = "steps:\n  - uses: actions/checkout\n\n";
        assert_eq!(
            fixed_text(blank, &fix_content(blank)),
            "steps:\n  - uses: actions/checkout@v7\n\n"
        );
        let bare = "steps:\n  - uses: actions/checkout";
        assert_eq!(
            fixed_text(bare, &fix_content(bare)),
            "steps:\n  - uses: actions/checkout@v7"
        );
        let mixed = "a: 1\r\nb: 2\n  - uses: actions/checkout\r\n";
        assert_eq!(
            fixed_text(mixed, &fix_content(mixed)),
            "a: 1\r\nb: 2\n  - uses: actions/checkout@v7\r\n"
        );
    }

    /// A new folder under the temporary folder, and how many files it holds.
    fn folder(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pipechecker_replace_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_new_file_can_be_written() {
        let dir = folder("new");
        replace_file(&dir.join("new.json"), "text").unwrap();
        assert_eq!(fs::read_to_string(dir.join("new.json")).unwrap(), "text");
        assert_eq!(names(&dir), ["new.json"]);
        assert!(replace_file(&dir.join("no/such/folder.json"), "text").is_err());
    }

    #[test]
    fn a_second_fix_changes_nothing() {
        let dir = folder("twice");
        let file = dir.join("ci.yml");
        fs::write(&file, "steps:\n  - uses: actions/checkout\n").unwrap();
        let path = file.to_str().unwrap();
        assert_eq!(fix_file(path, false).unwrap().fixed, 1);
        let once = fs::read_to_string(&file).unwrap();
        assert_eq!(fix_file(path, false).unwrap().fixed, 0);
        assert_eq!(fs::read_to_string(&file).unwrap(), once);
        assert_eq!(names(&dir), ["ci.yml"]);
    }

    /// The old text is never cut short: whoever has the file open still reads all of it.
    #[cfg(unix)]
    #[test]
    fn a_file_is_replaced_in_one_step() {
        use std::io::Read;
        let dir = folder("step");
        let file = dir.join("ci.yml");
        fs::write(&file, "old").unwrap();
        let mut open = fs::File::open(&file).unwrap();
        replace_file(&file, "new text").unwrap();
        let mut seen = String::new();
        open.read_to_string(&mut seen).unwrap();
        assert_eq!(seen, "old");
        assert_eq!(fs::read_to_string(&file).unwrap(), "new text");
        assert_eq!(names(&dir), ["ci.yml"]);
    }

    #[cfg(unix)]
    #[test]
    fn nobody_else_can_read_the_file_that_is_being_written() {
        use std::os::unix::fs::PermissionsExt;
        let new = create_private(&folder("private").join("new.tmp")).unwrap();
        let mode = new.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "{mode:o}");
    }

    /// Network drives on macOS answer a sync with error 45, "not supported". The text is written all the same.
    #[cfg(unix)]
    #[test]
    fn a_drive_that_cannot_sync_is_no_failed_save() {
        let excused = |code| cannot_sync(&io::Error::from_raw_os_error(code));
        assert!(excused(45) && excused(25) && excused(22));
        // a disk that is full or broken did lose the text
        assert!(!excused(28) && !excused(5));
    }

    /// Only the sync may fail with "not supported". A write that stops half-way with it has lost text.
    #[cfg(unix)]
    #[test]
    fn a_write_that_stops_half_way_is_always_an_error() {
        struct Stops(i32);
        impl Write for Stops {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::from_raw_os_error(self.0))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let refused = |code| Err(io::Error::from_raw_os_error(code));
        for code in [22, 25, 45] {
            assert!(
                write_synced(&mut Stops(code), "text", |_| Ok(())).is_err(),
                "{code}"
            );
            let mut held = Vec::new();
            assert!(
                write_synced(&mut held, "text", |_| refused(code)).is_ok(),
                "{code}"
            );
            assert_eq!(held, b"text");
        }
        assert!(write_synced(&mut Vec::new(), "text", |_| refused(28)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn replace_file_keeps_the_mode() {
        use std::os::unix::fs::PermissionsExt;
        let file = folder("mode").join("ci.yml");
        fs::write(&file, "old").unwrap();
        for mode in [0o755, 0o600, 0o664] {
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            replace_file(&file, "new").unwrap();
            let now = fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(now & 0o777, mode, "{mode:o}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_file_is_not_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("readonly");
        let file = dir.join("ci.yml");
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
        // root may write to any file, so there is nothing to refuse
        if fs::OpenOptions::new().write(true).open(&file).is_ok() {
            return;
        }
        assert!(replace_file(&file, "new").is_err());
        assert_eq!(fs::read_to_string(&file).unwrap(), "old");
        assert_eq!(names(&dir), ["ci.yml"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_stays_a_symlink() {
        let dir = folder("link");
        fs::create_dir(dir.join("real")).unwrap();
        fs::write(dir.join("real/ci.yml"), "old").unwrap();
        for (link, to) in [("ci.yml", "real/ci.yml"), ("dangling.yml", "real/new.yml")] {
            std::os::unix::fs::symlink(to, dir.join(link)).unwrap();
            replace_file(&dir.join(link), "new").unwrap();
            let kind = fs::symlink_metadata(dir.join(link)).unwrap().file_type();
            assert!(kind.is_symlink(), "{link}");
            assert_eq!(fs::read_to_string(dir.join(to)).unwrap(), "new", "{link}");
        }
        assert_eq!(names(&dir.join("real")), ["ci.yml", "new.yml"]);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_with_two_names_keeps_both() {
        let dir = folder("hard");
        fs::write(dir.join("ci.yml"), "old").unwrap();
        fs::hard_link(dir.join("ci.yml"), dir.join("same.yml")).unwrap();
        replace_file(&dir.join("ci.yml"), "new").unwrap();
        assert_eq!(fs::read_to_string(dir.join("same.yml")).unwrap(), "new");
    }

    /// A folder nobody may add files to still lets its files be changed, as before.
    #[cfg(unix)]
    #[test]
    fn a_file_in_a_locked_folder_is_written_directly() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("locked");
        let file = dir.join("ci.yml");
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).unwrap();
        let written = replace_file(&file, "new");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        written.unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "new");
    }

    #[test]
    fn no_temporary_file_is_left_after_an_error() {
        let dir = folder("error");
        fs::create_dir(dir.join("ci.yml")).unwrap();
        assert!(replace_file(&dir.join("ci.yml"), "new").is_err());
        assert_eq!(names(&dir), ["ci.yml"]);
        assert_eq!(names(&dir.join("ci.yml")), [""; 0]);
    }
}
