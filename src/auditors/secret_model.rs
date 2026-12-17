//! Learned secret scorer for PC006.
//!
//! A small neural network (a multilayer perceptron) scores how much a `(key, value)` pair from an `env:` or `with:`
//! block looks like a hardcoded credential. Its weights are trained offline (`ml/secrets/train.py`) and embedded
//! in the binary; this file only runs the network forward, in plain Rust with no dependencies.
//!
//! The features must match `ml/secrets/features.py` exactly (ASCII-only case folding and character classes,
//! FNV-1a hashing of UTF-8 token text); `tests/data/secret_golden.json` pins the two together.
//!
//! Input: hashed character 1-3-grams of the value, hashed 2-4-grams of its "shape" (A upper, a lower, 0 digit),
//! hashed words of the key and the context, and 14 numbers (length, entropy, character-class shares, ...).
//! Network: input -> 64 ReLU units -> 1 sigmoid output.
//!
//! A gradient-boosted forest (`super::trees`, trained by `ml/secrets/export_forest.py`) scores the same inputs, and
//! the verdict is the average of the two logits. The network's weights and the features are unchanged.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock, RwLock};

use serde::Deserialize;

use super::trees::{Forest, Tree};
use super::user_head::Head;

const V_BUCKETS: u64 = 1024;
const S_BUCKETS: u64 = 512;
const K_BUCKETS: u64 = 256;
const N_SPARSE: usize = (V_BUCKETS + S_BUCKETS + K_BUCKETS) as usize;
const N_DENSE: usize = 14;
const MAX_CHARS: usize = 128;

#[derive(Deserialize)]
struct Model {
    hidden: usize,
    /// Row `i` holds the `hidden` weights of input `i` (sparse inputs first, then the dense ones).
    w1: Vec<f32>,
    b1: Vec<f32>,
    w2: Vec<f32>,
    b2: f32,
}

static MODEL: OnceLock<Model> = OnceLock::new();

fn model() -> &'static Model {
    MODEL.get_or_init(|| {
        let m: Model = serde_json::from_str(include_str!("../ml/secret_model.json"))
            .expect("embedded secret model is valid JSON");
        assert_eq!(m.w1.len(), (N_SPARSE + N_DENSE) * m.hidden);
        m
    })
}

/// The forest file: the trees plus the thresholds of the ensemble (network and forest together), chosen on
/// validation data and stored with the trees they belong to.
#[derive(Deserialize)]
struct ForestFile {
    n_features: usize,
    feature_version: u32,
    threshold: f32,
    confirm_threshold: f32,
    sure_threshold: f32,
    /// The scores between these two are "unsure" (`ml/secrets/conformal.py`).
    unsure_low: f32,
    unsure_high: f32,
    trees: Vec<Tree>,
}

struct Ensemble {
    forest: Forest,
    threshold: f32,
    confirm: f32,
    sure: f32,
    unsure: (f32, f32),
}

static ENSEMBLE: OnceLock<Ensemble> = OnceLock::new();

fn ensemble() -> &'static Ensemble {
    ENSEMBLE.get_or_init(|| {
        let f: ForestFile = serde_json::from_str(include_str!("../ml/secret_trees.json"))
            .expect("embedded secret forest is valid JSON");
        assert_eq!(f.n_features, N_SPARSE + N_DENSE);
        assert_eq!(f.feature_version, FEATURE_VERSION);
        Ensemble {
            forest: Forest::new(f.trees, f.n_features)
                .expect("embedded secret forest is well formed"),
            threshold: f.threshold,
            confirm: f.confirm_threshold,
            sure: f.sure_threshold,
            unsure: (f.unsure_low, f.unsure_high),
        }
    })
}

/// Score at or above this is "looks like a credential" (chosen on validation data).
pub fn threshold() -> f32 {
    ensemble().threshold
}

/// A value the hand-written heuristic already suspects is confirmed when the score is at least this high.
pub fn confirm_threshold() -> f32 {
    ensemble().confirm
}

/// A value the heuristic does not suspect is still flagged when the score is at least this high.
pub fn sure_threshold() -> f32 {
    ensemble().sure
}

/// The band of scores the detector cannot place: split conformal prediction at 95% coverage per class. It holds for
/// values like the ones it was calibrated on, not for token formats never seen.
pub fn unsure_band() -> (f32, f32) {
    ensemble().unsure
}

/// Whether `score` falls in [`unsure_band`].
pub fn is_unsure(score: f32) -> bool {
    let (low, high) = unsure_band();
    (low..=high).contains(&score)
}

fn fnv1a(text: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn shape_of(value: &[char]) -> Vec<char> {
    value
        .iter()
        .map(|&c| match c {
            'A'..='Z' => 'A',
            'a'..='z' => 'a',
            '0'..='9' => '0',
            c if c.is_ascii() => c,
            _ => 'x',
        })
        .collect()
}

fn key_tokens(key: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut prev = '\0';
    for c in key.chars() {
        if !c.is_ascii_alphanumeric() {
            if !cur.is_empty() {
                words.push(std::mem::take(&mut cur));
            }
        } else {
            if !cur.is_empty()
                && (prev.is_ascii_lowercase() || prev.is_ascii_digit())
                && c.is_ascii_uppercase()
            {
                words.push(std::mem::take(&mut cur));
            }
            cur.push(c);
        }
        prev = c;
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    words.into_iter().map(|w| w.to_ascii_lowercase()).collect()
}

fn add_ngrams(
    chars: &[char],
    range: (usize, usize),
    prefix: &str,
    offset: usize,
    buckets: u64,
    out: &mut BTreeMap<usize, f64>,
) {
    let mut padded = Vec::with_capacity(chars.len() + 2);
    padded.push('^');
    padded.extend_from_slice(chars);
    padded.push('$');
    for n in range.0..=range.1 {
        if padded.len() < n {
            continue;
        }
        for w in padded.windows(n) {
            let gram: String = w.iter().collect();
            let idx = offset + (fnv1a(&format!("{prefix}{n}:{gram}")) % buckets) as usize;
            *out.entry(idx).or_insert(0.0) += 1.0;
        }
    }
}

fn dense_features(value: &[char]) -> [f32; N_DENSE] {
    let n = value.len();
    if n == 0 {
        return [0.0; N_DENSE];
    }
    let nf = n as f64;
    let up = value.iter().filter(|c| c.is_ascii_uppercase()).count();
    let lo = value.iter().filter(|c| c.is_ascii_lowercase()).count();
    let dg = value.iter().filter(|c| c.is_ascii_digit()).count();
    let other = n - up - lo - dg;
    let mut counts: BTreeMap<char, usize> = BTreeMap::new();
    for &c in value {
        *counts.entry(c).or_insert(0) += 1;
    }
    let entropy: f64 = -counts
        .values()
        .map(|&k| {
            let p = k as f64 / nf;
            p * p.log2()
        })
        .sum::<f64>();
    let text: String = value.iter().collect();
    let hexchars = value.iter().all(|c| c.is_ascii_hexdigit());
    let b64 = value
        .iter()
        .all(|c| c.is_ascii_alphanumeric() || "+/=_-".contains(*c));
    let has_scheme = text.contains("://");
    let at_in_url = has_scheme
        && text
            .split_once("://")
            .is_some_and(|(_, rest)| rest.contains('@'));
    let b = |x: bool| if x { 1.0 } else { 0.0 };
    [
        ((1.0 + nf).ln() / 5.0) as f32,
        (entropy / 6.0) as f32,
        (up as f64 / nf) as f32,
        (lo as f64 / nf) as f32,
        (dg as f64 / nf) as f32,
        (other as f64 / nf) as f32,
        b(hexchars && n >= 16),
        b(b64 && n >= 16),
        b(text.contains("${{")),
        b(has_scheme),
        b(value.iter().any(|c| matches!(c, ' ' | '\t' | '\n'))),
        b(at_in_url),
        (counts.len() as f64 / nf) as f32,
        b(n >= 32),
    ]
}

struct Forward {
    chars: Vec<char>,
    pieces: usize,
    dense: [f32; N_DENSE],
    /// Hidden pre-activations (before ReLU).
    hidden: Vec<f32>,
    /// The network's logit.
    z: f32,
    /// The input as the forest reads it: hashed pieces by index (log of the count), then the dense numbers.
    inputs: BTreeMap<usize, f32>,
}

impl Forward {
    /// Value of input `i` for the forest; inputs that did not fire are 0, as in training.
    fn input(&self, i: usize) -> f32 {
        self.inputs.get(&i).copied().unwrap_or(0.0)
    }

    fn forest_z(&self) -> f32 {
        ensemble().forest.z(&|i| self.input(i))
    }
}

/// A team's correction (see `super::user_head`), switched on by the `ml_user_weights` config key. `None` by default.
static USER_HEAD: RwLock<Option<Arc<Head>>> = RwLock::new(None);

/// Use (or, with `None`, stop using) a user head for every score in this process. The command line sets it from the
/// config file; library users can call it themselves.
pub fn set_user_head(head: Option<Head>) {
    if let Ok(mut slot) = USER_HEAD.write() {
        *slot = head.map(Arc::new);
    }
}

fn user_shift(key: &str) -> f32 {
    USER_HEAD
        .read()
        .ok()
        .and_then(|slot| slot.as_ref().map(|h| h.shift(key)))
        .unwrap_or(0.0)
}

/// The network's and the forest's logits for a value given as model inputs, as `features` returns them. This is what
/// a saved feedback label holds, so a label can be scored again without the value.
pub fn logits_from_features(sparse: &[(usize, f32)], dense: &[f32]) -> (f32, f32) {
    let m = model();
    let h = m.hidden;
    let mut hidden = m.b1.clone();
    let mut add_row = |i: usize, w: f32| {
        for (acc, r) in hidden.iter_mut().zip(&m.w1[i * h..(i + 1) * h]) {
            *acc += w * r;
        }
    };
    for &(i, w) in sparse {
        add_row(i, w);
    }
    for (j, &d) in dense.iter().enumerate() {
        add_row(N_SPARSE + j, d);
    }
    let z: f32 = hidden
        .iter()
        .zip(&m.w2)
        .map(|(a, w)| a.max(0.0) * w)
        .sum::<f32>()
        + m.b2;
    let mut inputs: BTreeMap<usize, f32> = sparse.iter().copied().collect();
    inputs.extend(dense.iter().enumerate().map(|(j, &d)| (N_SPARSE + j, d)));
    let fz = ensemble()
        .forest
        .z(&|i| inputs.get(&i).copied().unwrap_or(0.0));
    (z, fz)
}

fn sigmoid(z: f32) -> f32 {
    1.0 / (1.0 + (-z).exp())
}

/// How often each hashed input piece fires for one value (before the log): character n-grams of the value, n-grams of
/// its shape, and the words of the key and the context.
fn sparse_counts(key: &str, chars: &[char], where_: &str) -> BTreeMap<usize, f64> {
    let mut counts: BTreeMap<usize, f64> = BTreeMap::new();
    add_ngrams(chars, (1, 3), "v", 0, V_BUCKETS, &mut counts);
    add_ngrams(
        &shape_of(chars),
        (2, 4),
        "s",
        V_BUCKETS as usize,
        S_BUCKETS,
        &mut counts,
    );
    let base = (V_BUCKETS + S_BUCKETS) as usize;
    let mut key_hit = |token: String| {
        *counts
            .entry(base + (fnv1a(&token) % K_BUCKETS) as usize)
            .or_insert(0.0) += 1.0;
    };
    for w in key_tokens(key) {
        key_hit(format!("k:{w}"));
    }
    key_hit(format!("kf:{}", key.to_ascii_lowercase()));
    key_hit(format!(
        "w:{}",
        if where_ == "with" { "with" } else { "env" }
    ));
    counts
}

/// Bumped when the features change, so a stored label can never be mixed with a different featurizer.
pub const FEATURE_VERSION: u32 = 1;

/// What the network sees for one value: the sparse input entries `(index, weight)` and the dense numbers. This is
/// exactly what `ml/secrets/features.py` produces; the dashboard stores it for feedback labels instead of the value.
pub fn features(key: &str, value: &str, where_: &str) -> (Vec<(usize, f32)>, Vec<f32>) {
    let chars: Vec<char> = value.chars().take(MAX_CHARS).collect();
    let sparse = sparse_counts(key, &chars, where_)
        .into_iter()
        .map(|(i, c)| (i, c.ln_1p() as f32))
        .collect();
    (sparse, dense_features(&chars).to_vec())
}

/// Sizes of the model input and hidden layer, stored with every feedback label.
pub fn input_sizes() -> (usize, usize, usize) {
    (N_SPARSE, N_DENSE, model().hidden)
}

fn forward(key: &str, value: &str, where_: &str) -> Forward {
    let m = model();
    let chars: Vec<char> = value.chars().take(MAX_CHARS).collect();
    let counts = sparse_counts(key, &chars, where_);
    let pieces = counts.len();

    let h = m.hidden;
    let mut hidden = m.b1.clone();
    let mut add_row = |i: usize, w: f32| {
        let row = &m.w1[i * h..(i + 1) * h];
        for (acc, r) in hidden.iter_mut().zip(row) {
            *acc += w * r;
        }
    };
    for (&i, &c) in &counts {
        add_row(i, c.ln_1p() as f32);
    }
    let dense = dense_features(&chars);
    for (j, d) in dense.iter().enumerate() {
        add_row(N_SPARSE + j, *d);
    }
    let z: f32 = hidden
        .iter()
        .zip(&m.w2)
        .map(|(a, w)| a.max(0.0) * w)
        .sum::<f32>()
        + m.b2;
    let mut inputs: BTreeMap<usize, f32> = counts
        .iter()
        .map(|(&i, &c)| (i, c.ln_1p() as f32))
        .collect();
    inputs.extend(dense.iter().enumerate().map(|(j, &d)| (N_SPARSE + j, d)));
    Forward {
        chars,
        pieces,
        dense,
        hidden,
        z,
        inputs,
    }
}

/// Probability-like score in 0..1 that `value` (under `key`, in an `env`-style or `with` block) is a credential.
/// `where_` is `"with"` for action inputs and anything else for `env:`. It is the average of the network's and the
/// forest's logits.
pub fn score(key: &str, value: &str, where_: &str) -> f32 {
    let f = forward(key, value, where_);
    sigmoid((f.z + f.forest_z()) / 2.0 + user_shift(key))
}

/// The network's own score, without the forest.
pub fn network_score(key: &str, value: &str, where_: &str) -> f32 {
    sigmoid(forward(key, value, where_).z)
}

/// Characters removed at a time by [`explain_positions`].
const EXPLAIN_WINDOW: usize = 4;
/// Positions [`explain_positions`] covers; the features read no further.
const EXPLAIN_CHARS: usize = 128;

/// How much each character of `value` holds the score up: a window of four characters is removed, one step at a time,
/// and each position gets the mean drop over the windows that covered it. Positive pushes towards "secret". It returns
/// numbers only, never the characters.
pub fn explain_positions(key: &str, value: &str, where_: &str) -> Vec<f32> {
    let chars: Vec<char> = value.chars().collect();
    if chars.is_empty() {
        return Vec::new();
    }
    let size = EXPLAIN_WINDOW.min((chars.len() - 1).max(1));
    let covered = chars.len().min(EXPLAIN_CHARS);
    let full = score(key, value, where_);
    let mut total = vec![0.0_f32; covered];
    let mut count = vec![0_u32; covered];
    for start in 0..=covered - size {
        let rest: String = chars[..start]
            .iter()
            .chain(&chars[start + size..])
            .collect();
        let drop = full - score(key, &rest, where_);
        for i in start..start + size {
            total[i] += drop;
            count[i] += 1;
        }
    }
    total
        .iter()
        .zip(&count)
        .map(|(t, &c)| t / c.max(1) as f32)
        .collect()
}

const DENSE_NAMES: [&str; N_DENSE] = [
    "length",
    "variety (entropy)",
    "upper-case share",
    "lower-case share",
    "digit share",
    "symbol share",
    "looks like hex",
    "looks like base64",
    "has ${{ }}",
    "has ://",
    "has spaces",
    "user:pass@ in URL",
    "distinct characters",
    "32+ characters",
];

/// What the network did for one value, for teaching and for the dashboard.
#[derive(serde::Serialize)]
pub struct Trace {
    /// The value's shape: `A` upper, `a` lower, `0` digit, punctuation kept (first 48 characters).
    pub shape: String,
    pub key_words: Vec<String>,
    /// Number of distinct hashed pieces (character n-grams, shape n-grams, key words) that fired.
    pub pieces: usize,
    pub dense: Vec<(&'static str, f32)>,
    /// Hidden units after ReLU (the "neurons").
    pub neurons: Vec<f32>,
    /// Each neuron's vote: activation times its output weight. Positive pushes toward "secret".
    pub votes: Vec<f32>,
    pub bias: f32,
    /// The network's logit: sum of votes plus bias, before the sigmoid.
    pub z: f32,
    /// The network's own score.
    pub network_score: f32,
    /// The forest's logit, its starting value, and what moved it most (largest first).
    pub forest_z: f32,
    pub forest_bias: f32,
    pub forest_top: Vec<ForestReason>,
    /// What the team's own head (`ml_user_weights`) added to the averaged logit; 0 when none is in use.
    pub user_shift: f32,
    /// The verdict: the average of the two logits plus `user_shift`, through the sigmoid.
    pub score: f32,
    /// The score is in [`unsure_band`]: worth asking a person.
    pub unsure: bool,
    /// These are the parts for something found inside the value, not for the value as written.
    pub wrapped: bool,
}

/// One input that moved the forest's score, by how much (positive pushes toward "secret").
#[derive(serde::Serialize)]
pub struct ForestReason {
    pub input: String,
    pub push: f32,
}

/// Plain-language name of forest input `i`: the 14 numbers by name, hashed pieces by their group.
fn input_name(i: usize) -> String {
    let (v, s) = (V_BUCKETS as usize, (V_BUCKETS + S_BUCKETS) as usize);
    if i >= N_SPARSE {
        DENSE_NAMES[i - N_SPARSE].to_string()
    } else if i < v {
        format!("character group #{i} of the value")
    } else if i < s {
        format!("shape pattern #{}", i - v)
    } else {
        format!("key or context word #{}", i - s)
    }
}

pub fn trace(key: &str, value: &str, where_: &str) -> Trace {
    let m = model();
    let f = forward(key, value, where_);
    let (forest_bias, by_input) = ensemble().forest.contributions(&|i| f.input(i));
    let forest_z = forest_bias + by_input.values().sum::<f32>();
    let user_shift = user_shift(key);
    let mut top: Vec<(usize, f32)> = by_input.into_iter().collect();
    top.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    let forest_top = top
        .into_iter()
        .take(5)
        .map(|(i, push)| ForestReason {
            input: input_name(i),
            push,
        })
        .collect();
    let neurons: Vec<f32> = f.hidden.iter().map(|a| a.max(0.0)).collect();
    let votes: Vec<f32> = neurons.iter().zip(&m.w2).map(|(a, w)| a * w).collect();
    Trace {
        shape: shape_of(&f.chars).iter().take(48).collect(),
        key_words: key_tokens(key),
        pieces: f.pieces,
        dense: DENSE_NAMES.iter().copied().zip(f.dense).collect(),
        neurons,
        votes,
        bias: m.b2,
        z: f.z,
        network_score: sigmoid(f.z),
        forest_z,
        forest_bias,
        forest_top,
        user_shift,
        score: sigmoid((f.z + forest_z) / 2.0 + user_shift),
        unsure: is_unsure(sigmoid((f.z + forest_z) / 2.0 + user_shift)),
        wrapped: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn features_are_exactly_what_the_network_scores() {
        let (key, value, place) = ("DEPLOY_PASSWORD", "correct-horse-battery-staple", "env-job");
        let (sparse, dense) = features(key, value, place);
        assert!(!sparse.is_empty() && sparse.iter().all(|&(i, w)| i < N_SPARSE && w > 0.0));
        assert_eq!(dense.len(), N_DENSE);
        // run the network on the returned features alone: it must give the same score as score()
        let m = model();
        let mut hidden = m.b1.clone();
        let mut add = |i: usize, w: f32| {
            for (a, r) in hidden
                .iter_mut()
                .zip(&m.w1[i * m.hidden..(i + 1) * m.hidden])
            {
                *a += w * r;
            }
        };
        for &(i, w) in &sparse {
            add(i, w);
        }
        for (j, d) in dense.iter().enumerate() {
            add(N_SPARSE + j, *d);
        }
        let z: f32 = hidden
            .iter()
            .zip(&m.w2)
            .map(|(a, w)| a.max(0.0) * w)
            .sum::<f32>()
            + m.b2;
        let from_features = 1.0 / (1.0 + (-z).exp());
        assert!((from_features - network_score(key, value, place)).abs() < 1e-6);
    }

    #[test]
    fn verdict_is_the_average_of_the_two_logits() {
        let t = trace("DEPLOY_PASSWORD", "correct-horse-battery-staple", "env-job");
        assert!((t.score - sigmoid((t.z + t.forest_z) / 2.0 + t.user_shift)).abs() < 1e-6);
        assert!(
            (t.score - score("DEPLOY_PASSWORD", "correct-horse-battery-staple", "env-job")).abs()
                < 1e-6
        );
        assert_eq!(t.forest_top.len(), 5);
        assert!(t.forest_bias.is_finite());
    }

    #[derive(Deserialize)]
    struct Golden {
        key: String,
        value: String,
        #[serde(rename = "where")]
        where_: String,
        score: f32,
    }

    #[test]
    fn rust_scores_match_the_python_export() {
        let golden: Vec<Golden> =
            serde_json::from_str(include_str!("../../tests/data/secret_golden.json")).unwrap();
        assert!(golden.len() >= 30);
        for g in &golden {
            let got = score(&g.key, &g.value, &g.where_);
            assert!(
                (got - g.score).abs() < 2e-3,
                "key {:?} value len {}: rust {} vs python {}",
                g.key,
                g.value.chars().count(),
                got,
                g.score
            );
        }
    }

    #[test]
    fn obvious_cases_score_sensibly() {
        assert!(score("GITHUB_TOKEN", "${{ github.token }}", "env-step") < threshold());
        assert!(score("NODE_VERSION", "20.11.1", "env-step") < threshold());
        let token = format!("ghp_{}", "aB3dE9xYz1".repeat(4));
        assert!(score("DEPLOY", &token[..40], "env-step") > threshold());
    }

    #[test]
    fn handles_empty_long_and_non_ascii_input() {
        for v in ["", "é値🙂", &"z".repeat(5000)] {
            let s = score("", v, "with");
            assert!((0.0..=1.0).contains(&s));
        }
    }

    #[test]
    fn the_explanation_is_hottest_on_the_planted_secret() {
        let token = "Xk93jD02mZq81LpW7vRt5Qa";
        let value = format!("deploy-{token}-production");
        let heat = explain_positions("API_KEY", &value, "env-job");
        assert_eq!(heat.len(), value.chars().count());
        let hottest = (0..heat.len())
            .max_by(|&a, &b| heat[a].total_cmp(&heat[b]))
            .unwrap();
        assert!(
            (7..7 + token.len()).contains(&hottest),
            "{hottest}: {heat:?}"
        );
    }

    #[test]
    fn the_explanation_handles_short_long_and_multibyte_values() {
        assert!(explain_positions("API_KEY", "", "with").is_empty());
        assert_eq!(explain_positions("API_KEY", "a", "with").len(), 1);
        assert_eq!(explain_positions("API_KEY", "né€", "with").len(), 3);
        assert_eq!(
            explain_positions("API_KEY", &"ab1".repeat(100), "with").len(),
            128
        );
    }

    #[test]
    fn the_unsure_band_lies_between_the_two_sure_ends() {
        let (low, high) = unsure_band();
        assert!(0.0 < low && low < high && high < 1.0, "{low} {high}");
        assert!(is_unsure((low + high) / 2.0));
        assert!(!is_unsure(low / 2.0) && !is_unsure((high + 1.0) / 2.0));
    }
}
