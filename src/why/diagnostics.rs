//! Recognize direct diagnostics before asking the linear classifier to guess.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::{Regex, RegexSet, RegexSetBuilder};

use super::{ascii_nocase, model};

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

// These signatures identify a cause more precisely than a phase or wrapper failure.
const SPECIFIC_KINDS: [&str; 8] = [
    "other",
    "network",
    "timeout",
    "permission",
    "dependency",
    "lint",
    "build",
    "test",
];
static SPECIFIC: LazyLock<RegexSet> = LazyLock::new(|| {
    let rules: BTreeMap<String, Vec<String>> =
        serde_json::from_str(include_str!("../ml/why_specific_diagnostics.json"))
            .expect("embedded cause table is valid JSON");
    RegexSetBuilder::new(SPECIFIC_KINDS.iter().map(|kind| rules[*kind].join("|")))
        .case_insensitive(true)
        .multi_line(true)
        .build()
        .expect("embedded cause patterns are valid")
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
        (r"^(?:cargo test|go test|dotnet test|mix test|ctest|pytest|rspec|python[0-9]* -m pytest|(?:npm|pnpm|yarn|bun) (?:run )?test|(?:npx )?(?:vitest|jest|playwright test))(?: |$)", "test"),
        (r"^(?:cargo (?:fmt|clippy)|dart (?:format|analyze)|flutter analyze|(?:npx |pnpm exec )?(?:eslint|prettier|ruff|golangci-lint|yamllint|shellcheck)|(?:npm|pnpm|yarn|bun) (?:run )?(?:lint|format(?::check)?)|git diff (?:--stat )?--exit-code)(?: |$)", "lint"),
    ]
    .map(|(pattern, kind)| (ascii_nocase(pattern), kind))
});

/// Resolve a single failed GitHub step when the workflow includes section markers.
/// Indices refer to the original log, including its command and environment echo.
struct Step {
    command: usize,
    output: usize,
    end: usize,
    annotated: bool,
    terminated: bool,
}

fn first_failed_step(raw: &str, lines: &[String]) -> Option<Step> {
    let mut step: Option<Step> = None;
    let mut annotated = None;
    for ((i, line), original) in lines.iter().enumerate().zip(raw.split('\n')) {
        let starts_step = line.starts_with("Run ") && original.contains("##[group]Run ");
        if starts_step || line == "Post job cleanup." {
            if let Some(mut finished) = step.take().filter(|step| step.annotated) {
                finished.end = i;
                annotated = Some(finished);
            }
        }
        if starts_step {
            step = Some(Step {
                command: i,
                output: i + 1,
                end: i + 1,
                annotated: false,
                terminated: false,
            });
        } else if let Some(current) = &mut step {
            if line.is_empty()
                && original.contains("##[endgroup]")
                && current.output == current.command + 1
            {
                current.output = i + 1;
            }
            let action_end = line.starts_with("##[end-action ");
            if RUN_FAILED.is_match(line) || (action_end && line.contains(";conclusion=failure;")) {
                let continued = lines.get(i + 1).is_some_and(|next| {
                    next.starts_with("##[end-action ") && next.contains(";conclusion=success;")
                });
                if !continued {
                    current.end = i;
                    current.terminated = true;
                    return step;
                }
            }
            if action_end {
                step = None;
            } else if line.starts_with("##[error]") {
                current.annotated = true;
            }
        }
    }
    if let Some(mut finished) = step.filter(|step| step.annotated) {
        finished.end = lines.len();
        annotated = Some(finished);
    }
    annotated
}

fn cause(text: &str) -> Option<(&'static str, &RegexSet, usize)> {
    let general = DIAGNOSTICS.matches(text);
    if let Some(index) = SPECIFIC.matches(text).iter().next() {
        let kind = SPECIFIC_KINDS[index];
        // An install, build or test wrapper can report failure after a transport
        // or access error, including the transport signatures in the general table.
        if kind == "dependency" {
            if let Some(cause) = general
                .iter()
                .find(|&i| matches!(model::META.kinds[i].as_str(), "network" | "permission"))
            {
                return Some((model::META.kinds[cause].as_str(), &DIAGNOSTICS, cause));
            }
        }
        return Some((kind, &SPECIFIC, index));
    }
    let index = general.iter().next()?;
    Some((model::META.kinds[index].as_str(), &DIAGNOSTICS, index))
}

pub(super) fn classify(
    raw: &str,
    lines: &[String],
    excerpt: &str,
) -> Option<(&'static str, Option<usize>)> {
    if let Some(step) = first_failed_step(raw, lines) {
        const WINDOW: usize = 1200;
        // Include the start and end of long steps: setup errors and summaries tend
        // to appear there. Omit the generic exit footer and the echoed script.
        let tail = step.end.saturating_sub(WINDOW).max(step.output);
        let head = (step.output + WINDOW).min(tail);
        let window: Vec<_> = (step.output..head)
            .chain(tail..step.end)
            .map(|i| (i, lines[i].chars().take(400).collect::<String>()))
            .collect();
        let text = window
            .iter()
            .map(|(_, line)| line.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        if let Some((kind, set, index)) = cause(&text) {
            let evidence = window
                .iter()
                .rev()
                .find(|(_, line)| set.matches(line).matched(index));
            return Some((kind, evidence.map(|(i, _)| *i)));
        }
        if !step.terminated {
            return None;
        }
        let command = &lines[step.command]["Run ".len()..];
        if let Some(kind) = COMMANDS
            .iter()
            .find_map(|(pattern, kind)| pattern.is_match(command).then_some(*kind))
        {
            return Some((kind, Some(step.command)));
        }
        return job_kind(lines).map(|kind| (kind, Some(step.end)));
    }
    cause(excerpt).map(|(kind, _, _)| (kind, None)).or_else(|| {
        // Use the job name only when Actions recorded a failure without a step boundary.
        if lines.iter().any(|line| RUN_FAILED.is_match(line)) {
            return job_kind(lines).map(|kind| (kind, None));
        }
        None
    })
}

fn job_kind(lines: &[String]) -> Option<&'static str> {
    let name = lines
        .iter()
        .find_map(|line| line.strip_prefix("Complete job name: "))?;
    JOB_KIND
        .iter()
        .find_map(|(pattern, kind)| pattern.is_match(name).then_some(*kind))
}
