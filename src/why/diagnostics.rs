//! Recognize direct diagnostics before asking the linear classifier to guess.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::{Regex, RegexSet, RegexSetBuilder};

use super::{ascii_nocase, cut, model};

static DIAGNOSTICS: LazyLock<RegexSet> = LazyLock::new(|| {
    let rules: BTreeMap<String, Vec<String>> =
        serde_json::from_str(include_str!("../ml/why_diagnostics.json"))
            .expect("embedded diagnostic table is valid JSON");
    RegexSetBuilder::new(model::META.kinds.iter().map(|kind| rules[kind].join("|")))
        .case_insensitive(true)
        .multi_line(true)
        .build()
        .expect("embedded diagnostic patterns are valid")
});

static RUN_FAILED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^##\[error\].*(?:completed|failed) with exit code [1-9][0-9]*[. ]*$")
        .expect("built-in failed step pattern")
});

static JOB_KIND: LazyLock<[(Regex, &str); 2]> = LazyLock::new(|| {
    [
        (r"\b(?:lint(?:er|ing|s)?|format(?:ting)?|style|changelog|checkstyle|clippy|static analysis)\b", "lint"),
        (r"\b(?:tests?|testing|e2e|ctest|pytest|vitest)\b", "test"),
    ].map(|(pattern, kind)| (ascii_nocase(pattern), kind))
});

// Command names are used only when GitHub explicitly reports that the step failed.
static COMMANDS: LazyLock<[(Regex, &str); 4]> = LazyLock::new(|| {
    [
        (r"^(?:npm (?:ci|install)|(?:pip[0-9]*|python[0-9]* -m pip|uv pip) install|(?:pnpm|yarn|bun|composer) install|rustup toolchain install)(?: |$)", "dependency"),
        (r"^(?:cargo (?:build|check)|go build|dotnet build|cmake --build|msbuild|(?:npx |pnpm exec )?tsc)(?: |$)", "build"),
        (r"^(?:cargo test|go test|dotnet test|ctest|pytest|rspec|python[0-9]* -m pytest|(?:npm|pnpm|yarn|bun) (?:run )?test|(?:npx )?(?:vitest|jest|playwright test))(?: |$)", "test"),
        (r"^(?:cargo (?:fmt|clippy)|(?:npx |pnpm exec )?(?:eslint|prettier|ruff|golangci-lint|yamllint|shellcheck)|(?:npm|pnpm|yarn|bun) (?:run )?(?:lint|format(?::check)?))(?: |$)", "lint"),
    ]
    .map(|(pattern, kind)| (ascii_nocase(pattern), kind))
});

fn direct(text: &str) -> Option<&'static str> {
    DIAGNOSTICS
        .matches(text)
        .iter()
        .next()
        .map(|index| model::META.kinds[index].as_str())
}

pub(super) fn classify(lines: &[String], excerpt: &str) -> Option<&'static str> {
    let failed = lines.iter().rposition(|line| RUN_FAILED.is_match(line));
    if let Some(end) = failed {
        if let Some(start) = lines[..end]
            .iter()
            .rposition(|line| line.starts_with("Run "))
        {
            let tail = lines[start.max(end.saturating_sub(300))..end]
                .iter()
                .map(|line| cut(line))
                .collect::<Vec<_>>()
                .join("\n");
            let diagnostic = direct(&tail).or_else(|| {
                COMMANDS.iter().find_map(|(pattern, kind)| {
                    pattern.is_match(&lines[start][4..]).then_some(*kind)
                })
            });
            if diagnostic.is_some() {
                return diagnostic;
            }
        }
    }
    direct(excerpt).or_else(|| {
        // Use the named task only when Actions recorded a step failure.
        failed?;
        let name = lines
            .iter()
            .find_map(|line| line.strip_prefix("Complete job name: "))?;
        JOB_KIND
            .iter()
            .find_map(|(pattern, kind)| pattern.is_match(name).then_some(*kind))
    })
}
