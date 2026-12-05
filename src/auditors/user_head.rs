//! A small per-team correction on top of the secret detector (ML roadmap stage M5).
//!
//! The dashboard saves your verdicts ("real secret" / "not a secret") as model inputs and the key name, never as
//! values. From them `pipechecker train-feedback` fits a **head**: one logit shift per exact key name (compared
//! case-insensitively), added to the ensemble's logit for values under that key. The shipped network and forest stay
//! frozen and each shift is pulled hard towards zero, so a few dozen labels can say "values under `DEPLOY_ID` are not
//! secrets here" but cannot rewrite the detector. Shifts are per exact key, not per word or hash bucket, so labelling
//! `DEPLOY_ID` never moves `DEPLOY_PASSWORD` or any other key.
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

const N_SPARSE: usize = 1792;
const N_DENSE: usize = 14;
pub const MIN_LABELS: usize = 50;
pub const MIN_EACH: usize = 10;
const FOLDS: usize = 5;
/// The head must cut held-out log-loss by at least this share, or it is not worth carrying (and its shifts could just
/// be fitted noise).
const MIN_GAIN: f32 = 0.05;
/// Shifts smaller than this are dropped from the file.
const MIN_SHIFT: f32 = 0.1;
/// Pull towards zero: the objective is `sum(loss) + lambda * sum(shift^2)`. Training tries each of these and keeps the
/// one with the lowest log-loss on held-out folds of the team's own labels. A strong pull cannot override a detector
/// that is 99% sure; a weak one needs more labels to be trusted.
const LAMBDAS: [f32; 3] = [2.0, 0.5, 0.125];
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
    /// The pull towards zero chosen by cross-validation (see `LAMBDAS`); 0 in heads written before it was recorded.
    #[serde(default)]
    pub lambda: f32,
    /// Logit shift per lower-cased key name.
    pub keys: Vec<(String, f32)>,
}

impl Head {
    /// The change in logit for a value under `key`: the key's shift, or 0 for a key the team never labelled.
    pub fn shift(&self, key: &str) -> f32 {
        let key = key.to_ascii_lowercase();
        self.keys
            .iter()
            .find(|(k, _)| *k == key)
            .map_or(0.0, |(_, s)| *s)
    }

    /// Check a head read from a file against the model in this binary.
    pub fn validate(&self) -> Result<(), String> {
        if self.version != 2 {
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
        if self
            .keys
            .iter()
            .any(|(k, s)| k.is_empty() || *k != k.to_ascii_lowercase() || !s.is_finite())
        {
            return Err("it holds a key or value that is not valid".into());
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

/// One of your verdicts: the model's inputs for the value, and its key.
pub struct Label {
    pub key: String,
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
        let (true, Some(sparse), Some(dense), Some(label), Some(key)) = (
            layout_ok,
            sparse,
            dense,
            r["label"].as_str(),
            r["key"].as_str().filter(|k| !k.is_empty()),
        ) else {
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
                key: key.to_ascii_lowercase(),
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

/// Fit one shift per key on top of frozen logits `base`. Each key's shift only sees that key's labels.
fn fit(rows: &[(&Label, f32)], lambda: f32) -> BTreeMap<String, f32> {
    let mut shifts: BTreeMap<String, f32> = BTreeMap::new();
    for (label, _) in rows {
        shifts.entry(label.key.clone()).or_insert(0.0);
    }
    let n = rows.len().max(1) as f32;
    for _ in 0..ITERATIONS {
        let mut grad: BTreeMap<&str, f32> = shifts
            .iter()
            .map(|(k, &s)| (k.as_str(), 2.0 * lambda * s))
            .collect();
        for (label, base) in rows {
            let err = sigmoid(base + shifts[&label.key]) - if label.secret { 1.0 } else { 0.0 };
            *grad.get_mut(label.key.as_str()).expect("key was seeded") += err;
        }
        let steps: Vec<(String, f32)> = grad
            .into_iter()
            .map(|(k, g)| (k.to_string(), RATE / n * g))
            .collect();
        for (k, step) in steps {
            *shifts.get_mut(&k).expect("key was seeded") -= step;
        }
    }
    shifts
}

fn head_from(shifts: BTreeMap<String, f32>, labels: usize, lambda: f32) -> Head {
    Head {
        version: 2,
        feature_version: FEATURE_VERSION,
        n_sparse: N_SPARSE,
        n_dense: N_DENSE,
        base_hash: base_hash(),
        labels,
        lambda,
        keys: shifts
            .into_iter()
            .filter(|(_, s)| s.abs() >= MIN_SHIFT)
            .collect(),
    }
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
    // cross-validate each pull towards zero; keep the one with the lowest held-out log-loss
    let mut best: Option<(f32, f32, usize, usize, f32)> = None; // (head_ll, ship_ll, head_err, ship_err, lambda)
    for lambda in LAMBDAS {
        let (mut ship_ll, mut head_ll, mut ship_err, mut head_err) = (0.0, 0.0, 0usize, 0usize);
        for f in 0..FOLDS {
            let train_rows: Vec<(&Label, f32)> = (0..labels.len())
                .filter(|&i| fold[i] != f)
                .map(|i| (&labels[i], base[i]))
                .collect();
            let head = head_from(fit(&train_rows, lambda), train_rows.len(), lambda);
            for i in (0..labels.len()).filter(|&i| fold[i] == f) {
                let z_head = base[i] + head.shift(&labels[i].key);
                ship_ll += log_loss(base[i], labels[i].secret);
                head_ll += log_loss(z_head, labels[i].secret);
                ship_err += usize::from((base[i] >= 0.0) != labels[i].secret);
                head_err += usize::from((z_head >= 0.0) != labels[i].secret);
            }
        }
        if best.is_none_or(|b| head_ll < b.0) {
            best = Some((head_ll, ship_ll, head_err, ship_err, lambda));
        }
    }
    let (head_ll, ship_ll, head_err, ship_err, lambda) = best.expect("LAMBDAS is not empty");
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
    if !(report.head_log_loss <= report.shipped_log_loss * (1.0 - MIN_GAIN) && head_err <= ship_err)
    {
        return Err(format!(
            "not written: on held-out folds of your own labels the head does not clearly beat the shipped detector \
             (log-loss {:.3} against {:.3}, it must be at least {:.0}% lower; errors {} against {})",
            report.head_log_loss, report.shipped_log_loss, MIN_GAIN * 100.0, head_err, ship_err
        ));
    }

    let rows: Vec<(&Label, f32)> = labels.iter().zip(base.iter().copied()).collect();
    let head = head_from(fit(&rows, lambda), labels.len(), lambda);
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
        let (before, after) = (sigmoid(z), sigmoid(z + head.shift(&g.key)));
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

    fn label(key: &str, value: &str, secret: bool) -> Label {
        let (sparse, dense) = secret_model::features(key, value, "env-step");
        Label {
            key: key.to_ascii_lowercase(),
            sparse,
            dense,
            secret,
        }
    }

    /// Values the shipped model finds credential-like, under a key the team says is harmless.
    fn labels() -> Vec<Label> {
        let mut out = Vec::new();
        for i in 0..40 {
            out.push(label(
                "DEPLOY_ID",
                &format!("K{i:02}mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge"),
                false,
            ));
        }
        for i in 0..20 {
            out.push(label(
                "DATABASE_URL",
                &format!("postgres://admin:S3cretPass{i}@db.internal:5432/app"),
                true,
            ));
        }
        out
    }

    #[test]
    fn refuses_too_few_labels() {
        let few: Vec<Label> = labels().into_iter().take(10).collect();
        assert!(train(&few).unwrap_err().contains("need at least 50"));
    }

    #[test]
    fn learns_one_key_and_leaves_every_other_key_alone() {
        let (head, report) = train(&labels()).expect("this team's labels are consistent");
        assert!(report.head_log_loss < report.shipped_log_loss);
        head.validate().unwrap();
        assert!(
            head.shift("DEPLOY_ID") < -1.0,
            "the team said DEPLOY_ID values are not secrets"
        );
        assert!(
            head.shift("deploy_id") < -1.0,
            "keys match case-insensitively"
        );
        // the words and hash buckets of DEPLOY_ID are shared with these keys; the head must not touch them
        for other in [
            "DEPLOY_PASSWORD",
            "DEPLOY_TOKEN",
            "ID_TOKEN",
            "API_TOKEN",
            "ID",
            "DEPLOY",
        ] {
            assert_eq!(head.shift(other), 0.0, "{other}");
        }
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
        let mut bad_key = head;
        bad_key.keys.push(("Not-Lower".into(), 1.0));
        assert!(bad_key.validate().is_err());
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
        assert_eq!(labels[0].key, "k");
    }
}
