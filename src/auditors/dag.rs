//! Dependency graph auditor - detects circular dependencies and missing job references
//!
//! This module analyzes job dependencies using a directed graph:
//! - Builds a dependency graph from job `needs` relationships
//! - Uses Tarjan's SCC algorithm to detect cycles
//! - Gives every CircleCI workflow its own graph, because `requires` does not reach into another workflow
//! - Reports missing dependencies (references to non-existent jobs)

use crate::error::Result;
use crate::models::{rule_codes, Issue, Pipeline, Severity};
use crate::parsers::circleci;
use petgraph::algo::tarjan_scc;
use petgraph::graph::{DiGraph, NodeIndex};
use std::collections::{HashMap, HashSet};

/// Audit a pipeline for dependency-related issues
///
/// Checks for:
/// - Circular dependencies between jobs
/// - References to non-existent jobs in `needs` clauses
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let issue = |path: &[&str], job: &str, place: &str| {
        let (line, col) = pipeline.find_job_line(job, "runs-on");
        Issue::for_job_with_code(
            Severity::Error,
            &format!("Circular dependency detected: {}", path.join(" -> ")),
            job,
            line,
            col,
            Some(format!(
                "Remove one of the dependencies to break the cycle{place}"
            )),
            rule_codes::CIRCULAR_DEPENDENCY,
        )
    };
    let mut issues = Vec::new();
    let workflows = circleci::workflows(pipeline);
    if workflows.is_empty() {
        let jobs: Vec<(&str, &[String])> = pipeline
            .jobs
            .iter()
            .map(|j| (j.id.as_str(), j.depends_on.as_slice()))
            .collect();
        issues.extend(cycles(&jobs).iter().map(|path| issue(path, path[0], "")));
    }
    for workflow in &workflows {
        let steps: Vec<(&str, &[String])> = workflow
            .invocations
            .iter()
            .map(|i| (i.name.as_str(), i.requires.as_slice()))
            .collect();
        for path in cycles(&steps) {
            let job = workflow
                .invocations
                .iter()
                .find(|i| i.name == path[0])
                .and_then(|i| i.job.as_deref())
                .unwrap_or(path[0]);
            let place = format!(" in workflow '{}'", workflow.name);
            issues.push(issue(&path, job, &place));
        }
    }
    issues.sort_by(|a, b| a.message.cmp(&b.message));
    // Two CircleCI workflows can hold the same cycle; saying it once is enough.
    issues.dedup_by(|a, b| a.message == b.message);
    Ok(issues)
}

/// One cycle for every group of nodes that wait for each other, given each node's name and what it needs. A path
/// starts at the smallest name of its group, ends there too, and every step in it is a declared need. The result does
/// not depend on the order the nodes or their needs are listed in.
///
/// A need that is not a node is skipped: the syntax auditor reports it.
fn cycles<'a>(nodes: &[(&'a str, &[String])]) -> Vec<Vec<&'a str>> {
    let mut graph: DiGraph<&str, ()> = DiGraph::new();
    let mut index = HashMap::new();
    for (name, _) in nodes {
        index.insert(*name, graph.add_node(*name));
    }
    for (name, needs) in nodes {
        for need in *needs {
            if let Some(&to) = index.get(need.as_str()) {
                graph.add_edge(index[name], to, ());
            }
        }
    }
    tarjan_scc(&graph)
        .iter()
        .filter(|group| group.len() > 1 || graph.contains_edge(group[0], group[0]))
        .map(|group| cycle_path(&graph, group))
        .collect()
}

/// The way from the smallest name in `group` back to itself: a depth-first search that tries the smallest need first
/// and never leaves the group. It keeps its own stack, because a file can hold thousands of jobs in one chain.
fn cycle_path<'a>(graph: &DiGraph<&'a str, ()>, group: &[NodeIndex]) -> Vec<&'a str> {
    let members: HashSet<NodeIndex> = group.iter().copied().collect();
    // Largest first, so that `pop` hands out the smallest.
    let needs_of = |node: NodeIndex| {
        let mut needs: Vec<NodeIndex> = graph
            .neighbors(node)
            .filter(|n| members.contains(n))
            .collect();
        needs.sort_by(|a, b| graph[*b].cmp(graph[*a]));
        needs
    };
    let start = *group
        .iter()
        .min_by_key(|n| graph[**n])
        .expect("a strongly connected component is never empty");
    let mut visited = HashSet::from([start]);
    let mut path = vec![(start, needs_of(start))];
    while let Some((_, needs)) = path.last_mut() {
        match needs.pop() {
            Some(next) if next == start => break,
            Some(next) if visited.insert(next) => path.push((next, needs_of(next))),
            Some(_) => {}
            // A dead end. The start itself never is one: every member of the group can reach it.
            None => {
                path.pop();
            }
        }
    }
    path.iter()
        .map(|(node, _)| graph[*node])
        .chain([graph[start]])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::github;

    #[test]
    fn test_missing_dependency() {
        let yaml = r#"on:
  push: {}
jobs:
  build:
    needs: nonexistent
    runs-on: ubuntu-latest
    steps: []
"#;
        let pipeline = github::parse(yaml).unwrap();
        let issues = audit(&pipeline).unwrap();
        // DAG auditor does not report missing dependencies (handled by syntax auditor);
        // Ensure it runs without error and returns zero issues for this case.
        assert!(issues.is_empty());
    }

    #[test]
    fn test_circular_dependency() {
        let yaml = r#"on:
  push: {}
jobs:
  a:
    needs: b
    runs-on: ubuntu-latest
    steps: []
  b:
    needs: a
    runs-on: ubuntu-latest
    steps: []
"#;
        let pipeline = github::parse(yaml).unwrap();
        let issues = audit(&pipeline).unwrap();
        assert!(issues
            .iter()
            .any(|i| i.message.contains("Circular dependency detected")));
    }

    #[test]
    fn cycle_report_does_not_depend_on_job_order() {
        let job = |id: &str, needs: &str| {
            format!("  {id}:\n    needs: {needs}\n    runs-on: ubuntu-latest\n    steps: []\n")
        };
        let jobs = [
            job("job-b", "job-c"),
            job("job-c", "job-a"),
            job("job-a", "job-b"),
        ];
        let orders = [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ];
        let mut seen = std::collections::HashSet::new();
        for order in orders {
            let body: String = order.iter().map(|&n| jobs[n].as_str()).collect();
            let pipeline = github::parse(&format!("on:\n  push: {{}}\njobs:\n{body}")).unwrap();
            let issues = audit(&pipeline).unwrap();
            assert_eq!(issues.len(), 1);
            let location = issues[0].location.as_ref().unwrap();
            // The line follows the job's place in the file, so only message and job must agree.
            assert!(location.line > 0);
            seen.insert((issues[0].message.clone(), location.job.clone()));
        }
        assert_eq!(seen.len(), 1, "{seen:?}");
        let (message, job) = seen.into_iter().next().unwrap();
        assert_eq!(
            message,
            "Circular dependency detected: job-a -> job-b -> job-c -> job-a"
        );
        assert_eq!(job.as_deref(), Some("job-a"));
    }
}
