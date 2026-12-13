use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

use serde::Serialize;
use serde_yaml::Value;

use crate::error::{PipecheckError, Result};
use crate::models::{Job, Pipeline, Provider, Step};
use crate::parsers;

const UPLOAD: &str = "actions/upload-artifact";
const DOWNLOAD: &str = "actions/download-artifact";
const CANDIDATE_LIMIT: usize = 3;

#[derive(Serialize)]
pub struct Report {
    version: u8,
    downloads: Vec<DownloadTrace>,
}

#[derive(Serialize)]
struct DownloadTrace {
    job: String,
    step: usize,
    requested_name: Option<String>,
    status: Status,
    detail: &'static str,
    candidates: Vec<Match>,
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Status {
    Exact,
    AmbiguousExact,
    PossibleIntent,
    Unresolved,
    Unsupported,
}

#[derive(Serialize)]
struct Match {
    job: String,
    step: usize,
    dependency_distance: usize,
    declared_name: Option<String>,
    evidence: Vec<&'static str>,
}

#[derive(Clone, Copy)]
struct Upload<'a> {
    job: &'a Job,
    step: usize,
    name: &'a str,
    path: &'a str,
    distance: usize,
}

impl Upload<'_> {
    fn to_match(self, evidence: Vec<&'static str>) -> Match {
        Match {
            job: self.job.id.clone(),
            step: self.step + 1,
            dependency_distance: self.distance,
            declared_name: literal_name(self.name).map(str::to_owned),
            evidence,
        }
    }
}

struct Download<'a> {
    job: &'a Job,
    step: usize,
    input: &'a Step,
}

impl Download<'_> {
    fn named(&self) -> std::result::Result<&str, &'static str> {
        if ["repository", "run-id", "github-token"]
            .iter()
            .any(|key| input(self.input, key).is_some())
        {
            return Err("download specifies a separate artifact source or credential");
        }
        if ["pattern", "artifact-ids"]
            .iter()
            .any(|key| input(self.input, key).is_some())
        {
            return Err("download specifies a pattern or artifact IDs");
        }
        input(self.input, "name")
            .and_then(Value::as_str)
            .and_then(literal_name)
            .ok_or("download needs a single literal artifact name to be traced")
    }
}

struct Workflow<'a> {
    jobs: BTreeMap<&'a str, &'a Job>,
}

impl<'a> Workflow<'a> {
    fn new(pipeline: &'a Pipeline) -> Self {
        Self {
            jobs: pipeline
                .jobs
                .iter()
                .map(|job| (job.id.as_str(), job))
                .collect(),
        }
    }

    fn downloads(&self) -> impl Iterator<Item = Download<'a>> + '_ {
        self.jobs.values().flat_map(|&job| {
            job.steps
                .iter()
                .enumerate()
                .filter_map(move |(step, input)| {
                    is_action(input, DOWNLOAD).then_some(Download { job, step, input })
                })
        })
    }

    fn uploads(&self, download: &Download<'a>) -> Vec<Upload<'a>> {
        let mut queue = VecDeque::from([(download.job, 0)]);
        let mut visited = BTreeSet::from([download.job.id.as_str()]);
        let mut uploads = Vec::new();
        while let Some((job, distance)) = queue.pop_front() {
            let limit = if distance == 0 {
                download.step
            } else {
                job.steps.len()
            };
            for (step_index, step) in job.steps.iter().take(limit).enumerate() {
                if let Some((name, path)) = upload_inputs(step) {
                    uploads.push(Upload {
                        job,
                        step: step_index,
                        name,
                        path,
                        distance,
                    });
                }
            }
            for dependency in &job.depends_on {
                if let Some(&parent) = self.jobs.get(dependency.as_str()) {
                    if visited.insert(parent.id.as_str()) {
                        queue.push_back((parent, distance + 1));
                    }
                }
            }
        }
        uploads.sort_by_key(|upload| (upload.distance, upload.job.id.as_str(), upload.step));
        uploads
    }
}

fn workflow(content: &str) -> Result<Pipeline> {
    let provider = parsers::detect_provider(content)?;
    if provider != Provider::GitHubActions {
        return Err(PipecheckError::InvalidPipeline(
            "artifact-trace requires a GitHub Actions workflow".into(),
        ));
    }
    parsers::parse(content, provider)
}

fn is_action(step: &Step, action: &str) -> bool {
    step.uses
        .as_deref()
        .and_then(|uses| uses.split_once('@'))
        .is_some_and(|(name, reference)| {
            name.eq_ignore_ascii_case(action) && !reference.trim().is_empty()
        })
}

fn input<'a>(step: &'a Step, key: &str) -> Option<&'a Value> {
    let mapping = step.with_inputs.as_ref()?.as_mapping()?;
    mapping.get(key).or_else(|| {
        mapping.iter().find_map(|(name, value)| {
            name.as_str()
                .filter(|name| name.eq_ignore_ascii_case(key))
                .map(|_| value)
        })
    })
}

fn literal_name(name: &str) -> Option<&str> {
    let name = name.trim();
    (!name.is_empty() && !name.contains("${{") && !name.chars().any(char::is_control))
        .then_some(name)
}

fn upload_inputs(step: &Step) -> Option<(&str, &str)> {
    if !is_action(step, UPLOAD) {
        return None;
    }
    if let Some(archive) = input(step, "archive") {
        let string_true = matches!(
            archive.as_str().map(str::trim),
            Some("true" | "True" | "TRUE")
        );
        if archive.as_bool() != Some(true) && !string_true {
            return None;
        }
    }
    let path = input(step, "path")?.as_str()?;
    if path.trim().is_empty() {
        return None;
    }
    let name = match input(step, "name") {
        Some(value) => value.as_str()?,
        None => "artifact",
    };
    (!name.trim().is_empty()).then_some((name, path))
}

fn words(mut text: &str) -> BTreeSet<String> {
    let mut tokens = BTreeSet::new();
    loop {
        let prefix = text.split_once("${{");
        let literal = prefix.map_or(text, |(before, _)| before);
        tokens.extend(
            literal
                .split(|ch: char| !ch.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase),
        );
        match prefix.and_then(|(_, expression)| expression.split_once("}}")) {
            Some((_, remaining)) => text = remaining,
            None => return tokens,
        }
    }
}

fn overlap(requested: &BTreeSet<String>, other: &BTreeSet<String>) -> f64 {
    let matched = requested.intersection(other).count();
    if matched == 0 {
        return 0.0;
    }
    matched as f64 / (requested.len() + other.len() - matched) as f64
}

#[derive(Clone, Copy)]
struct Evidence {
    name: f64,
    job: f64,
    path: f64,
}

impl Evidence {
    fn for_upload(requested: &BTreeSet<String>, upload: Upload<'_>, include_name: bool) -> Self {
        let mut job_words = words(&upload.job.id);
        if let Some(name) = &upload.job.name {
            job_words.extend(words(name));
        }
        Self {
            name: if include_name {
                overlap(requested, &words(upload.name))
            } else {
                0.0
            },
            job: overlap(requested, &job_words),
            path: overlap(requested, &words(upload.path)),
        }
    }

    fn score(self) -> f64 {
        3.0 * self.name + 2.0 * self.job + self.path
    }

    fn labels(self) -> Vec<&'static str> {
        [
            (self.name, "artifact name"),
            (self.job, "producer job"),
            (self.path, "upload path"),
        ]
        .into_iter()
        .filter_map(|(score, label)| (score > 0.0).then_some(label))
        .collect()
    }
}

fn ranked_uploads<'a>(
    requested: &str,
    uploads: &[Upload<'a>],
    include_name: bool,
) -> Vec<(Upload<'a>, Evidence)> {
    let requested = words(requested);
    let mut ranked: Vec<_> = uploads
        .iter()
        .map(|&upload| {
            (
                upload,
                Evidence::for_upload(&requested, upload, include_name),
            )
        })
        .collect();
    ranked.sort_by(|(_, a), (_, b)| b.score().total_cmp(&a.score()));
    let mut seen = BTreeSet::new();
    ranked.retain(|(upload, _)| seen.insert(upload.job.id.as_str()));
    ranked
}

fn trace_download(workflow: &Workflow<'_>, download: Download<'_>) -> DownloadTrace {
    let mut result = DownloadTrace {
        job: download.job.id.clone(),
        step: download.step + 1,
        requested_name: None,
        status: Status::Unsupported,
        detail: "",
        candidates: Vec::new(),
    };
    let requested = match download.named() {
        Ok(name) => name,
        Err(reason) => {
            result.detail = reason;
            return result;
        }
    };
    result.requested_name = Some(requested.to_owned());
    let uploads = workflow.uploads(&download);
    result.candidates = uploads
        .iter()
        .filter(|upload| literal_name(upload.name) == Some(requested))
        .map(|upload| upload.to_match(vec!["exact artifact name"]))
        .collect();

    if !result.candidates.is_empty() {
        (result.status, result.detail) = if result.candidates.len() == 1 {
            (Status::Exact, "an eligible upload declares this name")
        } else {
            (
                Status::AmbiguousExact,
                "multiple eligible uploads declare this name",
            )
        };
        return result;
    }

    result.candidates = ranked_uploads(requested, &uploads, true)
        .into_iter()
        .take_while(|(_, evidence)| evidence.score() > 0.0)
        .take(CANDIDATE_LIMIT)
        .map(|(upload, evidence)| upload.to_match(evidence.labels()))
        .collect();
    (result.status, result.detail) = if result.candidates.is_empty() {
        (
            Status::Unresolved,
            "no eligible upload declares this name or shares useful words",
        )
    } else {
        (
            Status::PossibleIntent,
            "no exact declaration; these uploads may be what the author intended",
        )
    };
    result
}

pub fn trace(content: &str) -> Result<Report> {
    let pipeline = workflow(content)?;
    let workflow = Workflow::new(&pipeline);
    Ok(Report {
        version: 1,
        downloads: workflow
            .downloads()
            .map(|download| trace_download(&workflow, download))
            .collect(),
    })
}

#[derive(Default)]
pub struct ResearchBatch {
    pub downloads: usize,
    pub supported: usize,
    pub unique_matches: usize,
    pub cases: Vec<ResearchCase>,
}

#[derive(Serialize)]
pub struct ResearchCase {
    pub features: Vec<[f64; 3]>,
    pub positive: usize,
}

pub fn research_cases(content: &str) -> Result<ResearchBatch> {
    let pipeline = workflow(content)?;
    let workflow = Workflow::new(&pipeline);
    let mut batch = ResearchBatch::default();
    for download in workflow.downloads() {
        batch.downloads += 1;
        let Ok(requested) = download.named() else {
            continue;
        };
        batch.supported += 1;
        let uploads = workflow.uploads(&download);
        let exact_jobs: BTreeSet<_> = uploads
            .iter()
            .filter(|upload| literal_name(upload.name) == Some(requested))
            .map(|upload| upload.job.id.as_str())
            .collect();
        if exact_jobs.len() != 1 {
            continue;
        }
        batch.unique_matches += 1;
        let mut candidates = ranked_uploads(requested, &uploads, false);
        if candidates.len() < 2 {
            continue;
        }
        candidates
            .sort_by_key(|(upload, _)| (upload.distance, upload.job.id.as_str(), upload.step));
        let positive = candidates
            .iter()
            .position(|(upload, _)| exact_jobs.contains(upload.job.id.as_str()));
        if let Some(positive) = positive {
            let features = candidates
                .into_iter()
                .map(|(upload, evidence)| {
                    [
                        evidence.job,
                        evidence.path,
                        1.0 / (1.0 + upload.distance as f64),
                    ]
                })
                .collect();
            batch.cases.push(ResearchCase { features, positive });
        }
    }
    Ok(batch)
}

impl fmt::Display for Report {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.downloads.is_empty() {
            return writeln!(out, "No direct artifact download steps found.");
        }
        for download in &self.downloads {
            write!(out, "{:?} step {}", download.job, download.step)?;
            if let Some(name) = &download.requested_name {
                write!(out, " requests {name:?}")?;
            }
            writeln!(out, ": {}", download.detail)?;
            for candidate in &download.candidates {
                write!(out, "  {:?} step {}", candidate.job, candidate.step)?;
                if let Some(name) = &candidate.declared_name {
                    write!(out, " declares {name:?}")?;
                }
                writeln!(out, " ({})", candidate.evidence.join(", "))?;
            }
        }
        Ok(())
    }
}
