//! CircleCI parser - converts CircleCI config YAML to common Pipeline model
//!
//! Parses CircleCI configuration files into the common Pipeline representation.
//! Supports:
//! - `version` field
//! - `workflows` with job orchestration
//! - `jobs` definitions with `steps`
//! - `executors` for Docker images
//! - Environment variables at workflow, job, and step levels
//! - Docker executor image references

use crate::error::Result;
use crate::models::{EnvVar, Job, Pipeline, Provider, Step};
use serde_yaml::{Mapping, Value};
use std::collections::{HashMap, HashSet};

/// Parse CircleCI configuration YAML content
///
/// Converts CircleCI syntax to the common Pipeline model.
pub fn parse(content: &str) -> Result<Pipeline> {
    let yaml = super::read_with_merge_keys(content)?;
    let mapping = yaml.as_mapping().ok_or_else(|| {
        crate::error::PipecheckError::InvalidPipeline("Expected YAML mapping".to_string())
    })?;

    // Parse global env vars (from top-level environment key)
    let mut env = Vec::new();
    if let Some(env_val) = mapping.get("environment") {
        if let Some(env_map) = env_val.as_mapping() {
            for (k, v) in env_map {
                if let Some(key) = k.as_str() {
                    let value = super::scalar_text(v);
                    env.push(EnvVar {
                        key: key.to_string(),
                        value,
                        is_secret: false,
                    });
                }
            }
        }
    }

    // What each job waits for, over all workflows
    let needs = needs_by_job(&workflows_in(mapping));

    // Parse jobs
    let mut jobs = Vec::new();
    if let Some(jobs_val) = mapping.get("jobs") {
        if let Some(jobs_map) = jobs_val.as_mapping() {
            for (key, value) in jobs_map {
                let id = match key.as_str() {
                    Some(s) => s.to_string(),
                    None => continue,
                };

                let job_map = match value.as_mapping() {
                    Some(m) => m,
                    None => continue,
                };

                let job = parse_job(&id, job_map, &needs)?;
                jobs.push(job);
            }
        }
    }

    Ok(Pipeline {
        provider: Provider::CircleCI,
        jobs,
        env,
        source: content.to_string(),
        is_reusable: false,
        workflow_call_inputs: Vec::new(),
        workflow_call_secrets: Vec::new(),
        workflow_rules: Vec::new(),
    })
}

/// One entry of a workflow's `jobs:` list.
pub(crate) struct Invocation {
    /// What `requires` calls it: its `name:`, its matrix `alias:`, or the job itself.
    pub name: String,
    /// The job under `jobs:` it runs. `None` for an approval step, for a job that comes from an orb, and for one that
    /// is not defined.
    pub job: Option<String>,
    /// The job it should run when nothing defines that: it is not under `jobs:`, and not an approval or an orb job.
    pub undefined: Option<String>,
    /// Whether the job is one of an orb that the config names under `orbs:`: `orb/job`.
    pub from_orb: bool,
    pub approval: bool,
    pub requires: Vec<String>,
}

/// A workflow. `requires` only reaches entries of the same workflow, so each one is a graph of its own.
pub(crate) struct Workflow {
    pub name: String,
    pub invocations: Vec<Invocation>,
    /// CircleCI may know names here that this file does not spell out (a matrix, a `<< parameter >>`, a merge key
    /// that could not be applied, a job used twice, a job group), so a name that is not found is no proof of a mistake.
    pub open_ended: bool,
}

/// The workflows of a CircleCI pipeline; none for another provider.
pub(crate) fn workflows(pipeline: &Pipeline) -> Vec<Workflow> {
    if pipeline.provider != Provider::CircleCI {
        return Vec::new();
    }
    match super::read_with_merge_keys(&pipeline.source) {
        Ok(Value::Mapping(config)) => workflows_in(&config),
        _ => Vec::new(),
    }
}

fn workflows_in(config: &Mapping) -> Vec<Workflow> {
    let section = |name: &str| config.get(name).and_then(Value::as_mapping);
    let defines = |part: &str, name: &str| section(part).is_some_and(|m| m.contains_key(name));
    let Some(all) = section("workflows") else {
        return Vec::new();
    };
    // a merge key can bring in jobs, and a file without `jobs:` is a part of a config
    let lists_all_jobs = section("jobs").is_some_and(|jobs| !jobs.contains_key("<<"));
    all.iter()
        .filter_map(|(name, body)| {
            let Some(Value::Sequence(entries)) = body.get("jobs") else {
                return None;
            };
            let mut open_ended = false;
            let mut invocations: Vec<Invocation> = Vec::new();
            for entry in entries {
                let (key, settings) = match entry {
                    Value::String(key) => (key.as_str(), None),
                    Value::Mapping(m) => match m.iter().next() {
                        Some((Value::String(key), settings)) => {
                            (key.as_str(), settings.as_mapping())
                        }
                        _ => continue,
                    },
                    _ => continue,
                };
                let setting = |name: &str| settings.and_then(|s| s.get(name));
                let matrix = setting("matrix");
                let called = match matrix {
                    Some(matrix) => matrix.get("alias"),
                    None => setting("name"),
                };
                let name = called.and_then(Value::as_str).unwrap_or(key);
                let requires: Vec<String> = setting("requires")
                    .and_then(Value::as_sequence)
                    .into_iter()
                    .flatten()
                    // `- build`, or `- build: [failed]` to wait for a certain result
                    .filter_map(|r| match r {
                        Value::Mapping(m) => m.keys().next()?.as_str(),
                        other => other.as_str(),
                    })
                    .map(str::to_string)
                    .collect();
                open_ended |= matrix.is_some()
                    || setting("<<").is_some()
                    || defines("job-groups", key)
                    || [key, name].iter().any(|n| n.contains("<<"))
                    || requires.iter().any(|r| r.contains("<<"));
                let approval = setting("type").and_then(Value::as_str) == Some("approval");
                let defined = defines("jobs", key);
                let orb = key.split_once('/').map(|(orb, _)| orb);
                let undefined = lists_all_jobs && !defined && !approval && orb.is_none();
                invocations.push(Invocation {
                    name: name.to_string(),
                    job: (!approval && defined).then(|| key.to_string()),
                    undefined: undefined.then(|| key.to_string()),
                    from_orb: !defined && !approval && orb.is_some_and(|orb| defines("orbs", orb)),
                    approval,
                    requires,
                });
            }
            open_ended |= number_repeats(&mut invocations);
            Some(Workflow {
                name: super::scalar_text(name),
                invocations,
                open_ended,
            })
        })
        .collect()
}

/// Entries that share a name become `build-1`, `build-2`, the way CircleCI numbers them. True when there were any.
fn number_repeats(invocations: &mut [Invocation]) -> bool {
    let mut uses: HashMap<String, usize> = HashMap::new();
    for i in invocations.iter() {
        *uses.entry(i.name.clone()).or_default() += 1;
    }
    uses.retain(|_, count| *count > 1);
    let mut numbered: HashMap<String, usize> = HashMap::new();
    for i in invocations
        .iter_mut()
        .filter(|i| uses.contains_key(&i.name))
    {
        let n = numbered.entry(i.name.clone()).or_default();
        *n += 1;
        i.name = format!("{}-{n}", i.name);
    }
    !uses.is_empty()
}

/// The jobs each job waits for in any workflow, by their id under `jobs:`. An approval step or an orb job is not a
/// job of this file, so what it waits for in turn takes its place. A name that nothing in the workflow has is kept,
/// unless CircleCI may still know it.
///
/// This is one list per job for the views that draw a pipeline as one graph. Two workflows may run the same jobs in
/// opposite orders, so it can hold a loop that no run has: look for cycles in [`workflows`] instead.
fn needs_by_job(workflows: &[Workflow]) -> HashMap<String, Vec<String>> {
    let mut all: HashMap<String, Vec<String>> = HashMap::new();
    for workflow in workflows {
        let by_name: HashMap<&str, &Invocation> = workflow
            .invocations
            .iter()
            .map(|i| (i.name.as_str(), i))
            .collect();
        for invocation in &workflow.invocations {
            let Some(job) = &invocation.job else { continue };
            let needs = all.entry(job.clone()).or_default();
            let mut seen = HashSet::new();
            let mut todo: Vec<&String> = invocation.requires.iter().rev().collect();
            while let Some(name) = todo.pop() {
                if !seen.insert(name) {
                    continue;
                }
                let need = match by_name.get(name.as_str()) {
                    Some(Invocation { job: Some(id), .. }) => id,
                    Some(step) if step.undefined.is_some() && !workflow.open_ended => name,
                    Some(step) => {
                        todo.extend(step.requires.iter().rev());
                        continue;
                    }
                    None if workflow.open_ended => continue,
                    None => name,
                };
                if need != job && !needs.contains(need) {
                    needs.push(need.clone());
                }
            }
        }
    }
    all
}

fn parse_job(
    id: &str,
    map: &serde_yaml::Mapping,
    needs: &HashMap<String, Vec<String>>,
) -> Result<Job> {
    let mut steps = Vec::new();
    let mut env = Vec::new();
    let mut container_image: Option<String> = None;
    let mut service_images: Vec<String> = Vec::new();

    // Parse executor (Docker image)
    if let Some(executor_val) = map.get("executor") {
        if let Value::Mapping(m) = executor_val {
            if let Some(Value::String(s)) = m.get(Value::String("name".to_string())) {
                container_image = Some(format!("executor:{}", s));
            }
        } else if let Value::String(s) = executor_val {
            // Named executor reference - check top-level executors
            container_image = Some(format!("executor:{}", s));
        }
    }

    // Parse docker executor (inline)
    if let Some(Value::Sequence(docker_list)) = map.get("docker") {
        for (idx, docker_entry) in docker_list.iter().enumerate() {
            if let Value::Mapping(m) = docker_entry {
                if let Some(Value::String(s)) = m.get(Value::String("image".to_string())) {
                    if idx == 0 {
                        container_image = Some(s.clone());
                    } else {
                        service_images.push(s.clone());
                    }
                }
            }
        }
    }

    // Parse job-level environment
    if let Some(env_val) = map.get("environment") {
        if let Some(env_map) = env_val.as_mapping() {
            for (k, v) in env_map {
                if let Some(key) = k.as_str() {
                    let value = super::scalar_text(v);
                    env.push(EnvVar {
                        key: key.to_string(),
                        value,
                        is_secret: false,
                    });
                }
            }
        }
    }

    // Parse steps
    if let Value::Sequence(step_list) = map.get("steps").unwrap_or(&Value::Null) {
        for (idx, step_val) in step_list.iter().enumerate() {
            match step_val {
                Value::String(s) => {
                    steps.push(Step {
                        name: Some(format!("step-{}", idx)),
                        uses: None,
                        run: Some(s.clone()),
                        env: Vec::new(),
                        with_inputs: None,
                    });
                }
                Value::Mapping(m) => {
                    if let Some(Value::String(step_name)) = m.keys().next() {
                        // Check for special step types
                        if step_name == "run" {
                            let run = match m.get(Value::String(step_name.clone())) {
                                Some(Value::String(s)) => s.clone(),
                                Some(Value::Mapping(run_map)) => {
                                    if let Some(cmd) =
                                        run_map.get(Value::String("command".to_string()))
                                    {
                                        match cmd {
                                            Value::String(s) => s.clone(),
                                            other => format!("{:?}", other),
                                        }
                                    } else {
                                        format!("{:?}", m)
                                    }
                                }
                                Some(other) => format!("{:?}", other),
                                None => format!("{:?}", m),
                            };
                            steps.push(Step {
                                name: Some(format!("step-{}", idx)),
                                uses: None,
                                run: Some(run),
                                env: Vec::new(),
                                with_inputs: None,
                            });
                        } else if step_name == "checkout" {
                            steps.push(Step {
                                name: Some("checkout".to_string()),
                                uses: Some("circleci/checkout".to_string()),
                                run: None,
                                env: Vec::new(),
                                with_inputs: None,
                            });
                        } else if step_name == "save_cache"
                            || step_name == "restore_cache"
                            || step_name == "store_artifacts"
                            || step_name == "store_test_results"
                        {
                            steps.push(Step {
                                name: Some(step_name.clone()),
                                uses: Some(format!("circleci/{}", step_name)),
                                run: None,
                                env: Vec::new(),
                                with_inputs: Some(step_val.clone()),
                            });
                        } else {
                            // Custom orb command or step
                            let step_config = m.get(Value::String(step_name.clone()));
                            steps.push(Step {
                                name: Some(step_name.clone()),
                                uses: Some(step_name.clone()),
                                run: step_config.map(|v| format!("{:?}", v)),
                                env: Vec::new(),
                                with_inputs: step_config.cloned(),
                            });
                        }
                    }
                }
                _ => {}
            }
        }
    }

    let depends_on = needs.get(id).cloned().unwrap_or_default();

    // Parse CircleCI's `max_time` (equivalent to timeout-minutes)
    let timeout_minutes = map.get("max_time").and_then(|v| v.as_u64());

    Ok(Job {
        reusable_workflow: None,
        id: id.to_string(),
        name: None,
        depends_on,
        steps,
        env,
        container_image,
        service_images,
        timeout_minutes,
        rules: Vec::new(),
    })
}
