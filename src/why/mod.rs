//! `pipechecker why`: which lines of a CI log show the failure, and what kind of failure it is.

pub mod clean;
mod model;

use std::collections::BTreeSet;
use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

/// Lines shown as "the failing lines".
pub const PICKED: usize = 10;
/// Lines of context on each side of a picked line that the classifier also reads.
pub const CONTEXT: usize = 5;
/// Characters kept of any one line.
pub const WIDTH: usize = 200;

#[derive(Debug, Serialize)]
pub struct Explanation {
    pub kind: String,
    /// The model's probability for `kind`; absent for empty or clearly successful logs.
    pub confidence: Option<f32>,
    pub unsure: bool,
    /// The next likeliest kind, given when unsure.
    pub second: Option<String>,
    /// (1-based line number in the input, text)
    pub lines: Vec<(usize, String)>,
    pub hint: String,
}

#[derive(Deserialize)]
struct HintFile {
    hints: std::collections::BTreeMap<String, String>,
}

static HINTS: LazyLock<HintFile> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../ml/why_keywords.json"))
        .expect("embedded keyword table is valid JSON")
});

fn ascii_nocase(pattern: &str) -> Regex {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .unicode(false)
        .build()
        .expect("built-in pattern")
}

fn cut(line: &str) -> String {
    line.chars().take(WIDTH).collect()
}

/// The last lines that look like errors, else simply the last lines. Indices into `lines`, ascending.
pub fn locate_heuristic(lines: &[String]) -> Vec<usize> {
    static ERROR: LazyLock<Regex> = LazyLock::new(|| {
        ascii_nocase("error|err!|fail|fatal|exception|denied|timed out|not found")
    });
    let last = |matching: bool| -> Vec<usize> {
        let mut found: Vec<usize> = (0..lines.len())
            .rev()
            .filter(|&i| !lines[i].trim().is_empty())
            .filter(|&i| !matching || ERROR.is_match(&lines[i]))
            .take(PICKED)
            .collect();
        found.reverse();
        found
    };
    let found = last(true);
    if found.is_empty() {
        last(false)
    } else {
        found
    }
}

/// What every classifier reads: the picked lines with their context, each cut to `WIDTH`.
pub fn excerpt(lines: &[String], picked: &[usize]) -> Vec<String> {
    let wanted: BTreeSet<usize> = picked
        .iter()
        .flat_map(|&i| i.saturating_sub(CONTEXT)..(i + CONTEXT + 1).min(lines.len()))
        .collect();
    wanted.into_iter().map(|i| cut(&lines[i])).collect()
}

pub fn explain(raw: &str) -> Explanation {
    static ZERO_FAILURES: LazyLock<Regex> = LazyLock::new(|| {
        ascii_nocase(
            r"\b(?:(?:0|no)[ \t]+(?:errors?|fails?|failed|failures?)|(?:errors?|fails?|failed|failures?)[ \t]*[:=][ \t]*0)\b",
        )
    });
    static FAILURE: LazyLock<Regex> = LazyLock::new(|| {
        ascii_nocase(
            r"\b(?:errors?|fail(?:ed|ing|ures?)?|fatal|exception|denied|timed out|not found|panic(?:ked)?|segmentation fault|core dumped|killed|ERESOLVE|exit (?:code|status)[: ]+[1-9][0-9]*|HTTP [45][0-9]{2})\b|\berr!",
        )
    });
    static SUCCESS: LazyLock<Regex> = LazyLock::new(|| {
        ascii_nocase(
            r"\b(?:test result: ok|all tests passed|build (?:succeeded|successful)|exit (?:code|status)[: ]+0)\b",
        )
    });

    let lines = clean::clean(raw);
    let picked = locate_heuristic(&lines);
    let text = excerpt(&lines, &picked).join("\n");
    let shown = picked.iter().map(|&i| (i + 1, cut(&lines[i]))).collect();
    let has_failure = FAILURE.is_match(&ZERO_FAILURES.replace_all(&text, ""));
    let ended_in_success = lines
        .iter()
        .rev()
        .map(|line| line.trim())
        .find(|line| !line.is_empty() && !line.eq_ignore_ascii_case("done."))
        .is_some_and(|line| SUCCESS.is_match(line));
    if picked.is_empty() || (!has_failure && ended_in_success) {
        let hint = if picked.is_empty() {
            "no failing line was found: the log is empty."
        } else {
            "no failing line was found in the log excerpt."
        };
        return Explanation {
            kind: "other".to_string(),
            confidence: None,
            unsure: false,
            second: None,
            lines: shown,
            hint: hint.to_string(),
        };
    }

    let scores = model::classify(&text);
    let mut ranked: [usize; model::CLASSES] = std::array::from_fn(|i| i);
    ranked.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    let meta = &*model::META;
    let best = ranked[0];
    let kind = &meta.kinds[best];
    let confidence = scores[best];
    let unsure = !has_failure || confidence < meta.threshold;
    Explanation {
        kind: kind.clone(),
        confidence: Some(confidence),
        unsure,
        second: unsure.then(|| meta.kinds[ranked[1]].clone()),
        lines: shown,
        hint: HINTS.hints[kind].clone(),
    }
}

impl std::fmt::Display for Explanation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match (self.confidence, &self.second) {
            (Some(p), Some(second)) if self.unsure => {
                writeln!(f, "why: unsure ({} {p:.2}, or {second})", self.kind)?
            }
            (Some(p), _) => writeln!(f, "why: {} (confidence {p:.2})", self.kind)?,
            (None, _) => writeln!(f, "why: {}", self.kind)?,
        }
        if !self.lines.is_empty() {
            writeln!(f)?;
        }
        for (number, line) in &self.lines {
            writeln!(f, "  line {number:<5} {line}")?;
        }
        writeln!(f, "\nnext: {}", self.hint)
    }
}
