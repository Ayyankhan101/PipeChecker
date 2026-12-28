//! Auto-fix module - applies automatic fixes to workflow files
//!
//! Currently supported fixes:
//! - Pin unpinned GitHub Actions to their latest known SHA/version

use std::collections::HashMap;
use std::fs;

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
    ("dtolnay/rust-toolchain", "dtolnay/rust-toolchain@stable"),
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
        fs::write(path, fixed_text(&content, &result))?;
    }

    Ok((content, result))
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
            (strip(old) != new).then(|| (i + 1, new.trim_start().to_string()))
        })
        .collect()
}

/// Attempt to auto-fix workflow content
pub fn fix_content(content: &str) -> FixResult {
    let mut changes = Vec::new();
    let mut lines = Vec::new();
    let mut warnings = Vec::new();
    let mut fixed = 0;

    // Build a lookup map for known actions
    let action_map: HashMap<&str, &str> = KNOWN_ACTIONS.iter().cloned().collect();
    // Build a lookup map for known Docker images
    let docker_map: HashMap<&str, &str> = KNOWN_DOCKER_IMAGES.iter().cloned().collect();

    for line in content.lines() {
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
                && !uses_value.starts_with("./")
            {
                if let Some(pinned) = action_map.get(uses_value) {
                    // keep the list dash of `- uses:`, or the file stops being valid YAML
                    let dash = if trimmed.starts_with("- ") { "- " } else { "" };
                    let new_line = format!("{}{}uses: {}", " ".repeat(indent), dash, pinned);
                    changes.push(new_line.clone());
                    lines.push(new_line);
                    fixed += 1;
                    continue;
                } else {
                    let warning = format!("Unknown action (no auto-fix available): {}", uses_value);
                    changes.push(format!("  ⚠️  {}", warning));
                    warnings.push(warning);
                    // The line itself stays; `changes` also lists it, after the warning.
                    changes.push(line.to_string());
                    lines.push(line.to_string());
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
                let new_line = format!("{}{} {}", " ".repeat(indent), key, pinned);
                changes.push(new_line.clone());
                lines.push(new_line);
                fixed += 1;
                continue;
            }
        }

        changes.push(line.to_string());
        lines.push(line.to_string());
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
}
