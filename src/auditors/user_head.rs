//! A small per-team correction on top of the secret detector (ML roadmap stage M5).
//!
//! The dashboard saves your verdicts ("real secret" / "not a secret") as model inputs, never as values. From them
//! `pipechecker train-feedback` fits a **head**: one weight for each hashed key word input, added to the ensemble's
//! logit (`logit' = logit + sum(weight * input)`). There is no global bias and the two always-on context inputs are left
//! out, so the head only moves values whose key words it has been told about. The shipped network and forest stay frozen, and
//! the head is strongly pulled towards zero, so a few dozen labels can say "keys like `DEPLOY_ID` are not secrets
//! here" but cannot rewrite the detector.
//!
//! The head is a plain JSON file you commit and name in `.pipecheckerrc.yml` (`ml_user_weights:`), so everyone and CI get
//! the same findings from the same config. It carries the model's feature version, sizes and a hash of the shipped
//! weights; a file that does not match is refused, never half-applied.
//!
//! Training refuses to write a head unless it (a) has at least 50 labels, 10 of each kind, (b) beats the shipped
//! detector on held-out folds of your own labels, and (c) leaves every decision on the 35 built-in test values unchanged.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::secret_model::{self, FEATURE_VERSION};

/// Inputs from this index on are the hashed key and context words (`ml/secrets/features.py`: V + S buckets before).
const KEY_START: usize = 1536;
const N_SPARSE: usize = 1792;
const N_DENSE: usize = 14;
pub const MIN_LABELS: usize = 50;
pub const MIN_EACH: usize = 10;
const FOLDS: usize = 5;
/// Pull towards zero: the objective is `sum(loss) + LAMBDA * sum(w^2)`.
const LAMBDA: f32 = 2.0;
const ITERATIONS: usize = 600;
const RATE: f32 = 1.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Head {
    pub version: u32,
    pub feature_version: u32,
    pub n_sparse: usize,
    pub n_dense: usize,
    /// Hash of the shipped network and forest the head was fitted on top of.
    pub base_hash: String,
    pub labels: usize,
    pub weights: Vec<(usize, f32)>,
}

impl Head {
    /// The change in logit for one value, from the hashed inputs that fired.
    pub fn shift(&self, inputs: &BTreeMap<usize, f32>) -> f32 {
        self.weights
            .iter()
            .map(|(i, w)| w * inputs.get(i).copied().unwrap_or(0.0))
            .sum::<f32>()
    }

    /// Check a head read from a file against the model in this binary.
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("unknown head version {}", self.version));
        }
        if self.feature_version != FEATURE_VERSION
            || self.n_sparse != N_SPARSE
            || self.n_dense != N_DENSE
        {
            return Err("it was made for a different feature layout".into());
        }
        if self.base_hash != base_hash() {
            return Err(
                "it was fitted on a different version of the shipped model; train it again".into(),
            );
        }
        let finite = self.weights.iter().all(|(_, w)| w.is_finite());
        if !finite
            || self
                .weights
                .iter()
                .any(|(i, _)| *i < KEY_START || *i >= N_SPARSE)
        {
            return Err("it holds a value outside the model's inputs".into());
        }
        Ok(())
    }
}

/// FNV-1a over the embedded network and forest JSON, as 16 hex digits.
pub fn base_hash() -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for text in [
        include_str!("../ml/secret_model.json"),
        include_str!("../ml/secret_trees.json"),
    ] {
        for b in text.as_bytes() {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    format!("{h:016x}")
}

/// Read and check a head file.
pub fn load(path: &std::path::Path) -> Result<Head, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let head: Head = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
    head.validate()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(head)
}

/// One of your verdicts, as the model's inputs.
pub struct Label {
    pub sparse: Vec<(usize, f32)>,
    pub dense: Vec<f32>,
    pub secret: bool,
}

/// Latest verdict per value from a `feedback.jsonl` text. Records made with another feature layout are skipped.
/// Returns the labels and how many records were skipped.
pub fn read_labels(text: &str) -> (Vec<Label>, usize) {
    let mut latest: BTreeMap<String, Label> = BTreeMap::new();
    let mut skipped = 0;
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(r) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let layout_ok = r["feature_version"] == FEATURE_VERSION
            && r["n_sparse"] == N_SPARSE
            && r["n_dense"] == N_DENSE;
        let sparse: Option<Vec<(usize, f32)>> = r["sparse"].as_array().and_then(|a| {
            a.iter()
                .map(|p| Some((p[0].as_u64()? as usize, p[1].as_f64()? as f32)))
                .collect()
        });
        let dense: Option<Vec<f32>> = r["dense"]
            .as_array()
            .and_then(|a| a.iter().map(|d| d.as_f64().map(|x| x as f32)).collect());
        let label = r["label"].as_str();
        let (true, Some(sparse), Some(dense), Some(label)) = (layout_ok, sparse, dense, label)
        else {
            skipped += 1;
            continue;
        };
        if dense.len() != N_DENSE || sparse.iter().any(|(i, _)| *i >= N_SPARSE) {
            skipped += 1;
            continue;
        }
        let id = format!(
            "{}|{}|{}|{}|{}|{}",
            r["root"], r["file"], r["job"], r["key"], r["place"], r["occurrence"]
        );
        latest.insert(
            id,
            Label {
                sparse,
                dense,
                secret: label == "secret",
            },
        );
    }
    (latest.into_values().collect(), skipped)
}

#[derive(Debug, Serialize)]
pub struct Report {
    pub labels: usize,
    pub secrets: usize,
    pub not_secrets: usize,
    /// Held-out log-loss and errors (score >= 0.5 against your verdict) of the shipped detector and of the head.
    pub shipped_log_loss: f32,
    pub head_log_loss: f32,
    pub shipped_errors: usize,
    pub head_errors: usize,
}

fn sigmoid(z: f32) -> f32 {
    1.0 / (1.0 + (-z).exp())
}

fn log_loss(z: f32, secret: bool) -> f32 {
    let p = sigmoid(z).clamp(1e-6, 1.0 - 1e-6);
    -(if secret { p.ln() } else { (1.0 - p).ln() })
}

/// The key-word inputs of a label: the hashed key words and the whole key, but not the context inputs that fire for
/// every value.
fn key_inputs(label: &Label) -> impl Iterator<Item = &(usize, f32)> {
    let always_on = secret_model::context_buckets();
    label
        .sparse
        .iter()
        .filter(move |(i, _)| *i >= KEY_START && !always_on.contains(i))
}

/// Fit the key-word weights on top of frozen logits `base`.
fn fit(rows: &[(&Label, f32)]) -> BTreeMap<usize, f32> {
    let mut w: BTreeMap<usize, f32> = BTreeMap::new();
    let n = rows.len().max(1) as f32;
    for _ in 0..ITERATIONS {
        let mut gw: BTreeMap<usize, f32> = w.iter().map(|(&i, &v)| (i, 2.0 * LAMBDA * v)).collect();
        for (label, base) in rows {
            let z = base
                + key_inputs(label)
                    .map(|(i, x)| w.get(i).copied().unwrap_or(0.0) * x)
                    .sum::<f32>();
            let err = sigmoid(z) - if label.secret { 1.0 } else { 0.0 };
            for (i, x) in key_inputs(label) {
                *gw.entry(*i).or_insert(0.0) += err * x;
            }
        }
        for (i, g) in gw {
            *w.entry(i).or_insert(0.0) -= RATE / n * g;
        }
    }
    w
}

fn head_from(w: BTreeMap<usize, f32>, labels: usize) -> Head {
    Head {
        version: 1,
        feature_version: FEATURE_VERSION,
        n_sparse: N_SPARSE,
        n_dense: N_DENSE,
        base_hash: base_hash(),
        labels,
        weights: w.into_iter().filter(|(_, v)| v.abs() > 1e-4).collect(),
    }
}

fn shift_of(head: &Head, label: &Label) -> f32 {
    let inputs: BTreeMap<usize, f32> = label.sparse.iter().copied().collect();
    head.shift(&inputs)
}

/// Fit a head from your verdicts, or say why it would not be safe to.
pub fn train(labels: &[Label]) -> Result<(Head, Report), String> {
    let secrets = labels.iter().filter(|l| l.secret).count();
    let others = labels.len() - secrets;
    if labels.len() < MIN_LABELS || secrets < MIN_EACH || others < MIN_EACH {
        return Err(format!(
            "need at least {MIN_LABELS} labels with {MIN_EACH} of each kind; you have {} ({secrets} real secrets, {others} not secrets)",
            labels.len()
        ));
    }
    let base: Vec<f32> = labels
        .iter()
        .map(|l| {
            let (net, forest) = secret_model::logits_from_features(&l.sparse, &l.dense);
            (net + forest) / 2.0
        })
        .collect();

    // Folds that keep both kinds in every fold: rank within each kind, then deal out.
    let mut fold = vec![0usize; labels.len()];
    for kind in [true, false] {
        for (rank, i) in (0..labels.len())
            .filter(|&i| labels[i].secret == kind)
            .enumerate()
        {
            fold[i] = rank % FOLDS;
        }
    }
    let (mut ship_ll, mut head_ll, mut ship_err, mut head_err) = (0.0, 0.0, 0usize, 0usize);
    for f in 0..FOLDS {
        let train_rows: Vec<(&Label, f32)> = (0..labels.len())
            .filter(|&i| fold[i] != f)
            .map(|i| (&labels[i], base[i]))
            .collect();
        let w = fit(&train_rows);
        let head = head_from(w, train_rows.len());
        for i in (0..labels.len()).filter(|&i| fold[i] == f) {
            let z_head = base[i] + shift_of(&head, &labels[i]);
            ship_ll += log_loss(base[i], labels[i].secret);
            head_ll += log_loss(z_head, labels[i].secret);
            ship_err += usize::from((base[i] >= 0.0) != labels[i].secret);
            head_err += usize::from((z_head >= 0.0) != labels[i].secret);
        }
    }
    let n = labels.len() as f32;
    let report = Report {
        labels: labels.len(),
        secrets,
        not_secrets: others,
        shipped_log_loss: ship_ll / n,
        head_log_loss: head_ll / n,
        shipped_errors: ship_err,
        head_errors: head_err,
    };
    if !(report.head_log_loss < report.shipped_log_loss && head_err <= ship_err) {
        return Err(format!(
            "not written: on held-out folds of your own labels the head does not beat the shipped detector \
             (log-loss {:.3} against {:.3}, errors {} against {})",
            report.head_log_loss, report.shipped_log_loss, head_err, ship_err
        ));
    }

    let rows: Vec<(&Label, f32)> = labels.iter().zip(base.iter().copied()).collect();
    let w = fit(&rows);
    let head = head_from(w, labels.len());
    flips_a_builtin_decision(&head)?;
    Ok((head, report))
}

/// The 35 built-in test values (`tests/data/secret_golden.json`): the head must not move any of them across the
/// confirm or sure thresholds.
fn flips_a_builtin_decision(head: &Head) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Golden {
        key: String,
        value: String,
        #[serde(rename = "where")]
        where_: String,
    }
    let golden: Vec<Golden> =
        serde_json::from_str(include_str!("../../tests/data/secret_golden.json"))
            .map_err(|e| e.to_string())?;
    let (confirm, sure) = (
        secret_model::confirm_threshold(),
        secret_model::sure_threshold(),
    );
    for g in &golden {
        let (sparse, dense) = secret_model::features(&g.key, &g.value, &g.where_);
        let (net, forest) = secret_model::logits_from_features(&sparse, &dense);
        let z = (net + forest) / 2.0;
        let label = Label {
            sparse,
            dense,
            secret: false,
        };
        let (before, after) = (sigmoid(z), sigmoid(z + shift_of(head, &label)));
        if (before >= confirm) != (after >= confirm) || (before >= sure) != (after >= sure) {
            return Err(format!(
                "not written: the head would change the verdict on a built-in test value (key {:?}, {before:.2} to {after:.2})",
                g.key
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Values the shipped model finds credential-like, under a key the team says is harmless.
    fn labels() -> Vec<Label> {
        let mut out = Vec::new();
        for i in 0..40 {
            let value = format!("Zq{i}x9Lm2Kp7vR4tYw8NcB3h{i}");
            let (sparse, dense) = secret_model::features("DEPLOY_ID", &value, "env-step");
            out.push(Label {
                sparse,
                dense,
                secret: false,
            });
        }
        for i in 0..20 {
            let value = format!("postgres://admin:S3cretPass{i}@db.internal:5432/app");
            let (sparse, dense) = secret_model::features("DATABASE_URL", &value, "env-step");
            out.push(Label {
                sparse,
                dense,
                secret: true,
            });
        }
        out
    }

    #[test]
    fn refuses_too_few_labels() {
        let few: Vec<Label> = labels().into_iter().take(10).collect();
        assert!(train(&few).unwrap_err().contains("need at least 50"));
    }

    #[test]
    fn learns_a_team_specific_key_and_lowers_its_scores() {
        let ls = labels();
        let (head, report) = train(&ls).expect("this team's labels are consistent");
        assert!(report.head_log_loss < report.shipped_log_loss);
        head.validate().unwrap();
        let (sparse, _) =
            secret_model::features("DEPLOY_ID", "Zq3x9Lm2Kp7vR4tYw8NcB3h3", "env-step");
        let inputs: BTreeMap<usize, f32> = sparse.iter().copied().collect();
        assert!(
            head.shift(&inputs) < 0.0,
            "the team said DEPLOY_ID values are not secrets"
        );
    }

    #[test]
    fn a_head_for_another_model_or_layout_is_refused() {
        let (head, _) = train(&labels()).unwrap();
        let mut wrong_model = head.clone();
        wrong_model.base_hash = "0000000000000000".into();
        assert!(wrong_model
            .validate()
            .unwrap_err()
            .contains("different version"));
        let mut wrong_layout = head.clone();
        wrong_layout.feature_version += 1;
        assert!(wrong_layout
            .validate()
            .unwrap_err()
            .contains("feature layout"));
        let mut outside = head;
        outside.weights.push((3, 1.0)); // a value input: the head only touches key and context inputs
        assert!(outside.validate().is_err());
    }

    #[test]
    fn reads_the_latest_verdict_and_skips_other_layouts() {
        let rec = |label: &str, nd: usize| {
            serde_json::json!({"label": label, "root": "r", "file": "f", "job": null, "key": "K", "place": "env-job",
                "occurrence": 0, "feature_version": FEATURE_VERSION, "n_sparse": N_SPARSE, "n_dense": nd,
                "sparse": [[1600, 0.7]], "dense": vec![0.0; N_DENSE]})
            .to_string()
        };
        let text = format!(
            "{}\n{}\n{}\nnot json\n",
            rec("not_secret", N_DENSE),
            rec("secret", N_DENSE),
            rec("secret", 3)
        );
        let (labels, skipped) = read_labels(&text);
        assert_eq!((labels.len(), skipped), (1, 1));
        assert!(labels[0].secret, "the later verdict wins");
    }
}
