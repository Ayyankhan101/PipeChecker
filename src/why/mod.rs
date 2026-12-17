//! `pipechecker why`: which lines of a CI log show the failure, and what kind of failure it is.

pub mod clean;

use std::collections::BTreeSet;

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
    /// The model's probability for `kind`; absent when the keyword table answered.
    pub confidence: Option<f32>,
    pub unsure: bool,
    /// The next likeliest kind, given when unsure.
    pub second: Option<String>,
    /// (1-based line number in the input, text)
    pub lines: Vec<(usize, String)>,
    pub hint: String,
}

#[derive(Deserialize)]
struct KeywordFile {
    order: Vec<String>,
    hints: std::collections::BTreeMap<String, String>,
    rules: std::collections::BTreeMap<String, Vec<String>>,
}

fn keywords() -> KeywordFile {
    serde_json::from_str(include_str!("../ml/why_keywords.json"))
        .expect("embedded keyword table is valid JSON")
}

fn nocase(pattern: &str) -> Regex {
    RegexBuilder::new(pattern)
        .case_insensitive(true)
        .build()
        .expect("built-in pattern")
}

fn cut(line: &str) -> String {
    line.chars().take(WIDTH).collect()
}

/// The last lines that look like errors, else simply the last lines. Indices into `lines`, ascending.
pub fn locate_heuristic(lines: &[String]) -> Vec<usize> {
    let error = nocase("error|err!|fail|fatal|exception|denied|timed out|not found");
    let last = |matching: bool| -> Vec<usize> {
        let mut found: Vec<usize> = (0..lines.len())
            .rev()
            .filter(|&i| !lines[i].trim().is_empty())
            .filter(|&i| !matching || error.is_match(&lines[i]))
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

/// The first kind, in the table's order of precedence, with a rule that matches any line.
fn by_keywords(table: &KeywordFile, excerpt: &[String]) -> String {
    table
        .order
        .iter()
        .find(|kind| {
            table.rules[*kind].iter().any(|rule| {
                let rule = nocase(rule);
                excerpt.iter().any(|line| rule.is_match(line))
            })
        })
        .cloned()
        .unwrap_or_else(|| "other".to_string())
}

pub fn explain(raw: &str) -> Explanation {
    let lines = clean::clean(raw);
    let picked = locate_heuristic(&lines);
    let table = keywords();
    let kind = by_keywords(&table, &excerpt(&lines, &picked));
    let hint = if picked.is_empty() {
        "no failing line was found: the log is empty.".to_string()
    } else {
        table.hints[&kind].clone()
    };
    Explanation {
        kind,
        confidence: None,
        unsure: false,
        second: None,
        lines: picked.into_iter().map(|i| (i + 1, cut(&lines[i]))).collect(),
        hint,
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
