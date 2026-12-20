//! One JSON array of predictions per input path on stdin.

use std::io::{self, BufRead};

use pipechecker::why::{explain_with, Classifier};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for path in io::stdin().lock().lines() {
        let bytes = std::fs::read(path?)?;
        let raw = String::from_utf8_lossy(&bytes);
        let predictions = [
            Classifier::Rules,
            Classifier::Linear,
            Classifier::LinearAtHybridThreshold,
            Classifier::Hybrid,
        ]
        .map(|mode| {
            let result = explain_with(&raw, mode);
            (!result.unsure).then_some(result.kind)
        });
        println!("{}", serde_json::to_string(&predictions)?);
    }
    Ok(())
}
