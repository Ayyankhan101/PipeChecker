//! The experiment's small model, the "student" of `ml/why/train_small.py`: the hashed features of `model.rs`, 128
//! hidden units, 8 failure kinds, with the int8 weights written by `ml/why/export_distill.py`.
//!
//! `pipechecker why` does not use it. It is in the program only for the dashboard's "Try it" tab
//! (`POST /api/student`).

use super::model::{self, softmax, BUCKETS, CLASSES};

const HIDDEN: usize = 128;
// In this order: q1 (one int8 row per feature), s1, b1, q2 (one int8 row per hidden unit), s2, b2. The scales
// s1, s2 and the biases b1, b2 are little-endian float32.
const WEIGHTS: &[u8; 2_099_264] = include_bytes!("../ml/why_student.bin");

pub(crate) struct Prediction {
    pub probabilities: [f32; CLASSES],
    /// The hidden units after ReLU.
    pub hidden: Vec<f32>,
    /// The indices of the features counted in the text, ascending.
    pub features: Vec<usize>,
}

/// The failure kinds in the order of `probabilities`: the same as `why`'s.
pub(crate) fn kinds() -> &'static [String] {
    &model::META.kinds
}

fn floats(bytes: &[u8]) -> impl Iterator<Item = f32> + '_ {
    bytes
        .as_chunks::<{ size_of::<f32>() }>()
        .0
        .iter()
        .copied()
        .map(f32::from_le_bytes)
}

/// `sum[i] += by * row[i]`, reading `row` as int8.
fn add(sum: &mut [f32], row: &[u8], by: f32) {
    for (sum, &weight) in sum.iter_mut().zip(row) {
        *sum += by * f32::from(i8::from_le_bytes([weight]));
    }
}

/// The forward pass of `predict_student` in `ml/why/train_small.py`, on `text` exactly as given.
/// `None` when there is nothing to count in it.
pub(crate) fn predict(text: &str) -> Option<Prediction> {
    if text.trim().is_empty() {
        return None;
    }
    let counted = model::features(text);
    if counted.is_empty() {
        return None;
    }
    let (q1, rest) = WEIGHTS.split_at(2 * BUCKETS * HIDDEN);
    let (s1, rest) = rest.split_at(HIDDEN * size_of::<f32>());
    let (b1, rest) = rest.split_at(HIDDEN * size_of::<f32>());
    let (q2, rest) = rest.split_at(HIDDEN * CLASSES);
    let (s2, b2) = rest.split_at(CLASSES * size_of::<f32>());

    let mut hidden = vec![0.0; HIDDEN];
    for &(index, value) in &counted {
        add(&mut hidden, &q1[index * HIDDEN..][..HIDDEN], value);
    }
    for (unit, (scale, bias)) in hidden.iter_mut().zip(floats(s1).zip(floats(b1))) {
        *unit = (*unit * scale + bias).max(0.0);
    }
    let mut scores = [0.0; CLASSES];
    for (&unit, row) in hidden.iter().zip(q2.as_chunks::<CLASSES>().0) {
        add(&mut scores, row, unit);
    }
    for (score, (scale, bias)) in scores.iter_mut().zip(floats(s2).zip(floats(b2))) {
        *score = *score * scale + bias;
    }
    Some(Prediction {
        probabilities: softmax(scores),
        hidden,
        features: counted.into_iter().map(|(index, _)| index).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_recorded_run() {
        let doc: serde_json::Value =
            serde_json::from_str(include_str!("../gui/distill.json")).unwrap();
        for e in doc["examples"].as_array().unwrap() {
            let p = predict(e["excerpt"].as_str().unwrap()).unwrap();
            for (got, want) in p.probabilities.iter().zip(e["student"].as_array().unwrap()) {
                assert!(
                    (f64::from(*got) - want.as_f64().unwrap()).abs() < 1e-4,
                    "{}",
                    e["id"]
                );
            }
        }
        assert_eq!(serde_json::json!(super::model::META.kinds), doc["kinds"]);
    }

    #[test]
    fn matches_the_training_script_on_typed_text() {
        // Expected values computed with ml/why/features.py and student.npz, 2026-12-24.
        for (text, count, want) in [
            (
                "FAILED tests/test_login.py::test_bad_password - assert 200 == 401",
                74,
                [
                    0.14672, 0.00865, 0.01898, 0.00521, 0.03682, 0.75638, 0.01824, 0.009,
                ],
            ),
            (
                "Ünïcode ✓ ERROR at line 42: héllo",
                54,
                [
                    0.10192, 0.1218, 0.07751, 0.13928, 0.19653, 0.09898, 0.18413, 0.07985,
                ],
            ),
        ] {
            let p = predict(text).unwrap();
            assert_eq!((p.features.len(), p.hidden.len()), (count, 128));
            for (got, want) in p.probabilities.iter().zip(want) {
                assert!((got - want).abs() < 1e-4, "{text}: {:?}", p.probabilities);
            }
        }
    }

    #[test]
    fn nothing_to_count_has_no_answer() {
        for text in ["", "   \n ", "!"] {
            assert!(predict(text).is_none(), "{text:?}");
        }
    }
}
