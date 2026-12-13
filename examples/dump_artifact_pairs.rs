use std::collections::HashSet;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufWriter, Write};

use pipechecker::artifact_trace::{research_cases, ResearchCase};
use serde::Serialize;

#[derive(Serialize, Default)]
struct Counts {
    files: usize,
    skipped: usize,
    duplicate_files: usize,
    downloads: usize,
    supported: usize,
    unique_matches: usize,
    queries: usize,
    four_plus: usize,
}

#[derive(Serialize)]
struct Record {
    repository: String,
    #[serde(flatten)]
    case: ResearchCase,
}

fn fingerprint(value: impl Hash) -> u64 {
    let mut state = DefaultHasher::new();
    value.hash(&mut state);
    state.finish()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Some(directory) = std::env::args_os().nth(1) else {
        return Err("usage: dump_artifact_pairs CORPUS_DIRECTORY".into());
    };
    let mut paths = fs::read_dir(directory)?.collect::<io::Result<Vec<_>>>()?;
    paths.sort_by_key(|entry| entry.file_name());
    let mut output = BufWriter::new(io::stdout().lock());
    let mut counts = Counts::default();
    let mut seen = HashSet::new();

    for entry in paths {
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        if !matches!(
            path.extension().and_then(|ext| ext.to_str()),
            Some("yaml" | "yml")
        ) {
            continue;
        }
        counts.files += 1;
        let file = entry.file_name();
        let Some((owner, rest)) = file.to_str().and_then(|name| name.split_once("__")) else {
            counts.skipped += 1;
            continue;
        };
        let Some((repo, _)) = rest.split_once("__") else {
            counts.skipped += 1;
            continue;
        };
        let Ok(content) = fs::read_to_string(path) else {
            counts.skipped += 1;
            continue;
        };
        if !seen.insert(fingerprint(&content)) {
            counts.duplicate_files += 1;
            continue;
        }
        let Ok(batch) = research_cases(&content) else {
            counts.skipped += 1;
            continue;
        };
        counts.downloads += batch.downloads;
        counts.supported += batch.supported;
        counts.unique_matches += batch.unique_matches;
        let repository = format!(
            "{:016x}",
            fingerprint(format!("{owner}/{repo}").to_ascii_lowercase())
        );
        for case in batch.cases {
            counts.queries += 1;
            counts.four_plus += usize::from(case.features.len() >= 4);
            serde_json::to_writer(
                &mut output,
                &Record {
                    repository: repository.clone(),
                    case,
                },
            )?;
            writeln!(output)?;
        }
    }
    output.flush()?;
    eprintln!("{}", serde_json::to_string(&counts)?);
    Ok(())
}
