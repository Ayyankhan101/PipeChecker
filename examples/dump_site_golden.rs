//! Write the extra parity vectors for the live page's JavaScript scorer (`site/model.js`).
//!
//! `tests/data/secret_golden.json` (35 vectors from the Python export) covers ordinary ASCII input. These cases
//! target what a port can get wrong: non-ASCII text, emoji, the 128-character cut, camelCase and digit key words,
//! the `with` place, tabs and URLs with credentials. The scores come from the Rust scorer, which is what ships.
//!
//!     cargo run --example dump_site_golden > tests/data/site_golden.json
//!
//! `tests/site_golden_test.rs` fails when the file no longer matches the scorer (for example after retraining).

use pipechecker::auditors::secret_model;

fn main() {
    let long_a = "Ab3".repeat(60); // 180 chars: only the first 128 count
    let long_b = format!("{}tail-that-must-not-matter", "Zq7".repeat(43)); // differs only after char 128
    let cases: Vec<(&str, String, &str)> = vec![
        ("DEPLOY_PASSWORD", "pässwörd-Zx9Qm2LkP7".into(), "env-job"),
        ("apiKey", "日本語のパスワード12345".into(), "env-step"),
        ("TOKEN", "🔑Zx9Qm2LkP7vR4tYw8NcB3hJf🔑".into(), "env-step"),
        ("db_password", "naïve café ☕ 2024".into(), "env-job"),
        ("sessionToken", long_a, "env-step"),
        ("sessionToken", long_b, "env-step"),
        (
            "S3_ACCESS_KEY",
            "Zx9Qm2LkP7vR4tYw8NcB3hJf".into(),
            "env-job",
        ),
        (
            "DockerHubPassword",
            "Zx9Qm2LkP7vR4tYw8NcB3hJf".into(),
            "with",
        ),
        ("password", "tab\tseparated value".into(), "env-step"),
        (
            "DATABASE_URL",
            "postgres://admin:S3cretPass99@db.internal:5432/app".into(),
            "env-job",
        ),
        ("URL", "https://example.com/path".into(), "env-job"),
        ("", "Zx9Qm2LkP7vR4tYw8NcB3hJf".into(), "env-job"),
        ("a-b.c d", "x".into(), "env-step"),
        (
            "HTTPServerKey",
            "abcdefabcdefabcdefabcdefabcdefabcdef".into(),
            "env-step",
        ),
    ];
    let out: Vec<serde_json::Value> = cases
        .into_iter()
        .map(|(key, value, place)| {
            let score = secret_model::score(key, &value, place);
            serde_json::json!({ "key": key, "value": value, "where": place, "score": score })
        })
        .collect();
    println!(
        "{}",
        serde_json::to_string_pretty(&out).expect("serializable")
    );
}
