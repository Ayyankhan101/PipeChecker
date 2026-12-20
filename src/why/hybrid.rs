//! Shared input for training and running the structured failure classifier.

use serde::Serialize;

use super::{cut, diagnostics, model};

const TEXT: usize = 2 * model::BUCKETS;
const SOURCES: [&str; 4] = ["specific", "general", "command", "job"];
const FEATURES: usize = TEXT * 2 + (SOURCES.len() + 3) * model::CLASSES + 3;
const ROW_BYTES: usize = model::CLASSES * size_of::<f32>();
const WEIGHTS: &[u8; (FEATURES + 1) * ROW_BYTES] = include_bytes!("../ml/why_structured.bin");

#[derive(Serialize)]
#[doc(hidden)]
pub struct Signals {
    pub(crate) output: String,
    pub(crate) phase: String,
    pub(crate) rule: Option<&'static str>,
    pub(crate) source: Option<&'static str>,
    pub(crate) command: Option<&'static str>,
    pub(crate) job: Option<&'static str>,
    pub(crate) step: u8,
    pub(crate) legacy: [f32; model::CLASSES],
    pub(super) structured: bool,
    pub(super) override_kind: Option<&'static str>,
    pub(super) has_failure: bool,
    pub(super) successful: bool,
}

impl Signals {
    pub(super) fn new(
        lines: &[String],
        excerpt: &str,
        step: Option<&diagnostics::Step>,
        rule: Option<diagnostics::Diagnosis>,
    ) -> Self {
        let command = step.map_or("", |step| step.command(lines));
        let job = diagnostics::job_name(lines);
        let phase = format!("{}\n{}", cut(job), cut(command));
        let output = step.map_or_else(|| excerpt.to_owned(), |step| step.focused(lines));
        let structured = step.is_some() || !job.is_empty();
        let override_kind = rule
            .filter(|rule| {
                !structured
                    || rule.source == "specific"
                    || (rule.source == "general"
                        && matches!(rule.kind, "network" | "permission" | "timeout"))
                    || (rule.source == "command" && !super::failure_in(&output))
            })
            .map(|rule| rule.kind);
        let has_failure = super::failure_in(excerpt);
        Self {
            output,
            phase,
            rule: rule.map(|rule| rule.kind),
            source: rule.map(|rule| rule.source),
            command: diagnostics::command_kind(command),
            job: diagnostics::job_kind(job),
            step: step.map_or(0, |step| if step.terminated() { 2 } else { 1 }),
            legacy: model::classify(excerpt),
            structured,
            override_kind,
            has_failure: has_failure || (structured && (step.is_some() || rule.is_some())),
            successful: excerpt.is_empty() || (!has_failure && super::ended_in_success(lines)),
        }
    }

    #[doc(hidden)]
    pub fn probabilities(&self) -> [f32; model::CLASSES] {
        let n = model::CLASSES;
        let mut scores = [0.0; model::CLASSES];
        let mut add = |row, value| {
            let start: usize = row * ROW_BYTES;
            let weights = &WEIGHTS[start..start + ROW_BYTES];
            for (score, bytes) in scores
                .iter_mut()
                .zip(weights.as_chunks::<{ size_of::<f32>() }>().0)
            {
                *score += value * f32::from_le_bytes(*bytes);
            }
        };
        for (index, value) in model::features(&self.output) {
            add(index, value);
        }
        for (index, value) in model::features(&self.phase) {
            add(TEXT + index, 0.65 * value);
        }
        let offset = 2 * TEXT;
        for (base, kind) in [self.command, self.job].into_iter().enumerate() {
            if let Some(index) = kind.and_then(kind_index) {
                add(offset + base * n + index, 0.5);
            }
        }
        for (index, value) in self.legacy.into_iter().enumerate() {
            add(offset + 2 * n + index, value);
        }
        if let Some((source, kind)) = self.source.zip(self.rule) {
            if let Some((base, index)) = SOURCES
                .iter()
                .position(|name| *name == source)
                .zip(kind_index(kind))
            {
                add(offset + (3 + base) * n + index, 0.75);
            }
        }
        add(
            offset + (3 + SOURCES.len()) * n + usize::from(self.step),
            0.35,
        );
        add(FEATURES, 1.0);
        model::softmax(scores)
    }
}

fn kind_index(kind: &str) -> Option<usize> {
    model::META.kinds.iter().position(|name| name == kind)
}
