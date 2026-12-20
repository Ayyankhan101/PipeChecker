//! Linear failure classifier exported by `ml/why/export.py`.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use regex::Regex;
use serde::Deserialize;

use crate::graph_dump::fnv1a;

pub(super) const BUCKETS: usize = 8192;
pub(super) const CLASSES: usize = 8;
const ROW_BYTES: usize = CLASSES * size_of::<f32>();
// Feature-major little-endian float32 rows, followed by the bias row.
const WEIGHTS: &[u8; (2 * BUCKETS + 1) * ROW_BYTES] = include_bytes!("../ml/why_kind.bin");

#[derive(Deserialize)]
pub(super) struct Metadata {
    pub kinds: [String; CLASSES],
    pub threshold: f32,
}

pub(super) static META: LazyLock<Metadata> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../ml/why_meta.json"))
        .expect("embedded model metadata is valid")
});

pub(super) fn features(excerpt: &str) -> Vec<(usize, f32)> {
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[a-z0-9]+|[^\x00-\x7f]+").expect("built-in word pattern"));
    let text: String = excerpt
        .chars()
        .map(|c| {
            if c.is_ascii_digit() {
                '0'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    let mut counts = BTreeMap::<usize, u32>::new();
    let mut count = |token: &str, base| {
        let index = base + (fnv1a(token) % BUCKETS as u64) as usize;
        *counts.entry(index).or_default() += 1;
    };
    let mut previous = None;
    for word in WORD.find_iter(&text).map(|m| m.as_str()) {
        count(word, 0);
        if let Some(previous) = previous {
            count(&format!("{previous} {word}"), 0);
        }
        previous = Some(word);
    }
    let boundaries: Vec<_> = text
        .char_indices()
        .map(|(i, _)| i)
        .chain(std::iter::once(text.len()))
        .collect();
    for trigram in boundaries.windows(4) {
        count(&text[trigram[0]..trigram[3]], BUCKETS);
    }

    let values: Vec<_> = counts
        .into_iter()
        .map(|(index, count)| (index, f64::from(count).ln_1p()))
        .collect();
    let norm = values
        .iter()
        .map(|(_, value)| value * value)
        .sum::<f64>()
        .sqrt();
    values
        .into_iter()
        .map(|(index, value)| (index, (value / norm) as f32))
        .collect()
}

fn weights(row: usize) -> impl Iterator<Item = f32> {
    WEIGHTS[row * ROW_BYTES..(row + 1) * ROW_BYTES]
        .as_chunks::<{ size_of::<f32>() }>()
        .0
        .iter()
        .copied()
        .map(f32::from_le_bytes)
}

pub(super) fn classify(excerpt: &str) -> [f32; CLASSES] {
    let mut scores = [0.0; CLASSES];
    for (index, value) in features(excerpt) {
        for (score, weight) in scores.iter_mut().zip(weights(index)) {
            *score += weight * value;
        }
    }
    for (score, bias) in scores.iter_mut().zip(weights(2 * BUCKETS)) {
        *score += bias;
    }
    softmax(scores)
}

pub(super) fn softmax(scores: [f32; CLASSES]) -> [f32; CLASSES] {
    let max = scores.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let probabilities = scores.map(|score| (score - max).exp());
    let total = probabilities.iter().sum::<f32>();
    probabilities.map(|p| p / total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::why::{clean::clean, excerpt, locate_heuristic};

    #[derive(Deserialize)]
    struct Case {
        raw: String,
        excerpt: String,
        features: Vec<(usize, f32)>,
        probabilities: [f32; CLASSES],
    }

    #[test]
    fn rust_matches_python() {
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../../tests/data/why_golden.json")).unwrap();
        for (i, case) in cases.into_iter().enumerate() {
            let lines = clean(&case.raw);
            let text = excerpt(&lines, &locate_heuristic(&lines)).join("\n");
            assert_eq!(text, case.excerpt, "case {i} excerpt");
            let actual = features(&text);
            assert_eq!(actual.len(), case.features.len(), "case {i} feature count");
            for ((index, value), (expected_index, expected_value)) in
                actual.iter().zip(case.features)
            {
                assert_eq!(*index, expected_index, "case {i} feature index");
                assert!(
                    (value - expected_value).abs() < 1e-5,
                    "case {i} feature {index}"
                );
            }
            for (kind, (value, expected)) in classify(&text)
                .into_iter()
                .zip(case.probabilities)
                .enumerate()
            {
                assert!(
                    (value - expected).abs() < 1e-5,
                    "case {i} class {kind}: {value} vs {expected}"
                );
            }
        }
    }
}
