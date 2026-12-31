//! GitLab CI parser - converts GitLab CI YAML to common Pipeline model
//!
//! Parses GitLab CI configuration files into the common Pipeline representation.
//! Supports:
//! - `stages` definitions
//! - Job definitions with `script`, `before_script`, `after_script`
//! - Dependency chains via `needs` or `dependencies` keywords
//! - Environment variables at global and job levels
//! - Docker image references via `image` keyword
//! - Service definitions
//! - `include` block parsing (local + remote detection)
//! - `extends:` support with GitLab's deep merge
//! - Hidden job filtering (keys starting with `.`)
//! - `rules:` block parsing per job
//! - Top-level `workflow:rules:` parsing

use crate::error::Result;
use crate::models::{EnvVar, Job, Pipeline, Provider, RuleCondition, Step};
use serde_yaml::{Mapping, Value};
use std::collections::{HashMap, HashSet};

/// Information about included files from `include:` blocks
#[derive(Debug, Clone, Default)]
pub struct IncludeInfo {
    /// Local file paths included
    pub local: Vec<String>,
    /// Remote URLs included
    pub remote: Vec<String>,
    /// Project-based includes (project::path)
    pub project: Vec<String>,
}

/// GitLab follows at most this many levels of `extends`, and refuses a file that has more.
const MAX_EXTENDS: usize = 11;

/// Resolve `extends:` the way GitLab does (task 2.1)
///
/// Handles both `extends: .base` (single string) and `extends: [.base, .deploy]` (list), and parents that extend
/// others in turn. Mappings are merged key by key, and anything else is replaced: a later parent wins over an earlier
/// one, the job itself wins over all of them, and `null` takes a key away. A loop, a parent that is not in this file
/// and a level past GitLab's limit are left out.
fn resolve_extends(mapping: &Mapping) -> Mapping {
    let mut done = HashMap::new();
    for (key, _) in mapping {
        if let Some(name) = key.as_str() {
            resolve_entry(name, mapping, &mut done);
        }
    }
    mapping
        .iter()
        .map(
            |(key, value)| match key.as_str().and_then(|name| done.remove(name)) {
                Some((_, mut entry)) => {
                    entry.retain(|_, v| !v.is_null());
                    (key.clone(), Value::Mapping(entry))
                }
                None => (key.clone(), value.clone()),
            },
        )
        .collect()
}

/// Add `name` and everything it extends to `done`, as (levels of `extends` above it, merged entry). Each entry is
/// merged once, however many others share it, and `path` stands in for recursion, so a long chain is no problem.
fn resolve_entry<'a>(
    name: &'a str,
    all: &'a Mapping,
    done: &mut HashMap<&'a str, (usize, Mapping)>,
) {
    let entry = |name: &str| all.get(name).and_then(Value::as_mapping);
    let mut path = vec![name];
    let mut on_path = HashSet::from([name]);
    while let Some(&name) = path.last() {
        let own = entry(name).filter(|_| !done.contains_key(name));
        if let Some(own) = own {
            let parents: Vec<&str> = match own.get("extends") {
                Some(Value::String(parent)) => vec![parent.as_str()],
                Some(Value::Sequence(list)) => list.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            let waiting = parents
                .iter()
                .find(|p| !done.contains_key(*p) && !on_path.contains(*p) && entry(p).is_some());
            if let Some(parent) = waiting {
                path.push(parent);
                on_path.insert(parent);
                continue;
            }
            let mut merged = Mapping::new();
            let mut levels = 0;
            for (above, parent) in parents.iter().filter_map(|p| done.get(p)) {
                if *above < MAX_EXTENDS {
                    deep_merge(&mut merged, parent);
                    levels = levels.max(above + 1);
                }
            }
            deep_merge(&mut merged, own);
            merged.remove("extends");
            done.insert(name, (levels, merged));
        }
        path.pop();
        on_path.remove(name);
    }
}

/// Put `from` over `into`: mappings key by key, everything else replaced.
fn deep_merge(into: &mut Mapping, from: &Mapping) {
    for (key, value) in from {
        match (into.get_mut(key), value) {
            (Some(Value::Mapping(old)), Value::Mapping(new)) => deep_merge(old, new),
            _ => {
                into.insert(key.clone(), value.clone());
            }
        }
    }
}

/// Parse top-level `workflow:rules:` block (task 2.4)
fn parse_workflow_rules(mapping: &serde_yaml::Mapping) -> Vec<RuleCondition> {
    let workflow_val = match mapping.get(Value::String("workflow".to_string())) {
        Some(v) => v,
        None => return Vec::new(),
    };

    let workflow_map = match workflow_val.as_mapping() {
        Some(m) => m,
        None => return Vec::new(),
    };

    let rules_val = match workflow_map.get(Value::String("rules".to_string())) {
        Some(Value::Sequence(seq)) => seq,
        _ => return Vec::new(),
    };

    rules_val.iter().filter_map(parse_rule_condition).collect()
}

/// Parse a `rules:` block for a job (task 2.3)
fn parse_rules(mapping: &serde_yaml::Mapping) -> Vec<RuleCondition> {
    let rules_val = match mapping.get(Value::String("rules".to_string())) {
        Some(Value::Sequence(seq)) => seq,
        _ => return Vec::new(),
    };

    rules_val.iter().filter_map(parse_rule_condition).collect()
}

/// Parse a single rule condition from a YAML mapping
fn parse_rule_condition(rule_val: &Value) -> Option<RuleCondition> {
    let rule_map = rule_val.as_mapping()?;

    let when = rule_map
        .get(Value::String("when".to_string()))
        .and_then(|v| v.as_str())
        .map(String::from);

    let if_condition = rule_map
        .get(Value::String("if".to_string()))
        .and_then(|v| v.as_str())
        .map(String::from);

    let exists = rule_map
        .get(Value::String("exists".to_string()))
        .and_then(|v| {
            if let Value::Sequence(seq) = v {
                let paths: Vec<String> = seq
                    .iter()
                    .filter_map(|p| p.as_str().map(String::from))
                    .collect();
                if paths.is_empty() {
                    None
                } else {
                    Some(paths)
                }
            } else {
                None
            }
        });

    let allow_failure = rule_map
        .get(Value::String("allow_failure".to_string()))
        .and_then(|v| v.as_bool());

    if when.is_some() || if_condition.is_some() || exists.is_some() || allow_failure.is_some() {
        Some(RuleCondition {
            when,
            if_condition,
            exists,
            allow_failure,
        })
    } else {
        None
    }
}

/// Parse GitLab CI configuration YAML content
///
/// Converts GitLab CI syntax to the common Pipeline model.
/// Note: `include:` blocks are parsed for detection but external files are NOT loaded.
pub fn parse(content: &str) -> Result<Pipeline> {
    let yaml: Value = serde_yaml::from_str(content)?;
    let mapping = yaml.as_mapping().ok_or_else(|| {
        crate::error::PipecheckError::InvalidPipeline("Expected YAML mapping".to_string())
    })?;

    // Parse global env vars
    let mut env = Vec::new();
    if let Some(env_val) = mapping.get("variables") {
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

    // Parse global image
    let global_image = mapping.get("image").and_then(|v| {
        if let Value::String(s) = v {
            Some(s.clone())
        } else if let Value::Mapping(m) = v {
            if let Some(Value::String(s)) = m.get(Value::String("name".to_string())) {
                Some(s.clone())
            } else {
                None
            }
        } else {
            None
        }
    });

    // Parse top-level workflow:rules (task 2.4)
    let workflow_rules = parse_workflow_rules(mapping);

    // Resolve extends: merge parent fields into child jobs (task 2.1)
    let resolved = resolve_extends(mapping);

    // Filter out hidden jobs (task 2.2) — keys starting with '.'
    let reserved = vec![
        "stages",
        "variables",
        "image",
        "before_script",
        "after_script",
        "cache",
        "services",
        "include",
        "default",
    ];

    let mut jobs = Vec::new();

    for (key, value) in &resolved {
        let key_str = match key.as_str() {
            Some(s) => s,
            None => continue,
        };

        // Skip reserved top-level keys
        if reserved.contains(&key_str) || key_str == "workflow" {
            continue;
        }

        // Skip hidden jobs (task 2.2) — keys starting with '.'
        if key_str.starts_with('.') {
            continue;
        }

        // Each other top-level key is a job
        if let Some(job_map) = value.as_mapping() {
            let mut job = parse_job(key_str, job_map)?;
            // If job doesn't have an image, use global default
            if job.container_image.is_none() {
                job.container_image = global_image.clone();
            }
            jobs.push(job);
        }
    }

    Ok(Pipeline {
        provider: Provider::GitLabCI,
        jobs,
        env,
        source: content.to_string(),
        is_reusable: false,
        workflow_call_inputs: Vec::new(),
        workflow_call_secrets: Vec::new(),
        workflow_rules,
    })
}

/// Parse include blocks to extract referenced files (without loading external content)
///
/// Returns IncludeInfo with detected include references.
/// This does NOT resolve/load external files - just extracts paths for auditing.
pub fn parse_includes(content: &str) -> Result<IncludeInfo> {
    let yaml: Value = serde_yaml::from_str(content)?;
    let mapping = yaml.as_mapping().ok_or_else(|| {
        crate::error::PipecheckError::InvalidPipeline("Expected YAML mapping".to_string())
    })?;

    let mut info = IncludeInfo::default();

    // One entry, or a list of them
    let includes = match mapping.get("include") {
        Some(Value::Sequence(list)) => list.as_slice(),
        Some(one) => std::slice::from_ref(one),
        None => return Ok(info),
    };

    for item in includes {
        match item {
            Value::String(s) => {
                classify_include(s, &mut info);
            }
            Value::Mapping(m) => {
                if let Some(Value::String(s)) = m.get("local") {
                    info.local.push(s.clone());
                }
                if let Some(Value::String(s)) = m.get("remote") {
                    info.remote.push(s.clone());
                }
                if let Some(Value::String(s)) = m.get("project") {
                    if let Some(Value::String(path)) = m.get("file") {
                        info.project.push(format!("{}:{}", s, path));
                    } else {
                        info.project.push(s.clone());
                    }
                }
            }
            _ => {}
        }
    }

    Ok(info)
}

/// Whether the file includes anything, also a `template:` or a `component:`, which [`parse_includes`] leaves out.
pub(crate) fn has_include(content: &str) -> bool {
    let yaml: Value = serde_yaml::from_str(content).unwrap_or_default();
    match yaml.get("include") {
        None | Some(Value::Null) => false,
        Some(Value::Sequence(list)) => !list.is_empty(),
        Some(_) => true,
    }
}

fn classify_include(s: &str, info: &mut IncludeInfo) {
    if s.starts_with("https://") || s.starts_with("http://") {
        info.remote.push(s.to_string());
    } else if s.contains("::") {
        info.project.push(s.to_string());
    } else {
        info.local.push(s.to_string());
    }
}

/// Minutes (rounded up) in a GitLab duration such as `15 minutes`, `1h 30m` or `1 hour and 30 minutes`.
/// `None` when it has no number with a unit we know, so a typo is never taken for a limit.
fn parse_duration_minutes(text: &str) -> Option<u64> {
    let mut seconds = 0.0_f64;
    let mut found = false;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
            i += 1;
        }
        let number: f64 = text[start..i].parse().ok()?;
        while i < bytes.len() && bytes[i] == b' ' {
            i += 1;
        }
        let unit_start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        seconds += number
            * match text[unit_start..i].to_ascii_lowercase().as_str() {
                "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
                "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
                "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
                "d" | "day" | "days" => 86_400.0,
                "w" | "week" | "weeks" => 604_800.0,
                _ => return None,
            };
        found = true;
    }
    found.then(|| (seconds / 60.0).ceil().max(1.0) as u64)
}

fn parse_job(id: &str, map: &serde_yaml::Mapping) -> Result<Job> {
    let mut steps = Vec::new();
    let mut depends_on = Vec::new();
    let mut env = Vec::new();
    let mut container_image: Option<String> = None;
    let mut service_images: Vec<String> = Vec::new();
    let mut timeout_minutes: Option<u64> = None;

    // Parse image
    if let Some(image_val) = map.get("image") {
        if let Value::String(s) = image_val {
            container_image = Some(s.clone());
        } else if let Value::Mapping(m) = image_val {
            if let Some(Value::String(s)) = m.get(Value::String("name".to_string())) {
                container_image = Some(s.clone());
            }
        }
    }

    // Parse timeout
    if let Some(timeout_val) = map.get("timeout") {
        timeout_minutes = match timeout_val {
            Value::Number(n) => n.as_u64(),
            // GitLab writes durations in words: "15 minutes", "1h 30m", "3600 seconds"
            Value::String(s) => parse_duration_minutes(s),
            _ => None,
        };
    }

    // Parse services
    if let Some(Value::Sequence(services)) = map.get("services") {
        for svc in services {
            if let Value::String(s) = svc {
                service_images.push(s.clone());
            } else if let Value::Mapping(m) = svc {
                if let Some(Value::String(s)) = m.get(Value::String("name".to_string())) {
                    service_images.push(s.clone());
                }
            }
        }
    }

    // Parse job-level variables
    if let Some(vars_val) = map.get("variables") {
        if let Some(vars_map) = vars_val.as_mapping() {
            for (k, v) in vars_map {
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

    // Parse dependencies / needs
    if let Some(needs_val) = map.get("needs") {
        if let Value::Sequence(seq) = needs_val {
            for item in seq {
                match item {
                    Value::String(s) => depends_on.push(s.clone()),
                    Value::Mapping(m) => {
                        if let Some(Value::String(s)) = m.get(Value::String("job".to_string())) {
                            depends_on.push(s.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
    } else if let Value::Sequence(seq) = map.get("dependencies").unwrap_or(&Value::Null) {
        for item in seq {
            if let Value::String(s) = item {
                depends_on.push(s.clone());
            }
        }
    }

    // Parse script steps
    for script_key in &["before_script", "script", "after_script"] {
        if let Some(script_val) = map.get(*script_key) {
            let run = match script_val {
                Value::String(s) => s.clone(),
                Value::Sequence(seq) => seq
                    .iter()
                    .map(|v| match v {
                        Value::String(s) => s.clone(),
                        other => format!("{:?}", other),
                    })
                    .collect::<Vec<_>>()
                    .join("\n"),
                other => format!("{:?}", other),
            };

            steps.push(Step {
                name: Some(script_key.to_string()),
                uses: None,
                run: Some(run),
                env: Vec::new(),
                with_inputs: None,
            });
        }
    }

    // Parse trigger
    if let Some(trigger_val) = map.get("trigger") {
        let trigger_str = match trigger_val {
            Value::String(s) => s.clone(),
            Value::Mapping(m) => {
                if let Some(Value::String(s)) = m.get(Value::String("project".to_string())) {
                    format!("project: {}", s)
                } else {
                    format!("{:?}", trigger_val)
                }
            }
            other => format!("{:?}", other),
        };
        steps.push(Step {
            name: Some("trigger".to_string()),
            uses: None,
            run: Some(format!("trigger: {}", trigger_str)),
            env: Vec::new(),
            with_inputs: None,
        });
    }

    // Parse rules (task 2.3)
    let rules = parse_rules(map);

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
        rules,
    })
}

#[cfg(test)]
mod duration_tests {
    use super::parse_duration_minutes as minutes;

    #[test]
    fn words_and_short_forms_become_minutes() {
        assert_eq!(minutes("15 minutes"), Some(15));
        assert_eq!(minutes("1h 30m"), Some(90));
        assert_eq!(minutes("1 hour and 30 minutes"), Some(90));
        assert_eq!(minutes("3600 seconds"), Some(60));
        assert_eq!(minutes("2 hours"), Some(120));
        assert_eq!(minutes("1 day"), Some(1440));
        assert_eq!(minutes("90 seconds"), Some(2), "rounded up, never to zero");
    }

    #[test]
    fn text_with_no_usable_duration_is_not_a_timeout() {
        assert_eq!(minutes("soon"), None);
        assert_eq!(minutes("15 fortnights"), None);
        assert_eq!(minutes(""), None);
    }
}
