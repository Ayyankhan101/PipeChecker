//! Score (key, value, where) records with the real Rust code, for offline evaluation of PC006.
//!
//! Reads JSON lines `{"key","value","where"}` on stdin and prints JSON lines
//! `{"heuristic": bool, "exact_skip": bool, "ml": f32, "flagged": bool}` in the same order; `flagged` is the whole
//! check, unwrapping included.

use pipechecker::auditors::secret_model;
use pipechecker::auditors::secrets::{clearly_not_secret, explain_value, is_potential_secret};
use std::io::BufRead;

fn main() {
    for line in std::io::stdin().lock().lines() {
        let rec: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
        let key = rec["key"].as_str().unwrap_or("");
        let value = rec["value"].as_str().unwrap_or("");
        let where_ = rec["where"].as_str().unwrap_or("env-step");
        println!(
            "{}",
            serde_json::json!({
                "heuristic": is_potential_secret(key, value),
                "exact_skip": clearly_not_secret(key, value),
                "ml": secret_model::score(key, value, where_),
                "flagged": explain_value(key, value, where_, true).flagged,
            })
        );
    }
}
