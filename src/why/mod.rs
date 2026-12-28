//! `pipechecker why`: which lines of a CI log show the failure, and what kind of failure it is.

pub mod clean;
mod diagnostics;
mod hybrid;
mod model;
#[cfg(feature = "app")]
pub(crate) mod student;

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
// Chosen on the previous GitHub set under the new scoring rule for unanswered logs.
const HYBRID_THRESHOLD: f32 = 0.25;

#[derive(Debug, Serialize)]
pub struct Explanation {
    pub kind: String,
    /// The model's probability for `kind`; absent when no model probability is used.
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

/// Same pattern as `PROGRESS` in `ml/why/features.py`.
const PROGRESS_LINE: &str = r"^\s*(?:downloaded|downloading|compiling|checking|fresh|documenting|installing|installed|updating|unpacking|locking|adding|removing|building|built)\s+[a-z0-9_.@/-]+(?:\s+v?[0-9][a-z0-9_.+-]*)?(?:\s+\([ -(*-~]*\))?\s*$";

/// The last lines that look like errors, else simply the last lines. Indices into `lines`, ascending.
pub fn locate_heuristic(lines: &[String]) -> Vec<usize> {
    static ERROR: LazyLock<Regex> = LazyLock::new(|| {
        ascii_nocase("error|err!|fail|fatal|exception|denied|timed out|not found")
    });
    // A package manager naming a package as it fetches or builds it (`Compiling thiserror v1.0.69`).
    static PROGRESS: LazyLock<Regex> = LazyLock::new(|| ascii_nocase(PROGRESS_LINE));
    let last = |matching: bool| -> Vec<usize> {
        let mut found: Vec<usize> = (0..lines.len())
            .rev()
            .filter(|&i| !lines[i].trim().is_empty())
            .filter(|&i| !matching || (ERROR.is_match(&lines[i]) && !PROGRESS.is_match(&lines[i])))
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

/// Select a classifier or a confidence-threshold control for evaluation.
#[doc(hidden)]
#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Classifier {
    Rules,
    Linear,
    Hybrid,
    LinearAtHybridThreshold,
}

pub fn explain(raw: &str) -> Explanation {
    explain_with(raw, Classifier::Hybrid)
}

#[doc(hidden)]
pub fn training_signals(raw: &str) -> hybrid::Signals {
    let lines = clean::clean(raw);
    let picked = locate_heuristic(&lines);
    let excerpt = excerpt(&lines, &picked).join("\n");
    let step = diagnostics::first_failed_step(raw, &lines);
    let rule = diagnostics::classify(&lines, &excerpt, step.as_ref());
    hybrid::Signals::new(&lines, &excerpt, step.as_ref(), rule)
}

fn failure_in(text: &str) -> bool {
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
    FAILURE.is_match(&ZERO_FAILURES.replace_all(text, ""))
}

fn ended_in_success(lines: &[String]) -> bool {
    static SUCCESS: LazyLock<Regex> = LazyLock::new(|| {
        ascii_nocase(
            r"\b(?:test result: ok|all tests passed|build (?:succeeded|successful)|exit (?:code|status)[: ]+0)\b",
        )
    });
    lines
        .iter()
        .rev()
        .map(|line| line.trim())
        .find(|line| !line.is_empty() && !line.eq_ignore_ascii_case("done."))
        .is_some_and(|line| SUCCESS.is_match(line))
}

static BUILD_SUCCESS: LazyLock<Regex> = LazyLock::new(|| {
    ascii_nocase(r"^(?:build (?:succeeded|successful)\.?|(?:\[info\][ \t]+)?build success)$")
});

fn ended_in_build_success(lines: &[String]) -> bool {
    static MAVEN_FOOTER: LazyLock<Regex> =
        LazyLock::new(|| ascii_nocase(r"^\[info\][ \t]*(?:-{3,}$|(?:total time|finished at):|$)"));
    lines
        .iter()
        .rev()
        .map(|line| line.trim())
        .find(|line| {
            !line.is_empty() && !line.eq_ignore_ascii_case("done.") && !MAVEN_FOOTER.is_match(line)
        })
        .is_some_and(|line| BUILD_SUCCESS.is_match(line))
}

#[doc(hidden)]
pub fn explain_with(raw: &str, classifier: Classifier) -> Explanation {
    let lines = clean::clean(raw);
    let picked = locate_heuristic(&lines);
    let text = excerpt(&lines, &picked).join("\n");
    let mut shown: Vec<_> = picked.iter().map(|&i| (i + 1, cut(&lines[i]))).collect();
    let has_failure = failure_in(&text);
    let use_diagnostics = matches!(classifier, Classifier::Rules | Classifier::Hybrid);
    let step = if use_diagnostics {
        diagnostics::first_failed_step(raw, &lines)
    } else {
        None
    };
    let plain_hybrid = classifier == Classifier::Hybrid
        && step.is_none()
        && diagnostics::job_name(&lines).is_empty();
    let build_succeeded = plain_hybrid && ended_in_build_success(&lines);
    if picked.is_empty() || build_succeeded || (!has_failure && ended_in_success(&lines)) {
        let hint = if picked.is_empty() {
            "no failing line was found: the log is empty."
        } else if build_succeeded {
            "no failing line was found: the log ends with a successful build."
        } else {
            "no failing line was found in the log excerpt."
        };
        return Explanation {
            kind: "other".to_string(),
            confidence: None,
            unsure: classifier == Classifier::Rules,
            second: None,
            lines: if build_succeeded { Vec::new() } else { shown },
            hint: hint.to_string(),
        };
    }

    let mut structured = None;
    let mut model_failure = has_failure;
    if use_diagnostics {
        let mut diagnosis = diagnostics::classify(&lines, &text, step.as_ref());
        if diagnosis.is_none() && plain_hybrid && has_failure {
            let excerpt_start = picked[0].saturating_sub(CONTEXT);
            let after_last_success = lines
                .iter()
                .rposition(|line| BUILD_SUCCESS.is_match(line.trim()))
                .map_or(0, |i| i + 1);
            diagnosis =
                diagnostics::early_specific_diagnosis(&lines[..excerpt_start], after_last_success);
        }
        let rule = if classifier == Classifier::Hybrid {
            let signals = hybrid::Signals::new(&lines, &text, step.as_ref(), diagnosis);
            if signals.override_kind.is_some() || !signals.structured {
                structured = Some(signals.legacy);
                diagnosis
            } else {
                let scores = signals.probabilities();
                let best = rank(&scores)[0];
                let corroborated = diagnosis.filter(|rule| {
                    scores[best] >= HYBRID_THRESHOLD && rule.kind == model::META.kinds[best]
                });
                if corroborated.is_none() {
                    if let Some(step) = &step {
                        shown = step
                            .display_evidence(&lines)
                            .into_iter()
                            .map(|i| (i + 1, cut(&lines[i])))
                            .collect();
                    }
                }
                structured = Some(scores);
                model_failure = signals.has_failure;
                corroborated
            }
        } else {
            diagnosis
        };
        if let Some(diagnosis) = rule {
            let kind = diagnosis.kind;
            if let Some(i) = diagnosis.line {
                if let Err(position) = picked.binary_search(&i) {
                    if shown.len() == PICKED {
                        shown.pop();
                    }
                    shown.insert(position.min(shown.len()), (i + 1, cut(&lines[i])));
                }
            }
            return Explanation {
                kind: kind.to_string(),
                confidence: None,
                unsure: false,
                second: None,
                lines: shown,
                hint: HINTS.hints[kind].clone(),
            };
        }
        if classifier == Classifier::Rules {
            return Explanation {
                kind: "other".to_string(),
                confidence: None,
                unsure: true,
                second: None,
                lines: shown,
                hint: HINTS.hints["other"].clone(),
            };
        }
    }

    let scores = structured.unwrap_or_else(|| model::classify(&text));
    let ranked = rank(&scores);
    let meta = &*model::META;
    let best = ranked[0];
    let kind = &meta.kinds[best];
    let confidence = scores[best];
    let threshold = if matches!(
        classifier,
        Classifier::Hybrid | Classifier::LinearAtHybridThreshold
    ) {
        HYBRID_THRESHOLD
    } else {
        meta.threshold
    };
    let unsure = !model_failure || confidence < threshold;
    Explanation {
        kind: kind.clone(),
        confidence: Some(confidence),
        unsure,
        second: unsure.then(|| meta.kinds[ranked[1]].clone()),
        lines: shown,
        hint: HINTS.hints[kind].clone(),
    }
}

fn rank(scores: &[f32; model::CLASSES]) -> [usize; model::CLASSES] {
    let mut ranked = std::array::from_fn(|i| i);
    ranked.sort_by(|&a, &b| scores[b].total_cmp(&scores[a]));
    ranked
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
