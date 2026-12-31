//! Extended tests for DAG auditor — multi-node cycles, self-loops, complex graphs

use pipechecker::auditors::dag;
use pipechecker::models::{Job, Pipeline, Provider};

#[test]
fn test_self_loop() {
    let pipeline = Pipeline {
        provider: Provider::GitHubActions,
        jobs: vec![Job {
            id: "A".to_string(),
            depends_on: vec!["A".to_string()],
            ..Default::default()
        }],
        env: vec![],
        source: "jobs:\n  A:\n    needs: [A]".to_string(),
        ..Default::default()
    };

    let issues = dag::audit(&pipeline).unwrap();
    assert_eq!(issues.len(), 1);
    assert!(issues[0].message.contains("Circular"));
    assert_eq!(
        issues[0].location.as_ref().unwrap().job,
        Some("A".to_string())
    );
}

#[test]
fn test_three_node_cycle() {
    let pipeline = Pipeline {
        provider: Provider::GitHubActions,
        jobs: vec![
            Job {
                id: "A".to_string(),
                depends_on: vec!["B".to_string()],
                ..Default::default()
            },
            Job {
                id: "B".to_string(),
                depends_on: vec!["C".to_string()],
                ..Default::default()
            },
            Job {
                id: "C".to_string(),
                depends_on: vec!["A".to_string()],
                ..Default::default()
            },
        ],
        env: vec![],
        source: "".to_string(),
        ..Default::default()
    };

    let issues = dag::audit(&pipeline).unwrap();
    assert!(!issues.is_empty());
    let jobs_in_issues: Vec<_> = issues
        .iter()
        .filter_map(|i| i.location.as_ref()?.job.as_ref())
        .collect();
    assert!(jobs_in_issues
        .iter()
        .any(|j| j == &&"A".to_string() || j == &&"B".to_string() || j == &&"C".to_string()));
}

#[test]
fn test_four_node_cycle() {
    let pipeline = Pipeline {
        provider: Provider::GitHubActions,
        jobs: vec![
            Job {
                id: "A".to_string(),
                depends_on: vec!["B".to_string()],
                ..Default::default()
            },
            Job {
                id: "B".to_string(),
                depends_on: vec!["C".to_string()],
                ..Default::default()
            },
            Job {
                id: "C".to_string(),
                depends_on: vec!["D".to_string()],
                ..Default::default()
            },
            Job {
                id: "D".to_string(),
                depends_on: vec!["A".to_string()],
                ..Default::default()
            },
        ],
        env: vec![],
        source: "".to_string(),
        ..Default::default()
    };

    let issues = dag::audit(&pipeline).unwrap();
    assert!(!issues.is_empty());
}

#[test]
fn test_multiple_independent_cycles() {
    let pipeline = Pipeline {
        provider: Provider::GitHubActions,
        jobs: vec![
            Job {
                id: "A".to_string(),
                depends_on: vec!["A".to_string()],
                ..Default::default()
            },
            Job {
                id: "B".to_string(),
                depends_on: vec!["C".to_string()],
                ..Default::default()
            },
            Job {
                id: "C".to_string(),
                depends_on: vec!["B".to_string()],
                ..Default::default()
            },
        ],
        env: vec![],
        source: "".to_string(),
        ..Default::default()
    };

    let issues = dag::audit(&pipeline).unwrap();
    assert!(issues.len() >= 2);
    let messages: Vec<_> = issues.iter().map(|i| i.message.clone()).collect();
    assert!(messages.iter().any(|m| m.contains("A")));
    assert!(messages.iter().any(|m| m.contains("B") || m.contains("C")));
}

#[test]
fn test_large_dag_no_cycles() {
    let mut jobs = Vec::new();
    let mut prev: Option<String> = None;
    for i in 0..20 {
        let id = format!("job{}", i);
        let depends_on = if let Some(p) = prev.take() {
            vec![p]
        } else {
            vec![]
        };
        prev = Some(id.clone());
        jobs.push(Job {
            id,
            depends_on,
            ..Default::default()
        });
    }
    let pipeline = Pipeline {
        provider: Provider::GitHubActions,
        jobs,
        env: vec![],
        source: "".to_string(),
        ..Default::default()
    };

    let issues = dag::audit(&pipeline).unwrap();
    assert!(
        issues.is_empty(),
        "Large DAG with no cycles should produce no issues"
    );
}

#[test]
fn test_indirect_dependency_cycle() {
    let pipeline = Pipeline {
        provider: Provider::GitHubActions,
        jobs: vec![
            Job {
                id: "A".to_string(),
                depends_on: vec!["B".to_string()],
                ..Default::default()
            },
            Job {
                id: "B".to_string(),
                depends_on: vec!["C".to_string()],
                ..Default::default()
            },
            Job {
                id: "C".to_string(),
                depends_on: vec!["A".to_string()],
                ..Default::default()
            },
        ],
        env: vec![],
        source: "".to_string(),
        ..Default::default()
    };

    let issues = dag::audit(&pipeline).unwrap();
    assert!(!issues.is_empty());
}

#[test]
fn test_cycle_location_points_to_job_in_cycle() {
    // Ensure that the reported location's job is one of the jobs in the cycle.
    let pipeline = Pipeline {
        provider: Provider::GitHubActions,
        jobs: vec![
            Job {
                id: "A".to_string(),
                depends_on: vec!["B".to_string()],
                ..Default::default()
            },
            Job {
                id: "B".to_string(),
                depends_on: vec!["A".to_string()],
                ..Default::default()
            },
        ],
        env: vec![],
        source: "jobs:\n  A:\n    needs: [B]\n  B:\n    needs: [A]".to_string(),
        ..Default::default()
    };

    let issues = dag::audit(&pipeline).unwrap();
    assert!(!issues.is_empty());
    let loc_job = issues[0].location.as_ref().unwrap().job.as_ref().unwrap();
    assert!(loc_job == "A" || loc_job == "B");
}

#[test]
fn test_no_cycle_with_diamond_dependency() {
    // Diamond shape: A → B, A → C, B → D, C → D — no cycle
    let pipeline = Pipeline {
        provider: Provider::GitHubActions,
        jobs: vec![
            Job {
                id: "A".to_string(),
                depends_on: vec![],
                ..Default::default()
            },
            Job {
                id: "B".to_string(),
                depends_on: vec!["A".to_string()],
                ..Default::default()
            },
            Job {
                id: "C".to_string(),
                depends_on: vec!["A".to_string()],
                ..Default::default()
            },
            Job {
                id: "D".to_string(),
                depends_on: vec!["B".to_string(), "C".to_string()],
                ..Default::default()
            },
        ],
        env: vec![],
        source: "".to_string(),
        ..Default::default()
    };

    let issues = dag::audit(&pipeline).unwrap();
    assert!(
        issues.is_empty(),
        "Diamond dependency DAG should have no cycles"
    );
}

/// Every order of `items`.
fn orders<T: Clone>(items: &[T]) -> Vec<Vec<T>> {
    if items.is_empty() {
        return vec![Vec::new()];
    }
    let mut all = Vec::new();
    for i in 0..items.len() {
        let mut rest = items.to_vec();
        let first = rest.remove(i);
        for mut order in orders(&rest) {
            order.insert(0, first.clone());
            all.push(order);
        }
    }
    all
}

/// The cycle messages for jobs given as (id, needs).
fn cycle_messages(jobs: &[(&str, &[&str])]) -> Vec<String> {
    let pipeline = Pipeline {
        provider: Provider::GitHubActions,
        jobs: jobs
            .iter()
            .map(|(id, needs)| Job {
                id: id.to_string(),
                depends_on: needs.iter().map(|n| n.to_string()).collect(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    dag::audit(&pipeline)
        .unwrap()
        .into_iter()
        .map(|i| i.message)
        .collect()
}

#[test]
fn every_step_of_a_cycle_path_is_a_declared_need() {
    // From `c` the smallest need is `b`, which leads nowhere new: the path has to go on through `d`.
    let jobs: [(&str, &[&str]); 4] = [
        ("a", &["b"]),
        ("b", &["c"]),
        ("c", &["b", "d"]),
        ("d", &["a"]),
    ];
    let every_order = orders(&jobs);
    assert_eq!(every_order.len(), 24);
    for order in every_order {
        let messages = cycle_messages(&order);
        assert_eq!(
            messages,
            ["Circular dependency detected: a -> b -> c -> d -> a"],
            "{order:?}"
        );
        let path: Vec<&str> = messages[0]
            .trim_start_matches("Circular dependency detected: ")
            .split(" -> ")
            .collect();
        for step in path.windows(2) {
            let needs = jobs.iter().find(|(id, _)| *id == step[0]).unwrap().1;
            assert!(needs.contains(&step[1]), "{step:?} is not declared");
        }
    }
}

#[test]
fn a_cycle_path_backs_out_of_a_dead_end() {
    // `c` only leads back to `b`, which is already on the path.
    let jobs: [(&str, &[&str]); 4] = [
        ("a", &["b"]),
        ("b", &["c", "d"]),
        ("c", &["b"]),
        ("d", &["a"]),
    ];
    assert_eq!(
        cycle_messages(&jobs),
        ["Circular dependency detected: a -> b -> d -> a"]
    );
}

#[test]
fn a_job_that_needs_itself_is_the_shortest_cycle() {
    let jobs: [(&str, &[&str]); 2] = [("a", &["a", "b"]), ("b", &["a"])];
    assert_eq!(
        cycle_messages(&jobs),
        ["Circular dependency detected: a -> a"]
    );
}

#[test]
fn a_very_long_cycle_is_reported() {
    let ids: Vec<String> = (0..3000).map(|n| format!("job{n:05}")).collect();
    let jobs = ids
        .iter()
        .enumerate()
        .map(|(n, id)| Job {
            id: id.clone(),
            depends_on: vec![ids[(n + 1) % ids.len()].clone()],
            ..Default::default()
        })
        .collect();
    let issues = dag::audit(&Pipeline {
        provider: Provider::GitHubActions,
        jobs,
        ..Default::default()
    })
    .unwrap();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].message.matches(" -> ").count(), 3000);
}
