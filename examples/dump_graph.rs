//! Dump workflow files as labelled job graphs (JSON lines) for ML experiments.
//!
//! Usage: cargo run --release --example dump_graph -- file1.yml file2.yml ...
//! Files that cannot be parsed are reported on stderr and skipped.

use pipechecker::graph_dump::dump_graph;
use pipechecker::AuditOptions;
use serde_json::{json, Value};

fn main() {
    for path in std::env::args().skip(1) {
        let result = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|content| {
                let options = AuditOptions {
                    check_docker_images: true,
                    ..AuditOptions::default()
                };
                dump_graph(&content, options).map_err(|e| e.to_string())
            });
        match result {
            Ok(dump) => {
                let mut value: Value = serde_json::to_value(&dump).expect("serializable");
                value["file"] = json!(path);
                println!("{value}");
            }
            Err(e) => eprintln!("skip {path}: {e}"),
        }
    }
}
