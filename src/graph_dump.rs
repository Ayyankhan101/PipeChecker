//! Export a workflow as a labelled graph for machine-learning experiments.
//!
//! Each job becomes a node, each `needs:` dependency an edge. Node features are
//! a hashed bag of raw tokens taken from the job's YAML subtree (keys, `uses`
//! strings, runner names and words of `run:` commands). No rule outcome is
//! precomputed into a feature, so a model must learn what the linter knows.
//! Labels come from running the real auditors: issues carrying a rule code and a
//! job id label that node, other coded issues label the whole graph.

use std::collections::BTreeMap;

use serde::Serialize;
use serde_yaml::Value;

use crate::models::{AuditOptions, Pipeline, Provider};
use crate::{audit_content, parsers, PipecheckError, Result};

/// Size of the hashed feature space.
pub const FEATURE_DIM: usize = 2048;

/// Sparse hashed token counts.
#[derive(Debug, Default, Serialize, PartialEq)]
pub struct SparseFeatures {
    pub idx: Vec<usize>,
    pub val: Vec<f32>,
}

#[derive(Debug, Serialize)]
pub struct NodeDump {
    pub id: String,
    pub features: SparseFeatures,
    pub labels: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct GraphLevel {
    pub features: SparseFeatures,
    pub labels: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct GraphDump {
    pub feature_dim: usize,
    pub nodes: Vec<NodeDump>,
    /// `[from, to]` node indices: `from` must finish before `to` starts.
    pub edges: Vec<[usize; 2]>,
    /// `needs:` entries pointing at jobs that do not exist.
    pub dangling_needs: usize,
    pub graph: GraphLevel,
}

/// FNV-1a, so features are identical across runs, platforms and languages.
pub fn fnv1a(token: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in token.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn add(counts: &mut BTreeMap<usize, f32>, token: &str) {
    *counts
        .entry((fnv1a(token) % FEATURE_DIM as u64) as usize)
        .or_insert(0.0) += 1.0;
}

fn finish(counts: BTreeMap<usize, f32>) -> SparseFeatures {
    let (idx, val) = counts.into_iter().unzip();
    SparseFeatures { idx, val }
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !(c.is_alphanumeric() || "-_.:@/".contains(c)))
        .filter(|w| !w.is_empty() && w.len() <= 64)
        .map(str::to_lowercase)
}

/// Keys whose string values are kept whole because their exact text matters.
const WHOLE_VALUE_KEYS: [&str; 5] = ["uses", "runs-on", "image", "node-version", "ref"];

fn walk(value: &Value, key: &str, counts: &mut BTreeMap<usize, f32>) {
    match value {
        Value::Mapping(m) => {
            for (k, v) in m {
                let k = k.as_str().unwrap_or("?");
                add(counts, &format!("k:{k}"));
                walk(v, k, counts);
            }
        }
        Value::Sequence(s) => s.iter().for_each(|v| walk(v, key, counts)),
        Value::String(s) => {
            if WHOLE_VALUE_KEYS.contains(&key) {
                add(counts, &format!("v:{key}={}", s.to_lowercase()));
            }
            let prefix = if key == "run" { "r" } else { "s" };
            for w in words(s) {
                add(counts, &format!("{prefix}:{w}"));
            }
        }
        Value::Bool(b) => add(counts, &format!("b:{key}={b}")),
        Value::Number(n) => add(counts, &format!("n:{key}={n}")),
        _ => {}
    }
}

/// Build the graph dump for GitHub Actions content.
pub fn dump_graph(content: &str, options: AuditOptions) -> Result<GraphDump> {
    let pipeline: Pipeline = parsers::parse(content, parsers::detect_provider(content)?)?;
    if pipeline.provider != Provider::GitHubActions {
        return Err(PipecheckError::InvalidPipeline(
            "graph dump supports GitHub Actions only".to_string(),
        ));
    }
    let result = audit_content(content, options)?;
    let doc: Value = serde_yaml::from_str(content)?;

    let mut ids: Vec<&str> = pipeline.jobs.iter().map(|j| j.id.as_str()).collect();
    ids.sort_unstable();
    let index: BTreeMap<&str, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();

    let mut nodes = Vec::new();
    for id in &ids {
        let mut counts = BTreeMap::new();
        if let Some(job) = doc.get("jobs").and_then(|j| j.get(*id)) {
            walk(job, "", &mut counts);
        }
        let mut labels: Vec<String> = result
            .issues
            .iter()
            .filter(|i| i.location.as_ref().and_then(|l| l.job.as_deref()) == Some(id))
            .filter_map(|i| i.rule_code.map(str::to_string))
            .collect();
        labels.sort();
        labels.dedup();
        nodes.push(NodeDump {
            id: (*id).to_string(),
            features: finish(counts),
            labels,
        });
    }

    let mut edges = Vec::new();
    let mut dangling_needs = 0;
    for job in &pipeline.jobs {
        for dep in &job.depends_on {
            match index.get(dep.as_str()) {
                Some(&from) => edges.push([from, index[job.id.as_str()]]),
                None => dangling_needs += 1,
            }
        }
    }
    edges.sort_unstable();

    // Workflow-level tokens: everything except the `jobs` subtree.
    let mut counts = BTreeMap::new();
    if let Value::Mapping(m) = &doc {
        for (k, v) in m {
            let k = k.as_str().unwrap_or("?");
            if k == "jobs" {
                continue;
            }
            add(&mut counts, &format!("k:{k}"));
            walk(v, k, &mut counts);
        }
    }
    let mut graph_labels: Vec<String> = result
        .issues
        .iter()
        .filter(|i| i.location.as_ref().and_then(|l| l.job.as_deref()).is_none())
        .filter_map(|i| i.rule_code.map(str::to_string))
        .collect();
    graph_labels.sort();
    graph_labels.dedup();

    Ok(GraphDump {
        feature_dim: FEATURE_DIM,
        nodes,
        edges,
        dangling_needs,
        graph: GraphLevel {
            features: finish(counts),
            labels: graph_labels,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WF: &str = r#"
name: CI
on: push
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v2
      - run: cargo build
  test:
    needs: build
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: actions/checkout@v4
      - run: cargo test
"#;

    #[test]
    fn nodes_edges_and_labels() {
        let d = dump_graph(WF, AuditOptions::default()).unwrap();
        assert_eq!(d.nodes.len(), 2);
        assert_eq!(d.nodes[0].id, "build");
        assert_eq!(d.edges, vec![[0, 1]]);
        assert_eq!(d.dangling_needs, 0);
        // build has no timeout (PC011); test has one.
        assert!(d.nodes[0].labels.contains(&"PC011".to_string()));
        assert!(!d.nodes[1].labels.contains(&"PC011".to_string()));
    }

    #[test]
    fn features_are_deterministic_and_raw() {
        let a = dump_graph(WF, AuditOptions::default()).unwrap();
        let b = dump_graph(WF, AuditOptions::default()).unwrap();
        assert_eq!(a.nodes[0].features, b.nodes[0].features);
        assert!(a.nodes[0].features.idx.iter().all(|i| *i < FEATURE_DIM));
        assert!(!a.nodes[0].features.idx.is_empty());
    }

    #[test]
    fn rejects_other_providers() {
        let gl = "stages:\n  - build\nbuild:\n  script:\n    - echo hi\n";
        assert!(dump_graph(gl, AuditOptions::default()).is_err());
    }
}
