//! CI/CD provider parsers - converts provider-specific YAML to common Pipeline model
//!
//! # Providers
//! - GitHub Actions (implemented)
//! - GitLab CI (implemented, with include: support)
//! - CircleCI (implemented)

pub mod circleci;
pub mod github;
pub mod gitlab;

use crate::error::{PipecheckError, Result};
use crate::lines::without_mark;
use crate::models::{Pipeline, Provider};
use serde_yaml::{Mapping, Value};

/// Plain text of a YAML scalar used as a variable value (`20`, `true`), not its Rust debug form (`Number(20)`).
pub(crate) fn scalar_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => String::new(),
        other => format!("{:?}", other),
    }
}

/// The YAML of a GitLab CI or CircleCI file, with its merge keys (`<<: *defaults`) applied. Both services do that, and
/// GitHub does not.
///
/// serde_yaml's own `apply_merge` leaves a merge key that comes from inside the merged mapping, and fails on a value
/// that is not a mapping.
pub(crate) fn read_with_merge_keys(source: &str) -> serde_yaml::Result<Value> {
    let mut yaml = serde_yaml::from_str(source)?;
    apply_merge_keys(&mut yaml);
    Ok(yaml)
}

fn apply_merge_keys(value: &mut Value) {
    match value {
        Value::Sequence(list) => list.iter_mut().for_each(apply_merge_keys),
        Value::Mapping(map) => {
            if map.contains_key("<<") {
                collect_keys(std::mem::take(map), map);
            }
            map.values_mut().for_each(apply_merge_keys);
        }
        _ => {}
    }
}

/// Add the keys of `from` that `all` does not have: first its own, then those of the mapping under its `<<`, or of each
/// mapping in the list there. So a key of the mapping itself wins over a merged one, and an earlier mapping of a list
/// over a later one. Any other value of `<<` stays as it is.
///
/// This goes down through merges within merges and moves each key once. Merging from the inside out would move the keys
/// of a long chain again at every level.
fn collect_keys(from: Mapping, all: &mut Mapping) {
    let mut merged = Vec::new();
    for (key, value) in from {
        match value {
            Value::Mapping(_) if key == "<<" => merged.push(value),
            Value::Sequence(list) if key == "<<" && list.iter().all(Value::is_mapping) => {
                merged = list;
            }
            own => {
                all.entry(key).or_insert(own);
            }
        }
    }
    for part in merged {
        if let Value::Mapping(part) = part {
            collect_keys(part, all);
        }
    }
}

/// Detect CI/CD provider from YAML content
pub fn detect_provider(content: &str) -> Result<Provider> {
    let yaml: Value = serde_yaml::from_str(without_mark(content))?;

    if let Some(map) = yaml.as_mapping() {
        // GitHub Actions: 'on' and ('jobs' or 'runs-on')
        if map.contains_key("on") && (map.contains_key("jobs") || map.contains_key("runs-on")) {
            return Ok(Provider::GitHubActions);
        }

        // GitLab CI
        if (map.contains_key("stages")
            || map.contains_key("image")
            || map.contains_key("before_script"))
            && !map.contains_key("on")
            && !map.contains_key("workflows")
        {
            return Ok(Provider::GitLabCI);
        }

        // CircleCI: 'version' and ('workflows' or 'jobs')
        if map.contains_key("version")
            && (map.contains_key("workflows") || map.contains_key("jobs"))
            && !map.contains_key("on")
        {
            return Ok(Provider::CircleCI);
        }

        // Minimal GitLab CI files can declare jobs without any global settings.
        if map.iter().any(|(name, job)| {
            matches!(name.as_str(), Some(name) if name != "variables")
                && matches!(
                    job.get("script"),
                    Some(Value::String(_) | Value::Sequence(_))
                )
        }) {
            return Ok(Provider::GitLabCI);
        }
    }

    // Fallback to naive string matching
    if content.contains("on:") && (content.contains("jobs:") || content.contains("runs-on:")) {
        Ok(Provider::GitHubActions)
    } else if content.contains("stages:") && content.contains("script:") {
        Ok(Provider::GitLabCI)
    } else if content.contains("version:")
        && (content.contains("workflows:") || content.contains("jobs:"))
    {
        Ok(Provider::CircleCI)
    } else {
        Err(PipecheckError::UnknownProvider(
            "Could not detect CI/CD provider".to_string(),
        ))
    }
}

/// Parse pipeline configuration based on provider. The pipeline's `source` has no byte order mark.
pub fn parse(content: &str, provider: Provider) -> Result<Pipeline> {
    let content = without_mark(content);
    match provider {
        Provider::GitHubActions => github::parse(content),
        Provider::GitLabCI => gitlab::parse(content),
        Provider::CircleCI => circleci::parse(content),
    }
}

#[cfg(test)]
mod merge_key_tests {
    use super::*;

    /// The value of `to` after the merge keys are applied.
    fn merged(yaml: &str) -> Value {
        read_with_merge_keys(yaml).unwrap()["to"].clone()
    }

    fn plain(yaml: &str) -> Value {
        serde_yaml::from_str(yaml).unwrap()
    }

    #[test]
    fn a_merge_inside_a_merge_is_applied() {
        let yaml =
            "a: &a {x: 1, y: 1}\nb: &b\n  <<: *a\n  y: 2\nc: &c\n  <<: *b\nto:\n  <<: *c\n  z: 3\n";
        assert_eq!(merged(yaml), plain("{x: 1, y: 2, z: 3}"));
    }

    #[test]
    fn the_first_of_a_list_wins_and_its_own_merge_counts() {
        let yaml = "a: &a {x: 1}\nb: &b\n  <<: *a\nc: &c {x: 2, y: 2}\nto:\n  <<: [*b, *c]\n";
        assert_eq!(merged(yaml), plain("{x: 1, y: 2}"));
    }

    #[test]
    fn an_own_key_wins_before_and_after_the_merge() {
        for to in ["  x: 0\n  <<: *a\n", "  <<: *a\n  x: 0\n"] {
            let yaml = format!("a: &a {{x: 1, y: 1}}\nto:\n{to}");
            assert_eq!(merged(&yaml), plain("{x: 0, y: 1}"), "{to}");
        }
    }

    #[test]
    fn a_merge_is_applied_inside_lists_and_the_own_keys_come_first() {
        let yaml = "a: &a {b: 1, c: 2}\nto:\n  - first: 0\n    <<: *a\n    last: 3\n";
        let keys: Vec<String> = merged(yaml)[0]
            .as_mapping()
            .unwrap()
            .keys()
            .map(scalar_text)
            .collect();
        assert_eq!(keys, ["first", "last", "b", "c"]);
    }

    /// There is nothing to merge, so it stays, and the file can still be read.
    #[test]
    fn any_other_value_is_left_alone() {
        for to in [
            "{<<: text, x: 1}",
            "{<<: [1, 2], x: 1}",
            "{<<: , x: 1}",
            "{<<: [{y: 1}, text], x: 1}",
            "{<<: !reference [.a, b], x: 1}",
        ] {
            assert_eq!(merged(&format!("to: {to}\n")), plain(to), "{to}");
        }
    }
}
