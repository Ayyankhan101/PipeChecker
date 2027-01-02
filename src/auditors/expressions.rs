//! Expression auditor (PC033 and PC034, GitHub Actions only).
//!
//! - PC033: an expression reads `steps.x`, `needs.x` or `inputs.x`, and there is no such step, needed job or input.
//!   GitHub does not complain: a name that does not exist gives an empty value.
//! - PC034: an `if:` with text outside its `${{ }}`. GitHub then builds a string, and a string that is not empty is
//!   true, so the condition never stops anything.
//!
//! It reads the YAML itself, not the [`Pipeline`] model, which has no step ids and no `workflow_dispatch` inputs.
//! `matrix.x` is left out on purpose: projects leave a matrix value empty for some of the combinations.
//! A condition that only ends in a line break (`if: |`) is left out too: GitHub's answer to it is not documented.

use crate::error::Result;
use crate::lines;
use crate::models::{rule_codes, Issue, Location, Pipeline, Severity};
use regex::Regex;
use serde_yaml::{Mapping, Value};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

/// One `${{ }}`; group 1 is the text inside. A `}}` inside a quoted string does not end it.
pub(super) fn expression() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\$\{\{((?:'[^']*'|[^'])*?)\}\}").unwrap())
}

pub(super) fn quoted() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"'[^']*'").unwrap())
}

fn reference() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(steps|needs|inputs)\s*\.\s*([a-z_][a-z0-9_\-]*)").unwrap()
    })
}

/// Every `steps.x`, `needs.x` and `inputs.x` in `text`, as (context, name) in lower case: GitHub ignores the case.
/// `github.event.inputs.x` is another context, so a name after a dot or a hyphen does not count.
fn references(text: &str) -> Vec<(String, String)> {
    reference()
        .captures_iter(text)
        .filter(|c| {
            let before = text[..c.get(0).unwrap().start()].trim_end();
            !before.ends_with(['.', '-'])
        })
        .map(|c| (c[1].to_lowercase(), c[2].to_lowercase()))
        .collect()
}

/// The references in these expressions, each once. Text in quotes is not a reference.
fn unique_references(expressions: &[String]) -> Vec<(String, String)> {
    let mut unique = Vec::new();
    for text in expressions {
        for found in references(&quoted().replace_all(text, "''")) {
            if !unique.contains(&found) {
                unique.push(found);
            }
        }
    }
    unique
}

/// Adds the text inside every `${{ }}` of `value`.
fn collect_expressions(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) => {
            out.extend(expression().captures_iter(text).map(|c| c[1].to_string()))
        }
        Value::Sequence(items) => items.iter().for_each(|v| collect_expressions(v, out)),
        Value::Mapping(map) => map.values().for_each(|v| collect_expressions(v, out)),
        _ => {}
    }
}

/// Whether an expression on this line reads `wanted`. The same words outside `${{ }}` are text.
fn reads_in_braces(line: &str, wanted: &(String, String)) -> bool {
    let inside: Vec<String> = expression()
        .captures_iter(line)
        .map(|c| c[1].to_string())
        .collect();
    unique_references(&inside).contains(wanted)
}

/// A step as written in the file.
pub(super) struct RawStep<'a> {
    /// Its place in the job's `steps:`. For a step of a `parallel:` group, the place of the group.
    index: usize,
    /// Its place in the `parallel:` group, when it is in one.
    in_group: Option<usize>,
    pub(super) keys: &'a Mapping,
}

impl RawStep<'_> {
    /// Where `key:` of this step is written. For a group written on one line, where the group is.
    pub(super) fn line(&self, pipeline: &Pipeline, job_id: &str, key: &str) -> (usize, usize) {
        let Some(place) = self.in_group else {
            return pipeline.step_line(job_id, self.index, key);
        };
        let group = pipeline.step_line(job_id, self.index, "parallel");
        line_in_group(&pipeline.source, group.0, place, key).unwrap_or(group)
    }
}

/// Where `key:` of the step at `place` is written, in the list under the `parallel:` on line `group`. Lines
/// and columns count from 1.
fn line_in_group(source: &str, group: usize, place: usize, key: &str) -> Option<(usize, usize)> {
    // YAML puts the list at or right of the key itself, which stands after the dash of `- parallel:`
    let head = source.lines().nth(group.checked_sub(1)?)?;
    let after_dash = head.trim_start();
    let after_dash = after_dash
        .strip_prefix("- ")
        .map_or(after_dash, str::trim_start);
    let group_indent = head.len() - after_dash.len();
    let prefix = format!("{key}:");
    let mut list_indent = None;
    let mut key_indent = 0;
    let mut steps_seen = 0;
    for (idx, line) in source.lines().enumerate().skip(group) {
        let mut text = line.trim_start();
        if text.is_empty() || text.starts_with('#') {
            continue;
        }
        let mut indent = line.len() - text.len();
        let list_indent = *list_indent.get_or_insert(indent);
        if list_indent < group_indent {
            return None; // not under `parallel:`, so the group is written on one line
        }
        if indent <= list_indent {
            // at this depth only the next step of the group may follow; anything else ends the group
            text = text
                .strip_prefix("- ")
                .filter(|_| indent == list_indent)?
                .trim_start();
            indent = line.len() - text.len();
            key_indent = indent;
            steps_seen += 1;
        }
        if steps_seen == place + 1 && indent == key_indent && text.starts_with(&prefix) {
            return Some((idx + 1, indent + 1));
        }
    }
    None
}

/// The steps of a job, with those inside a `parallel:` group.
pub(super) fn steps_of(job: &Value) -> Vec<RawStep<'_>> {
    /// `outer` is the step that holds this list: its place in the job, and its place in a group.
    fn add<'a>(
        list: Option<&'a Value>,
        outer: Option<(usize, Option<usize>)>,
        out: &mut Vec<RawStep<'a>>,
    ) {
        let Some(list) = list.and_then(Value::as_sequence) else {
            return;
        };
        for (place, step) in list.iter().enumerate() {
            let Some(keys) = step.as_mapping() else {
                continue;
            };
            let (index, in_group) = match outer {
                None => (place, None),
                Some((index, in_group)) => (index, in_group.or(Some(place))),
            };
            out.push(RawStep {
                index,
                in_group,
                keys,
            });
            add(keys.get("parallel"), Some((index, in_group)), out);
        }
    }
    let mut out = Vec::new();
    add(job.get("steps"), None, &mut out);
    out
}

/// The first line of the job that `wanted` accepts; comments are skipped. Lines count from 1.
fn line_in_job(
    pipeline: &Pipeline,
    job_id: &str,
    wanted: impl Fn(&str) -> bool,
) -> Option<(usize, usize)> {
    let (header, job_indent) = lines::job_header(&pipeline.source, job_id)?;
    pipeline
        .source
        .lines()
        .enumerate()
        .skip(header + 1)
        .map(|(idx, line)| (idx, line, line.trim_start()))
        .filter(|(_, _, text)| !text.is_empty() && !text.starts_with('#'))
        .map(|(idx, line, text)| (idx, line, line.len() - text.len()))
        .take_while(|(_, _, indent)| *indent > job_indent)
        .find(|(_, line, _)| wanted(line))
        .map(|(idx, _, indent)| (idx + 1, indent + 1))
}

/// The names this workflow declares under `workflow_dispatch` and `workflow_call`.
fn declared_inputs(doc: &Value) -> Vec<String> {
    ["workflow_dispatch", "workflow_call"]
        .iter()
        .filter_map(|trigger| doc.get("on")?.get(trigger)?.get("inputs")?.as_mapping())
        .flat_map(|inputs| inputs.keys())
        .filter_map(|name| name.as_str().map(str::to_lowercase))
        .collect()
}

/// The jobs in the `needs:` of this job, which is one name or a list.
fn direct_needs(job: &Value) -> Vec<String> {
    match job.get("needs") {
        Some(Value::String(name)) => vec![name.to_lowercase()],
        Some(Value::Sequence(names)) => names
            .iter()
            .filter_map(|name| name.as_str().map(str::to_lowercase))
            .collect(),
        _ => Vec::new(),
    }
}

/// Every job id in lower case, with what the jobs of that name need directly: two ids can differ only in letter case.
type NeedsByJob = HashMap<String, Vec<String>>;

fn needs_by_job(jobs: &Mapping) -> NeedsByJob {
    let mut by_job = NeedsByJob::new();
    for (id, job) in jobs {
        if let Some(id) = id.as_str() {
            by_job
                .entry(id.to_lowercase())
                .or_default()
                .extend(direct_needs(job));
        }
    }
    by_job
}

/// The jobs this one needs, and the jobs those need. GitHub's documentation says that only the direct ones can be read,
/// but its runs show that a job's `if:` reads the others too (`a_job_that_is_needed_by_a_needed_job_can_be_read`).
fn needed_jobs(by_job: &NeedsByJob, job: &Value) -> Vec<String> {
    let mut needed = direct_needs(job);
    let mut seen: HashSet<String> = needed.iter().cloned().collect();
    let mut next = 0;
    while next < needed.len() {
        for name in by_job.get(&needed[next]).into_iter().flatten() {
            if seen.insert(name.clone()) {
                needed.push(name.clone());
            }
        }
        next += 1;
    }
    needed
}

/// One more sentence for the advice, such as " Step ids in this job: a, b."; nothing when there are no names.
fn listed(what: &str, names: &[String]) -> String {
    const SHOWN: usize = 10;
    if names.is_empty() {
        return String::new();
    }
    let first = names[..names.len().min(SHOWN)].join(", ");
    let more = if names.len() > SHOWN { ", ..." } else { "." };
    format!(" {what}: {first}{more}")
}

fn unknown_name(message: &str, fix: &str) -> Issue {
    Issue::with_code(
        Severity::Warning,
        message,
        Some(format!("GitHub puts an empty value there. {fix}")),
        rule_codes::UNKNOWN_NAME,
    )
}

fn unknown_input(message: &str, declared: &[String]) -> Issue {
    let known = listed("Declared inputs", declared);
    unknown_name(
        message,
        &format!("Correct the name, or declare the input under 'workflow_dispatch' or 'workflow_call'.{known}"),
    )
}

pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();
    // PC015 reports a file that cannot be read
    let Ok(doc) = serde_yaml::from_str::<Value>(&pipeline.source) else {
        return Ok(issues);
    };
    let Some(top) = doc.as_mapping() else {
        return Ok(issues);
    };
    let inputs = declared_inputs(&doc);
    audit_top_level(pipeline, top, &inputs, &mut issues);

    let Some(jobs) = top.get("jobs").and_then(Value::as_mapping) else {
        return Ok(issues);
    };
    let by_job = needs_by_job(jobs);
    for (job_id, job) in jobs {
        let Some(job_id) = job_id.as_str() else {
            continue;
        };
        let steps = steps_of(job);
        audit_names(pipeline, job_id, job, &steps, &inputs, &by_job, &mut issues);
        audit_conditions(pipeline, job_id, job, &steps, &mut issues);
    }
    Ok(issues)
}

/// PC033 outside the jobs (`env:`, `concurrency:`, `run-name:`), where only `inputs` can be read.
fn audit_top_level(pipeline: &Pipeline, top: &Mapping, inputs: &[String], issues: &mut Vec<Issue>) {
    let mut found = Vec::new();
    for (key, value) in top {
        if !matches!(key.as_str(), Some("on" | "jobs")) {
            collect_expressions(value, &mut found);
        }
    }
    for wanted in unique_references(&found) {
        let (context, name) = &wanted;
        if context != "inputs" || inputs.contains(name) {
            continue;
        }
        let mut issue = unknown_input(
            &format!("The workflow reads 'inputs.{name}', but declares no input with that name"),
            inputs,
        );
        let line = pipeline
            .source
            .lines()
            .position(|line| !line.trim_start().starts_with('#') && reads_in_braces(line, &wanted));
        issue.location = line.map(|idx| Location {
            line: idx + 1,
            column: 1,
            job: None,
        });
        issues.push(issue);
    }
}

/// PC033 for one job.
fn audit_names(
    pipeline: &Pipeline,
    job_id: &str,
    job: &Value,
    steps: &[RawStep],
    inputs: &[String],
    by_job: &NeedsByJob,
    issues: &mut Vec<Issue>,
) {
    let mut found = Vec::new();
    collect_expressions(job, &mut found);
    // an `if:` may leave out the braces; then all of it is one expression
    found.extend(
        std::iter::once(job.get("if"))
            .chain(steps.iter().map(|step| step.keys.get("if")))
            .filter_map(|condition| condition?.as_str())
            .filter(|condition| !condition.contains("${{"))
            .map(String::from),
    );

    let ids: Vec<String> = steps
        .iter()
        .filter_map(|step| step.keys.get("id")?.as_str().map(str::to_lowercase))
        .collect();
    let needs = needed_jobs(by_job, job);
    for wanted in unique_references(&found) {
        let (context, name) = &wanted;
        let reads = format!("Job '{job_id}' reads '{context}.{name}', but");
        let mut issue = match context.as_str() {
            "steps" if !ids.contains(name) => unknown_name(
                &format!("{reads} no step in this job has that id"),
                &format!(
                    "Correct the name, or give the step that 'id:'.{}",
                    listed("Step ids in this job", &ids)
                ),
            ),
            "needs" if !needs.contains(name) && by_job.contains_key(name) => unknown_name(
                &format!("{reads} '{name}' is not in its 'needs:'"),
                &format!("Add '{name}' to the 'needs:' of this job."),
            ),
            "needs" if !needs.contains(name) => unknown_name(
                &format!("{reads} there is no job with that name"),
                &format!("Correct the name.{}", listed("Jobs it can read", &needs)),
            ),
            "inputs" if !inputs.contains(name) => unknown_input(
                &format!("{reads} the workflow declares no input with that name"),
                inputs,
            ),
            _ => continue,
        };
        // an `if:` without braces, or an expression over several lines, is found by the words alone
        let (line, column) = line_in_job(pipeline, job_id, |line| reads_in_braces(line, &wanted))
            .or_else(|| line_in_job(pipeline, job_id, |line| references(line).contains(&wanted)))
            .unwrap_or_else(|| pipeline.find_job_line(job_id, "steps"));
        issue.location = Some(Location {
            line,
            column,
            job: Some(job_id.to_string()),
        });
        issues.push(issue);
    }
}

/// Whether an `if:` has text outside its `${{ }}`.
fn is_always_true(condition: &str) -> bool {
    let condition = condition.trim();
    expression().is_match(condition) && !expression().replace_all(condition, "").is_empty()
}

/// PC034 for one job: its own `if:` and the ones of its steps.
fn audit_conditions(
    pipeline: &Pipeline,
    job_id: &str,
    job: &Value,
    steps: &[RawStep],
    issues: &mut Vec<Issue>,
) {
    let always_true =
        |value: Option<&Value>| value.and_then(Value::as_str).is_some_and(is_always_true);
    let mut report = |what: &str, (line, column): (usize, usize)| {
        issues.push(Issue::for_job_with_code(
            Severity::Warning,
            &format!("Job '{job_id}' has {what} that is always true: there is text outside '${{{{ }}}}'"),
            job_id,
            line,
            column,
            Some("GitHub turns the whole line into text, and text that is not empty counts as true. Put the whole condition inside one '${{ }}', or leave the braces out.".to_string()),
            rule_codes::ALWAYS_TRUE_CONDITION,
        ));
    };
    if always_true(job.get("if")) {
        report(
            "an 'if:'",
            lines::job_key(&pipeline.source, job_id, "if")
                .unwrap_or_else(|| pipeline.find_job_line(job_id, "if")),
        );
    }
    for step in steps {
        if always_true(step.keys.get("if")) {
            report("a step with an 'if:'", step.line(pipeline, job_id, "if"));
        }
    }
}
