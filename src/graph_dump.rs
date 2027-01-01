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

/// Exact (unhashed) token counts. Keys starting with `#` are raw numeric values.
pub type Tokens = BTreeMap<String, f32>;

#[derive(Debug, Serialize)]
pub struct NodeDump {
    pub id: String,
    pub features: SparseFeatures,
    pub tokens: Tokens,
    pub labels: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct GraphLevel {
    pub features: SparseFeatures,
    pub tokens: Tokens,
    pub labels: Vec<String>,
}

/// Token accumulator: `legacy` tokens feed both the hashed vector and the exact map,
/// `extra` tokens only the exact map, so the original hashed features stay unchanged.
#[derive(Default)]
struct Bag {
    hashed: BTreeMap<usize, f32>,
    exact: Tokens,
}

impl Bag {
    fn legacy(&mut self, token: &str) {
        add(&mut self.hashed, token);
        *self.exact.entry(token.to_string()).or_insert(0.0) += 1.0;
    }

    fn extra(&mut self, token: String) {
        *self.exact.entry(token).or_insert(0.0) += 1.0;
    }

    fn numeric(&mut self, name: &str, value: f32) {
        self.exact.insert(format!("#{name}"), value);
    }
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

/// Character n-grams (3 to 5) with boundary markers, fastText style.
fn char_ngrams(text: &str) -> Vec<String> {
    let chars: Vec<char> = format!("<{}>", text.to_lowercase()).chars().collect();
    let mut out = Vec::new();
    for n in 3..=5 {
        for w in chars.windows(n) {
            out.push(w.iter().collect());
        }
    }
    out
}

fn walk(value: &Value, key: &str, bag: &mut Bag) {
    match value {
        Value::Mapping(m) => {
            for (k, v) in m {
                let k = k.as_str().unwrap_or("?");
                bag.legacy(&format!("k:{k}"));
                walk(v, k, bag);
            }
        }
        Value::Sequence(s) => s.iter().for_each(|v| walk(v, key, bag)),
        Value::String(s) => {
            if WHOLE_VALUE_KEYS.contains(&key) {
                bag.legacy(&format!("v:{key}={}", s.to_lowercase()));
            }
            let prefix = if key == "run" { "r" } else { "s" };
            let ws: Vec<String> = words(s).collect();
            for w in &ws {
                bag.legacy(&format!("{prefix}:{w}"));
            }
            if key == "run" {
                for pair in ws.windows(2) {
                    bag.extra(format!("r2:{}_{}", pair[0], pair[1]));
                }
            }
            if key == "uses" && s.len() <= 120 {
                // Raw pieces of the reference: name and ref split at `@`, plus subword n-grams.
                let lower = s.to_lowercase();
                let (name, git_ref) = lower.split_once('@').unwrap_or((lower.as_str(), ""));
                bag.extra(format!("un:{name}"));
                bag.extra(format!("ur:{git_ref}"));
                for g in char_ngrams(s) {
                    bag.extra(format!("cg:{g}"));
                }
            }
        }
        Value::Bool(b) => bag.legacy(&format!("b:{key}={b}")),
        Value::Number(n) => bag.legacy(&format!("n:{key}={n}")),
        _ => {}
    }
}

/// Raw scalar facts about a job, log-scaled later by the consumer.
fn job_numerics(job: &Value, bag: &mut Bag) {
    let steps = job.get("steps").and_then(Value::as_sequence);
    let count =
        |k: &str| steps.map_or(0, |s| s.iter().filter(|st| st.get(k).is_some()).count()) as f32;
    bag.numeric("steps", steps.map_or(0, Vec::len) as f32);
    bag.numeric("uses", count("uses"));
    bag.numeric("runs", count("run"));
    if let Some(t) = job.get("timeout-minutes").and_then(Value::as_f64) {
        bag.numeric("timeout-minutes", t as f32);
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
    let doc: Value = serde_yaml::from_str(&pipeline.source)?;

    let mut ids: Vec<&str> = pipeline.jobs.iter().map(|j| j.id.as_str()).collect();
    ids.sort_unstable();
    let index: BTreeMap<&str, usize> = ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();

    let mut nodes = Vec::new();
    for id in &ids {
        let mut bag = Bag::default();
        if let Some(job) = doc.get("jobs").and_then(|j| j.get(*id)) {
            walk(job, "", &mut bag);
            job_numerics(job, &mut bag);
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
            features: finish(bag.hashed),
            tokens: bag.exact,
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
    let mut bag = Bag::default();
    if let Value::Mapping(m) = &doc {
        for (k, v) in m {
            let k = k.as_str().unwrap_or("?");
            if k == "jobs" {
                continue;
            }
            bag.legacy(&format!("k:{k}"));
            walk(v, k, &mut bag);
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
            features: finish(bag.hashed),
            tokens: bag.exact,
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
    fn exact_tokens_split_uses_and_keep_numbers() {
        let d = dump_graph(WF, AuditOptions::default()).unwrap();
        let build = &d.nodes[0].tokens;
        assert_eq!(build.get("un:actions/checkout"), Some(&1.0));
        assert_eq!(build.get("ur:v2"), Some(&1.0));
        assert!(build.contains_key("cg:<ac"));
        assert!(build.contains_key("r2:cargo_build"));
        assert_eq!(build.get("#steps"), Some(&2.0));
        assert!(!build.contains_key("#timeout-minutes"));
        assert_eq!(d.nodes[1].tokens.get("#timeout-minutes"), Some(&10.0));
        // workflow-level tokens exclude the jobs subtree
        assert!(d.graph.tokens.contains_key("k:on"));
        assert!(!d.graph.tokens.contains_key("k:jobs"));
    }

    #[test]
    fn rejects_other_providers() {
        let gl = "stages:\n  - build\nbuild:\n  script:\n    - echo hi\n";
        assert!(dump_graph(gl, AuditOptions::default()).is_err());
    }
}
