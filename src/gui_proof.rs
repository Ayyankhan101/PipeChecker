//! Evidence for the dashboard's Proof page: the stored evaluation numbers, a live labelled exam that the original rule
//! and the learned detector both take, a speed measurement, and a one-value lab.
//!
//! The exam is a small hand-made set (31 cases) and is only a demonstration; the large held-out and real-workflow
//! numbers in `proof.json` are the actual evaluation. Fake credentials are built at runtime from a fixed-seed generator
//! so no secret-shaped literal sits in the source, and only masked previews leave this module.

use std::time::Instant;

use serde_json::{json, Value};

use crate::auditors::secrets::{explain_value, is_potential_secret};
use crate::gui_report::mask;

const PROOF: &str = include_str!("gui/proof.json");
const DISTILL: &str = include_str!("gui/distill.json");

const ALNUM: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const MIXED: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789!#$%^*-_";
const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const HEX: &[u8] = b"0123456789abcdef";

struct Rng(u64);

impl Rng {
    fn token(&mut self, alphabet: &[u8], n: usize) -> String {
        (0..n)
            .map(|_| {
                self.0 = self
                    .0
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                alphabet[((self.0 >> 33) as usize) % alphabet.len()] as char
            })
            .collect()
    }
}

struct Case {
    key: &'static str,
    value: String,
    place: &'static str,
    secret: bool,
}

fn case(key: &'static str, value: String, place: &'static str, secret: bool) -> Case {
    Case {
        key,
        value,
        place,
        secret,
    }
}

fn cases() -> Vec<Case> {
    let mut r = Rng(20_260_830);
    let mut v = Vec::new();
    // credentials (label: secret)
    v.push(case("DEPLOY_PASSWORD", r.token(MIXED, 18), "env-job", true));
    v.push(case("API_TOKEN", r.token(ALNUM, 40), "env-job", true));
    let pw = r.token(ALNUM, 14);
    v.push(case(
        "DATABASE_URL",
        format!("postgres://svc_app:{pw}@db.prod.internal:5432/app"),
        "env-job",
        true,
    ));
    v.push(case("SECRET_KEY", r.token(B64, 44), "env-workflow", true));
    v.push(case("WEBHOOK_SECRET", r.token(ALNUM, 32), "env-step", true));
    v.push(case("client_secret", r.token(ALNUM, 36), "with", true));
    v.push(case("password", r.token(MIXED, 16), "with", true));
    v.push(case("PRIVATE_TOKEN", r.token(ALNUM, 28), "env-job", true));
    v.push(case("SIGNING_KEY", r.token(B64, 64), "env-workflow", true));
    v.push(case("ENCRYPTION_KEY", r.token(HEX, 64), "env-job", true));
    v.push(case("SMTP_PASSWORD", r.token(MIXED, 20), "env-step", true));
    v.push(case("AUTH_TOKEN", r.token(ALNUM, 48), "env-job", true));
    // look-alikes (label: not a secret)
    v.push(case("COMMIT_SHA", r.token(HEX, 40), "env-job", false));
    v.push(case("GIT_REV", r.token(HEX, 40), "env-step", false));
    v.push(case(
        "IMAGE_DIGEST",
        format!("sha256:{}", r.token(HEX, 64)),
        "env-job",
        false,
    ));
    v.push(case(
        "SECRET_NAME",
        "prod-db-credentials".into(),
        "env-job",
        false,
    ));
    v.push(case(
        "TOKEN_URL",
        "https://auth.example.com/oauth/token".into(),
        "env-job",
        false,
    ));
    v.push(case(
        "PASSWORD_FILE",
        "/run/secrets/db_password".into(),
        "env-job",
        false,
    ));
    v.push(case(
        "API_KEY",
        "${{ secrets.API_KEY }}".into(),
        "env-job",
        false,
    ));
    v.push(case("KEY_ID", "1234567890".into(), "env-job", false));
    v.push(case("NODE_VERSION", "20".into(), "env-workflow", false));
    v.push(case(
        "CACHE_KEY",
        "npm-linux-v1-main".into(),
        "env-job",
        false,
    ));
    v.push(case("TOKEN_NAME", "release-bot".into(), "env-job", false));
    let uuid = format!(
        "{}-{}-{}-{}-{}",
        r.token(HEX, 8),
        r.token(HEX, 4),
        r.token(HEX, 4),
        r.token(HEX, 4),
        r.token(HEX, 12)
    );
    v.push(case("RUN_ID", uuid, "env-step", false));
    v.push(case("KEY_PREFIX", "staging-".into(), "env-job", false));
    v.push(case("AUTH_MODE", "oauth2".into(), "env-job", false));
    v.push(case("TOKEN_LIFETIME", "3600".into(), "env-job", false));
    v.push(case(
        "PASSWORD_POLICY",
        "min-length-12".into(),
        "env-job",
        false,
    ));
    v.push(case(
        "JAVA_OPTS",
        "-Xmx2g -Dfile.encoding=UTF-8".into(),
        "env-job",
        false,
    ));
    v.push(case("SECRET_SCOPE", "read:packages".into(), "with", false));
    v.push(case(
        "PUBLIC_KEY_PATH",
        "keys/release.pub".into(),
        "env-job",
        false,
    ));
    v
}

fn confusion(rows: &[(bool, bool)]) -> Value {
    let (mut tp, mut fp, mut fn_, mut tn) = (0, 0, 0, 0);
    for (secret, said) in rows {
        match (secret, said) {
            (true, true) => tp += 1,
            (false, true) => fp += 1,
            (true, false) => fn_ += 1,
            (false, false) => tn += 1,
        }
    }
    json!({ "tp": tp, "fp": fp, "fn": fn_, "tn": tn, "correct": tp + tn, "total": rows.len() })
}

/// Run the exam: the original rule and the learned detector judge the same labelled cases.
pub fn exam() -> Value {
    let cs = cases();
    let mut old_rows = Vec::new();
    let mut new_rows = Vec::new();
    let items: Vec<Value> = cs
        .iter()
        .map(|c| {
            let old = is_potential_secret(c.key, &c.value);
            let e = explain_value(c.key, &c.value, c.place, true);
            old_rows.push((c.secret, old));
            new_rows.push((c.secret, e.flagged));
            json!({
                "key": c.key, "preview": mask(&c.value), "secret": c.secret,
                "old": old, "brain": e.flagged, "score": e.score, "skip": e.skip_reason,
            })
        })
        .collect();
    // speed: judge every case 200 times
    let rounds = 200;
    let started = Instant::now();
    let mut flagged = 0usize;
    for _ in 0..rounds {
        for c in &cs {
            if explain_value(c.key, &c.value, c.place, true).flagged {
                flagged += 1;
            }
        }
    }
    let per_value_us = started.elapsed().as_secs_f64() * 1e6 / (rounds * cs.len()) as f64;
    std::hint::black_box(flagged);
    json!({
        "cases": items,
        "old": confusion(&old_rows),
        "brain": confusion(&new_rows),
        "microseconds_per_value": per_value_us,
    })
}

/// Judge one value the way the linter would, with timing.
pub fn lab(key: &str, value: &str, place: &str) -> Value {
    let place = match place {
        "with" => "with",
        "env-workflow" => "env-workflow",
        "env-step" => "env-step",
        _ => "env-job",
    };
    let value: String = value.chars().take(2000).collect();
    let started = Instant::now();
    let old = is_potential_secret(key, &value);
    let e = explain_value(key, &value, place, true);
    json!({
        "key": key, "preview": mask(&value), "length": value.chars().count(),
        "old": old, "brain": e.flagged, "score": e.score, "skip": e.skip_reason,
        "path": e.path, "microseconds": started.elapsed().as_secs_f64() * 1e6,
    })
}

/// Everything the "how the brain reads a value" view needs: the network's real internals plus both verdicts.
pub fn brain(key: &str, value: &str, place: &str) -> Value {
    use crate::auditors::secret_model::{confirm_threshold, sure_threshold, trace};
    let place = match place {
        "with" => "with",
        "env-workflow" => "env-workflow",
        "env-step" => "env-step",
        _ => "env-job",
    };
    let value: String = value.chars().take(2000).collect();
    let e = explain_value(key, &value, place, true);
    json!({
        "key": key, "preview": mask(&value), "length": value.chars().count(),
        "old": is_potential_secret(key, &value), "flagged": e.flagged, "skip": e.skip_reason,
        "path": e.path, "confirm": confirm_threshold(), "sure": sure_threshold(),
        "inside": e.score.filter(|_| e.path == "wrapped"),
        "trace": trace(key, &value, place),
    })
}

const PRESETS: &[(&str, &str, &str)] = &[
    ("Password", "DEPLOY_PASSWORD", "Zx9Qm2LkP7vR4tYw8NcB3hJf"),
    (
        "Commit hash",
        "COMMIT_SHA",
        "3f2a9c1d4e5b6a7f8091a2b3c4d5e6f708192a3b",
    ),
    ("Reference", "API_KEY", "${{ secrets.API_KEY }}"),
    ("Version", "NODE_VERSION", "20"),
    ("Secret's name", "SECRET_NAME", "prod-db-credentials"),
    (
        "Database URL",
        "DATABASE_URL",
        "postgres://admin:Q7x!pL2vN9@db.internal:5432/app",
    ),
];

/// Everything the Proof page needs in one document.
pub fn proof() -> Value {
    let evidence: Value = serde_json::from_str(PROOF).unwrap_or(Value::Null);
    let presets: Vec<Value> = PRESETS
        .iter()
        .map(|(label, key, value)| {
            let mut r = brain(key, value, "env-job");
            r["label"] = json!(label);
            r["value"] = json!(value);
            r
        })
        .collect();
    json!({ "evidence": evidence, "exam": exam(), "presets": presets })
}

/// The recorded teacher-to-student experiment for `pipechecker why`, which uses neither model. The teacher is not
/// in the program; the student is, only for the dashboard's "Try it" tab (`why::student`).
/// Written by `ml/why/export_distill.py`.
pub fn distill() -> Value {
    serde_json::from_str(DISTILL).unwrap_or(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exam_has_labelled_cases_and_consistent_counts() {
        let e = exam();
        assert_eq!(e["cases"].as_array().unwrap().len(), 31);
        for m in ["old", "brain"] {
            let c = &e[m];
            let sum: i64 = ["tp", "fp", "fn", "tn"]
                .iter()
                .map(|k| c[k].as_i64().unwrap())
                .sum();
            assert_eq!(sum, 31);
        }
        assert!(e["microseconds_per_value"].as_f64().unwrap() > 0.0);
    }

    #[test]
    fn lab_skips_references_and_is_masked() {
        let r = lab("API_KEY", "${{ secrets.API_KEY }}", "env-job");
        assert_eq!(r["skip"], "reference");
        assert_eq!(r["brain"], false);
        let r = lab("DEPLOY_PASSWORD", "Zx9Qm2LkP7vR4tYw8NcB3hJf", "env-job");
        assert!(!r["preview"]
            .as_str()
            .unwrap()
            .contains("Zx9Qm2LkP7vR4tYw8NcB3hJf"));
    }

    #[test]
    fn proof_document_is_complete() {
        let p = proof();
        assert_eq!(p["evidence"]["held_out"].as_array().unwrap().len(), 4);
        assert_eq!(p["presets"].as_array().unwrap().len(), 6);
        let t = &p["presets"][0]["trace"];
        assert_eq!(t["neurons"].as_array().unwrap().len(), 64);
        assert_eq!(t["votes"].as_array().unwrap().len(), 64);
        let sum: f64 = t["votes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .sum();
        assert!((sum + t["bias"].as_f64().unwrap() - t["z"].as_f64().unwrap()).abs() < 1e-3);
        assert!(p["evidence"]["real"]["values"].as_i64().unwrap() > 30000);
    }

    fn numbers(v: &Value) -> Vec<f64> {
        let list = v.as_array().unwrap();
        list.iter().map(|x| x.as_f64().unwrap()).collect()
    }

    /// A file of the experiment; `/ml` is not in the published crate, so it may be absent.
    fn repo_file(path: &str) -> Option<String> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
        Some(std::fs::read_to_string(path).ok()?.replace("\r\n", "\n"))
    }

    #[test]
    fn distill_document_has_every_section() {
        let d = distill();
        assert_eq!(numbers(&d["teacher"]["validation_macro_f1"]).len(), 3);
        assert!(d["teacher"]["parameters"].as_u64().unwrap() > 100_000_000);
        assert_eq!(d["student"]["layers"], json!([16384, 128, 8]));
        assert_eq!(
            d["student"]["parameters"].as_u64().unwrap(),
            16384 * 128 + 128 + 128 * 8 + 8
        );
        assert_eq!(d["kinds"].as_array().unwrap().len(), 8);
        assert_eq!(d["results"].as_array().unwrap().len(), 5);
        assert_eq!(numbers(&d["test"]["gain_interval"]).len(), 2);
        assert_eq!(d["gates"], json!({ "teacher": "FAIL", "student": "FAIL" }));
        assert!(!d["examples"].as_array().unwrap().is_empty());
        assert_eq!(d["code"].as_array().unwrap().len(), 3);
        assert_eq!(d["teacher"]["max_tokens"], 512);
        for key in ["trained", "scored"] {
            assert_eq!(d["recorded"][key].as_str().unwrap().len(), 10, "{key}");
        }
        assert_eq!(d["source"]["title"], "LogChunks");
        assert_eq!(
            d["source"]["creators"],
            json!(["Carolin Brandt", "Annibale Panichella", "Moritz Beller"])
        );
        assert_eq!(d["source"]["doi"], "10.5281/zenodo.3632351");
        assert_eq!(d["source"]["license"], "CC BY 4.0");
        for key in ["url", "license_url", "changes"] {
            assert!(!d["source"][key].as_str().unwrap().is_empty(), "{key}");
        }
    }

    #[test]
    fn distill_soft_targets_follow_from_the_teacher() {
        let d = distill();
        let kinds = d["kinds"].as_array().unwrap();
        let mut unseen_miss = false;
        for e in d["examples"].as_array().unwrap() {
            for name in ["teacher", "soft", "student"] {
                let p = numbers(&e[name]);
                assert_eq!(p.len(), 8, "{} {name}", e["id"]);
                assert!((p.iter().sum::<f64>() - 1.0).abs() < 0.01, "{}", e["id"]);
            }
            let root: Vec<f64> = numbers(&e["teacher"]).iter().map(|p| p.sqrt()).collect();
            let total: f64 = root.iter().sum();
            for (soft, r) in numbers(&e["soft"]).iter().zip(&root) {
                assert!((soft - r / total).abs() < 0.002, "{}", e["id"]);
            }
            let label = kinds.iter().position(|k| k == &e["label"]).unwrap();
            let right = |name: &str| {
                let p = numbers(&e[name]);
                p.iter().all(|&x| x <= p[label])
            };
            let (t, s) = (right("teacher"), right("student"));
            let top = numbers(&e["teacher"]).into_iter().fold(0.0, f64::max);
            let (group, fits) = match e["case"].as_str().unwrap() {
                "teacher confident and right" => ("training", top >= 0.8 && t),
                "teacher unsure" => ("training", top < 0.6),
                "both right" => ("unseen", t && s),
                "only the student right" => ("unseen", !t && s),
                "only the teacher right" => ("unseen", t && !s),
                "both wrong" => ("unseen", !t && !s),
                other => panic!("unknown case {other}"),
            };
            assert_eq!(e["group"], group, "{}", e["id"]);
            assert!(fits, "{} is not '{}'", e["id"], e["case"]);
            unseen_miss |= group == "unseen" && !(t && s);
        }
        assert!(unseen_miss, "the unseen examples must include a failure");
    }

    #[test]
    fn distill_excerpts_carry_no_address_or_token() {
        let found = regex::Regex::new(concat!(
            r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}",
            r"|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_\w{20,}|AKIA[0-9A-Z]{16}|AIza[\w-]{35}",
            r"|xox[abprs]-[\w-]{10,}|sk[-_][\w-]{16,}|npm_[A-Za-z0-9]{36}",
            r"|eyJ[\w-]{10,}\.[\w-]{10,}\.|PRIVATE KEY-----",
        ))
        .unwrap();
        let long = regex::Regex::new(r"[A-Za-z0-9_]{32,}").unwrap();
        for e in distill()["examples"].as_array().unwrap() {
            let text = e["excerpt"].as_str().unwrap();
            assert!(!found.is_match(text), "{}", e["id"]);
            let mixed = long.find_iter(text).any(|m| {
                let s = m.as_str();
                s.contains(|c: char| c.is_ascii_digit())
                    && s.contains(|c: char| c.is_ascii_alphabetic())
            });
            assert!(!mixed, "{}", e["id"]);
        }
    }

    #[test]
    fn distill_code_and_numbers_match_the_experiment_files() {
        let d = distill();
        for c in d["code"].as_array().unwrap() {
            let Some(source) = repo_file(c["file"].as_str().unwrap()) else {
                return;
            };
            let text = c["text"].as_str().unwrap();
            let start = c["start"].as_u64().unwrap() as usize;
            let there: Vec<&str> = source
                .lines()
                .skip(start - 1)
                .take(text.lines().count())
                .collect();
            assert_eq!(there.join("\n"), text, "{}", c["title"]);
        }
        let Some(eval) = repo_file("ml/results/why_eval.txt") else {
            return;
        };
        let t = &d["test"];
        let names = [
            ("keyword table", "keyword table"),
            ("linear classifier", "word counts + linear"),
            ("teacher", "teacher (CodeBERT)"),
            ("distilled student", "student"),
            ("student without teacher", "no-teacher ablation"),
        ];
        let block = |title: &str| eval.split("\n\n").find(|b| b.starts_with(title)).unwrap();
        for (set, title, of) in [
            ("github", "GitHub test logs:", "repositories"),
            ("logchunks", "held-out LogChunks projects:", "projects"),
        ] {
            let block = block(title);
            let head = format!("{title} {} logs, {} projects", t[set]["logs"], t[set][of]);
            assert!(block.starts_with(&head), "not the {set} block: {head}");
            let score = t[format!("seed_shown_{set}_macro_f1")].as_f64().unwrap();
            let chosen = format!(
                "seed {} chosen on validation scored {score:.3})",
                t["seed_shown"]
            );
            assert!(block.contains(&chosen), "not in the {set} block: {chosen}");
            for (row, (model, written)) in d["results"].as_array().unwrap().iter().zip(names) {
                assert_eq!(row["model"], model);
                let line = format!(
                    "  {written:<22} macro-F1 {:.3}  accuracy {:.3}",
                    row[set]["macro_f1"].as_f64().unwrap(),
                    row[set]["accuracy"].as_f64().unwrap()
                );
                assert!(block.contains(&line), "not in the {set} block: {line}");
            }
        }
        let github = block("GitHub test logs:");
        let line = |s: String| assert!(github.lines().any(|l| l == s), "not a GitHub line: {s}");
        let gain = numbers(&t["gain_interval"]);
        line(format!(
            "student minus no-teacher ablation: {:+.3} (95% {:+.3} to {:+.3})",
            t["gain"].as_f64().unwrap(),
            gain[0],
            gain[1]
        ));
        line(format!(
            "distillation credited under the fixed rule: {}",
            t["credited"].as_str().unwrap()
        ));
        line(format!("ships: {}", d["ships"].as_str().unwrap()));
        for name in ["teacher", "student"] {
            let gate = format!("{name} gate (");
            let found = github.lines().find(|l| l.starts_with(&gate)).unwrap();
            assert!(
                found.ends_with(d["gates"][name].as_str().unwrap()),
                "{found}"
            );
        }

        let (teacher, student) = (&d["teacher"], &d["student"]);
        if let Some(code) = repo_file("ml/why/teacher.py") {
            let cut = format!("truncation=True, max_length={})", teacher["max_tokens"]);
            assert!(code.contains(&cut), "not in teacher.py: {cut}");
        }
        let scores = numbers(&teacher["validation_macro_f1"]);
        if let Some(log) = repo_file("ml/data/why/teacher.log") {
            let best: Vec<String> = scores.iter().map(|v| format!("{v:.3}")).collect();
            let best = format!("best validation macro-F1 per seed {}", best.join(" "));
            assert!(log.contains(&best), "not in teacher.log: {best}");
        }
        let Some(train) = repo_file("ml/results/why_train.txt") else {
            return;
        };
        let date = format!(", {}.", d["recorded"]["trained"].as_str().unwrap());
        assert!(train.lines().next().unwrap().contains(&date), "{date}");
        let count = |v: &Value| v.as_u64().unwrap();
        let labelled = count(&teacher["labelled_train_logs"]);
        let unlabelled = count(&student["unlabelled_logs"]);
        assert_eq!(count(&student["train_logs"]), labelled + unlabelled);
        // why_train.txt writes thousands with a comma.
        let plain = train.replace(',', "");
        assert!(plain.contains(&format!("Data: {labelled} labelled training logs")));
        assert!(plain.contains(&format!(" {unlabelled} unlabelled GitHub logs")));
        let chosen = train.lines().find(|l| l.contains("<- chosen")).unwrap();
        let setting = format!(
            "a={:.1} dropout={:.1}:",
            student["a"].as_f64().unwrap(),
            student["dropout"].as_f64().unwrap()
        );
        assert!(chosen.trim_start().starts_with(&setting), "{chosen}");
        let seed = format!("seed {} ships", t["seed_shown"]);
        assert!(chosen.ends_with(&seed), "{chosen}");
        let per_seed = train
            .lines()
            .find(|l| l.contains("best validation macro-F1 per seed:"))
            .unwrap();
        let recorded: Vec<f64> = per_seed
            .split(" (epoch")
            .filter_map(|part| part.rsplit(' ').next()?.parse().ok())
            .collect();
        assert_eq!(recorded, scores, "{per_seed}");
    }
}
