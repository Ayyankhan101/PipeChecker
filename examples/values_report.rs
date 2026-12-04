//! Describe every value PC006 looks at in the given pipeline files, as JSON lines (one object per file).
//!
//! Used by `ml/secrets/crossprovider.py` to measure the secret model on GitLab CI and CircleCI files. It reuses
//! `gui_report::build_report`, the code behind the dashboard's Secret check, so the numbers are what the tool does.
//! Values are masked by the report (the first few characters only); the files themselves stay under `ml/data/`.
//!
//!     cargo run --release --example values_report -- file1.yml file2.yml ...
//!
//! Prints `{"file", "provider", "values": [...]}`, or `{"file", "error"}` for a file that cannot be read or parsed.

use pipechecker::config::Config;
use pipechecker::gui_report::build_report;
use pipechecker::AuditOptions;

fn main() {
    let config = Config::default();
    for path in std::env::args().skip(1) {
        let report = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|content| {
                build_report(&content, &path, AuditOptions::default(), &config)
                    .map_err(|e| e.to_string())
            });
        let line = match report {
            Ok(r) => {
                serde_json::json!({ "file": path, "provider": r.provider, "values": r.values })
            }
            Err(e) => serde_json::json!({ "file": path, "error": e }),
        };
        println!("{line}");
    }
}
