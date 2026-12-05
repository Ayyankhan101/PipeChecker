//! Simulated users for the team head (ML roadmap M5). No real person is involved, so this can show what the head does
//! when its inputs behave as the design assumes, and that it refuses or stays quiet when they do not. It cannot show that
//! real teams label this way.
//!
//!     cargo run --release --example head_sim      (needs ml/data/secrets/dataset.jsonl)  ->  ml/results/head_simulation.json
//!
//! Scenarios, each with a fixed pseudo-random seed:
//!   A  a team whose own key names (`DEPLOY_ID`, `TRACE_ID`, ...) hold random-looking values that are not secrets, plus
//!      ordinary labels that agree with the data: the head should remove those false alarms on held-out values of the same
//!      keys and change nothing else
//!   B  the same team but 40% of all verdicts clicked at random: the head must not make things worse (it should refuse)
//!   C  a team whose verdicts all agree with the shipped detector: nothing to learn
//!   D  too few verdicts
//!   E  after scenario A, a real credential under a similar key name (`DEPLOY_TOKEN`) must keep its score

use pipechecker::auditors::secret_model as sm;
use pipechecker::auditors::secrets::{clearly_not_secret, is_potential_secret};
use pipechecker::auditors::user_head::{self, Head, Label, MIN_LABELS};
use serde_json::{json, Value};

struct Row {
    key: String,
    value: String,
    place: String,
    secret: bool,
    src: String,
    split: String,
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i + 1));
        }
    }
}

fn sigmoid(z: f32) -> f32 {
    1.0 / (1.0 + (-z).exp())
}

/// The shipped policy, with an optional head: exact rules first, then confirm or sure.
fn flagged(key: &str, value: &str, place: &str, head: Option<&Head>) -> bool {
    if clearly_not_secret(key, value) {
        return false;
    }
    let (sparse, dense) = sm::features(key, value, place);
    let (net, forest) = sm::logits_from_features(&sparse, &dense);
    let shift = head.map_or(0.0, |h| h.shift(key));
    let p = sigmoid((net + forest) / 2.0 + shift);
    (is_potential_secret(key, value) && p >= sm::confirm_threshold()) || p >= sm::sure_threshold()
}

fn label_of(key: &str, value: &str, place: &str, secret: bool) -> Label {
    let (sparse, dense) = sm::features(key, value, place);
    Label {
        key: key.to_ascii_lowercase(),
        sparse,
        dense,
        secret,
    }
}

fn copy(l: &Label, secret: bool) -> Label {
    Label {
        key: l.key.clone(),
        sparse: l.sparse.clone(),
        dense: l.dense.clone(),
        secret,
    }
}

fn load() -> Vec<Row> {
    let text = std::fs::read_to_string("ml/data/secrets/dataset.jsonl")
        .expect("run from the repository root with ml/data/secrets/dataset.jsonl present");
    text.lines()
        .map(|l| {
            let r: Value = serde_json::from_str(l).unwrap();
            let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
            Row {
                key: s("key"),
                value: s("value"),
                place: s("where"),
                secret: r["label"] == 1,
                src: s("src"),
                split: s("split"),
            }
        })
        .collect()
}

fn outcome(result: Result<(Head, user_head::Report), String>) -> Value {
    match result {
        Ok((head, report)) => json!({"trained": true, "keys_in_head": head.keys.len(),
            "cv_log_loss_shipped": report.shipped_log_loss, "cv_log_loss_head": report.head_log_loss}),
        Err(e) => json!({"trained": false, "refused": e}),
    }
}

const TEAM_KEYS: [&str; 6] = [
    "BUILD_REF",
    "DEPLOY_ID",
    "RELEASE_TAG",
    "ARTIFACT_KEY",
    "TRACE_ID",
    "CACHE_KEY",
];

fn main() {
    let rows = load();
    let mut rng = Rng(7);
    // ordinary labelled values: the validation split (real and look-alike negatives, generated positives). The standard
    // test split is kept apart, so "decisions changed" on it can only come from keys the head learned.
    let mut normal: Vec<&Row> = rows.iter().filter(|r| r.split == "val").collect();
    rng.shuffle(&mut normal);
    normal.truncate(240);
    // random-looking values the shipped detector flags: the team's identifiers
    let mut lookalikes: Vec<&Row> = rows
        .iter()
        .filter(|r| r.secret && r.split == "train" && flagged("X_ID", &r.value, &r.place, None))
        .collect();
    rng.shuffle(&mut lookalikes);
    let team: Vec<(String, &Row)> = lookalikes
        .iter()
        .take(TEAM_KEYS.len() * 24)
        .enumerate()
        .map(|(i, r)| (TEAM_KEYS[i % TEAM_KEYS.len()].to_string(), *r))
        .collect();

    // 2/3 of the team's values are clicked, 1/3 are held out; half of the ordinary values are clicked
    let mut team_scores: Vec<f32> = team
        .iter()
        .map(|(k, r)| {
            let (sp, de) = sm::features(k, &r.value, &r.place);
            let (n, f) = sm::logits_from_features(&sp, &de);
            sigmoid((n + f) / 2.0)
        })
        .collect();
    team_scores.sort_by(|a, b| a.total_cmp(b));
    // (value `i` of the team belongs to key `i % 6`; its rank within that key is `i / 6`)
    let (team_train, team_held): (Vec<_>, Vec<_>) = team
        .iter()
        .enumerate()
        .partition(|(i, _)| !(i / TEAM_KEYS.len()).is_multiple_of(3));
    let (normal_train, normal_held): (Vec<_>, Vec<_>) =
        normal.iter().enumerate().partition(|(i, _)| i % 2 == 0);
    let mut out = json!({"what": "Simulated teams, not real people. See examples/head_sim.rs.",
        "team_keys": TEAM_KEYS, "team_value_shipped_score_quartiles": [team_scores[team_scores.len() / 4], team_scores[team_scores.len() / 2], team_scores[3 * team_scores.len() / 4]],
        "scenarios": {}});

    // A
    let mut a: Vec<Label> = team_train
        .iter()
        .map(|(_, (k, r))| label_of(k, &r.value, &r.place, false))
        .collect();
    a.extend(
        normal_train
            .iter()
            .map(|(_, r)| label_of(&r.key, &r.value, &r.place, r.secret)),
    );
    let mut head_a = None;
    out["scenarios"]["A_team_specific_harmless_keys"] = match user_head::train(&a) {
        Ok((head, report)) => {
            let alarms = |h: Option<&Head>| {
                team_held
                    .iter()
                    .filter(|(_, (k, r))| flagged(k, &r.value, &r.place, h))
                    .count()
            };
            let changed = normal_held
                .iter()
                .filter(|(_, r)| {
                    flagged(&r.key, &r.value, &r.place, None)
                        != flagged(&r.key, &r.value, &r.place, Some(&head))
                })
                .count();
            let std_rows: Vec<&Row> = rows.iter().filter(|r| r.split == "test").collect();
            let std_changed = std_rows
                .iter()
                .filter(|r| {
                    flagged(&r.key, &r.value, &r.place, None)
                        != flagged(&r.key, &r.value, &r.place, Some(&head))
                })
                .count();
            let real_alarms = |h: Option<&Head>| {
                std_rows
                    .iter()
                    .filter(|r| r.src == "real" && flagged(&r.key, &r.value, &r.place, h))
                    .count()
            };
            let res = json!({"trained": true, "labels": report.labels, "keys_in_head": head.keys.len(),
                "held_out_team_values": team_held.len(), "false_alarms_shipped": alarms(None), "false_alarms_with_head": alarms(Some(&head)),
                "held_out_ordinary_values": normal_held.len(), "ordinary_decisions_changed": changed,
                "standard_test_rows": std_rows.len(), "standard_test_decisions_changed": std_changed,
                "standard_test_real_alarms_shipped": real_alarms(None), "standard_test_real_alarms_with_head": real_alarms(Some(&head)),
                "cv_log_loss_shipped": report.shipped_log_loss, "cv_log_loss_head": report.head_log_loss});
            let mut res = res;
            res["team_key_shifts"] = json!(TEAM_KEYS
                .iter()
                .map(|k| (k.to_string(), head.shift(k)))
                .collect::<std::collections::BTreeMap<_, _>>());
            head_a = Some(head);
            res
        }
        Err(e) => json!({"trained": false, "refused": e}),
    };

    // B: 40% of every verdict flipped at random
    let b: Vec<Label> = a
        .iter()
        .map(|l| copy(l, l.secret != (rng.below(100) < 40)))
        .collect();
    out["scenarios"]["B_forty_percent_random_clicks"] = outcome(user_head::train(&b));

    // C: verdicts that agree with the shipped detector's own decision
    let c: Vec<Label> = normal
        .iter()
        .map(|r| {
            label_of(
                &r.key,
                &r.value,
                &r.place,
                flagged(&r.key, &r.value, &r.place, None),
            )
        })
        .collect();
    out["scenarios"]["C_verdicts_agree_with_the_detector"] = outcome(user_head::train(&c));

    // D: too few verdicts
    let d: Vec<Label> = a
        .iter()
        .take(MIN_LABELS - 1)
        .map(|l| copy(l, l.secret))
        .collect();
    out["scenarios"]["D_too_few_verdicts"] = outcome(user_head::train(&d));

    // E: a real credential under a similar key keeps its verdict
    if let Some(head) = &head_a {
        let cred = "postgres://admin:S3cretPass99@db.internal:5432/app";
        out["scenarios"]["E_other_keys_unchanged"] = json!({
            "DEPLOY_TOKEN_shift": head.shift("DEPLOY_TOKEN"), "DEPLOY_PASSWORD_shift": head.shift("DEPLOY_PASSWORD"),
            "credential_flagged_before": flagged("DEPLOY_TOKEN", cred, "env-step", None),
            "credential_flagged_after": flagged("DEPLOY_TOKEN", cred, "env-step", Some(head))});
    }

    let text = serde_json::to_string_pretty(&out).unwrap();
    std::fs::write("ml/results/head_simulation.json", &text).unwrap();
    println!("{text}");
}
