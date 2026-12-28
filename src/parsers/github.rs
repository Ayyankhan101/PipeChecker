//! GitHub Actions workflow parser
//!
//! Parses GitHub Actions workflow YAML files into the common Pipeline representation.
//! Supports:
//! - Job definitions with steps
//! - Dependency chains via `needs`
//! - Environment variables at workflow, job, and step levels
//! - Docker container and service image references
//! - `with:` input blocks for secret scanning

use crate::error::Result;
use crate::models::{EnvVar, Job, Pipeline, Provider, Step};
use serde::{Deserialize, Serialize};
use serde_yaml::Value;
use std::collections::HashMap;

/// Represents a GitHub Actions workflow file structure
#[derive(Debug, Deserialize, Serialize)]
struct GitHubWorkflow {
    name: Option<String>,
    #[serde(rename = "on")]
    on: serde_yaml::Value,
    jobs: HashMap<String, serde_yaml::Value>,
    env: Option<HashMap<String, serde_yaml::Value>>,
}

/// Detect and parse `on: workflow_call` trigger for reusable workflows (task 2.5)
///
/// Returns (is_reusable, inputs, secrets).
fn parse_workflow_call(on_val: &Value) -> (bool, Vec<String>, Vec<String>) {
    let on_map = match on_val.as_mapping() {
        Some(m) => m,
        None => return (false, vec![], vec![]),
    };

    let workflow_call_val = match on_map.get("workflow_call") {
        Some(v) => v,
        None => return (false, vec![], vec![]),
    };

    let wc_map = match workflow_call_val.as_mapping() {
        Some(m) => m,
        None => return (true, vec![], vec![]), // `on: workflow_call` with no config
    };

    // Parse inputs
    let inputs = wc_map
        .get("inputs")
        .and_then(|v| v.as_mapping())
        .map(|m| {
            m.keys()
                .filter_map(|k| k.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    // Parse secrets
    let secrets = wc_map
        .get("secrets")
        .and_then(|v| v.as_mapping())
        .map(|m| {
            m.keys()
                .filter_map(|k| k.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();

    (true, inputs, secrets)
}

/// Parse GitHub Actions workflow YAML content
///
/// Converts GitHub Actions syntax to the common Pipeline model.
/// Handles both single and array `needs` specifications.
/// Populates `container_image`, `service_images`, and `with_inputs` fields.
pub fn parse(content: &str) -> Result<Pipeline> {
    let workflow: GitHubWorkflow = serde_yaml::from_str(content)?;

    // Parse reusable workflow info (task 2.5)
    let (is_reusable, workflow_call_inputs, workflow_call_secrets) =
        parse_workflow_call(&workflow.on);

    let mut jobs = Vec::new();

    // The workflow's jobs arrive in a hash map, whose order changes from run to run. Sort them so every
    // check reports its findings in the same order each time.
    let mut entries: Vec<_> = workflow.jobs.into_iter().collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (job_id, job_val) in entries {
        let job_map = job_val
            .as_mapping()
            .cloned()
            .unwrap_or_else(serde_yaml::Mapping::new);

        let job_name = job_map
            .get(Value::String("name".into()))
            .and_then(|v| v.as_str())
            .map(String::from);

        // Parse needs
        let depends_on = match job_map.get(Value::String("needs".into())) {
            Some(Value::String(s)) => vec![s.clone()],
            Some(Value::Sequence(seq)) => seq
                .iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect(),
            _ => Vec::new(),
        };

        // Parse container image
        let container_image = job_map
            .get(Value::String("container".into()))
            .and_then(|v| {
                if let Some(container_map) = v.as_mapping() {
                    container_map
                        .get(Value::String("image".into()))
                        .and_then(|v| {
                            if let Some(image_map) = v.as_mapping() {
                                image_map
                                    .get(Value::String("name".into()))
                                    .and_then(|v| v.as_str().map(String::from))
                            } else {
                                v.as_str().map(String::from)
                            }
                        })
                } else {
                    v.as_str().map(String::from)
                }
            });

        // Parse service images
        let mut service_images = Vec::new();
        if let Some(services) = job_map.get(Value::String("services".into())) {
            if let Some(services_map) = services.as_mapping() {
                for (_key, val) in services_map {
                    if let Some(svc_map) = val.as_mapping() {
                        if let Some(img) = svc_map
                            .get(Value::String("image".into()))
                            .and_then(|v| v.as_str())
                        {
                            service_images.push(img.to_string());
                        }
                    }
                }
            }
        }

        // Parse steps
        let steps = match job_map.get(Value::String("steps".into())) {
            Some(Value::Sequence(steps_seq)) => steps_seq
                .iter()
                .map(|s| {
                    let step_map = s
                        .as_mapping()
                        .cloned()
                        .unwrap_or_else(serde_yaml::Mapping::new);

                    let step_name = step_map
                        .get(Value::String("name".into()))
                        .and_then(|v| v.as_str())
                        .map(String::from);

                    let uses = step_map
                        .get(Value::String("uses".into()))
                        .and_then(|v| v.as_str())
                        .map(String::from);

                    let run = step_map
                        .get(Value::String("run".into()))
                        .and_then(|v| v.as_str())
                        .map(String::from);

                    let with_inputs = step_map.get(Value::String("with".into())).cloned();

                    Step {
                        name: step_name,
                        uses,
                        run,
                        env: parse_env_map(step_map.get(Value::String("env".into()))),
                        with_inputs,
                    }
                })
                .collect(),
            _ => Vec::new(),
        };

        // Parse timeout-minutes
        let timeout_minutes = job_map
            .get(Value::String("timeout-minutes".into()))
            .and_then(|v| v.as_u64());

        let job_env = parse_env_map(job_map.get(Value::String("env".into())));

        let reusable_workflow = job_map
            .get(Value::String("uses".into()))
            .and_then(|v| v.as_str())
            .map(String::from);

        jobs.push(Job {
            reusable_workflow,
            id: job_id,
            name: job_name,
            depends_on,
            steps,
            env: job_env,
            container_image,
            service_images,
            timeout_minutes,
            rules: Vec::new(),
        });
    }

    // The workflow-level `env:` is read into a hash map too, so sort it by name for the same reason.
    let mut env = parse_env_map(
        workflow
            .env
            .as_ref()
            .map(|m| serde_yaml::to_value(m).unwrap_or(Value::Null))
            .as_ref(),
    );
    env.sort_by(|a, b| a.key.cmp(&b.key));

    Ok(Pipeline {
        provider: Provider::GitHubActions,
        jobs,
        env,
        source: content.to_string(),
        is_reusable,
        workflow_call_inputs,
        workflow_call_secrets,
        workflow_rules: Vec::new(),
    })
}

/// Parse environment variables from an optional YAML value
fn parse_env_map(val: Option<&Value>) -> Vec<EnvVar> {
    let map = match val.and_then(|v| v.as_mapping()) {
        Some(m) => m,
        None => return Vec::new(),
    };

    map.iter()
        .filter_map(|(k, v)| {
            let key = k.as_str()?.to_string();
            let value_str = super::scalar_text(v);
            let is_secret = value_str.contains("secrets.");
            Some(EnvVar {
                key,
                value: value_str,
                is_secret,
            })
        })
        .collect()
}
