//! Operating the whole package from the dashboard: project info, running the real CLI, saving config and files.
//!
//! The dashboard does not re-implement features. Its console runs this program's own executable with a validated
//! argument list (no shell), in the chosen project folder, so `--fix`, `--init`, `--diff`, `--explain`, `--format sarif`
//! and the rest behave exactly as they do on the command line. Anything that writes a file keeps a timestamped backup in
//! `.pipechecker-backups/` first.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

use crate::fix::replace_file;
use crate::{parsers, try_load_from, Config};

const MAX_OUTPUT: u64 = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);
/// Arguments the console must not start: interactive modes, and the server itself.
const BLOCKED: [&str; 4] = ["gui", "hack", "--watch", "-w"];

pub(crate) fn rel(base: &Path, p: &Path) -> String {
    p.strip_prefix(base)
        .unwrap_or(p)
        .to_string_lossy()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_string()
}

fn mtime(p: &Path) -> u64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn git(base: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(base)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// The settings that apply to `base`, and the file they come from: the same file the command line would read there,
/// so inside a git repository it may be in a parent folder. No file means the default settings.
pub(crate) fn folder_settings(base: &Path) -> (Option<PathBuf>, Result<Config, String>) {
    // `find_from` climbs through the text of the path, so "." has to become a full path first
    let root = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
    match crate::config::find_from(&root) {
        Some(file) => {
            let settings = try_load_from(&file.to_string_lossy());
            (Some(file), settings)
        }
        None => (None, Ok(Config::default())),
    }
}

/// Folders that never hold the pipelines a person means, skipped when looking for YAML files.
const SKIP_DIRS: [&str; 13] = [
    ".git",
    "node_modules",
    "target",
    ".venv",
    "venv",
    "__pycache__",
    ".pipechecker-backups",
    "dist",
    "build",
    "vendor",
    ".idea",
    ".next",
    "Library",
];
/// Hidden folders that do hold pipelines.
const PIPELINE_DIRS: [&str; 3] = [".github", ".circleci", ".gitlab"];
/// Files in one answer of `/api/project`; the page asks for the next ones.
const PAGE: usize = 400;
/// The folder picker counts no further than this: it runs on every click, also on a whole home folder.
const PICKER_FILES: usize = 400;
const MAX_FILES: usize = 10_000;
const MAX_DIRS: usize = 6000;
const MAX_DEPTH: usize = 8;
/// Larger files are not read to find out whether they are pipelines.
const MAX_LOOK: u64 = 256 * 1024;

/// True for names ending in `.yml` or `.yaml`.
pub fn is_yaml_name(name: &str) -> bool {
    is_yaml(name)
}

fn is_yaml(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.ends_with(".yml") || n.ends_with(".yaml")
}

/// What ended a search for YAML files before it had seen everything.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Limit {
    Files,
    Folders,
    Depth,
}

impl Limit {
    fn text(self) -> &'static str {
        match self {
            Limit::Files => "10,000 files",
            Limit::Folders => "6,000 folders",
            Limit::Depth => "8 folder levels",
        }
    }
}

struct Search {
    files: Vec<PathBuf>,
    folders: usize,
    max_files: usize,
    stopped: Option<Limit>,
}

impl Search {
    fn run(base: &Path, max_files: usize) -> Search {
        let mut search = Search {
            files: Vec::new(),
            folders: 0,
            max_files,
            stopped: None,
        };
        search.walk(base, 0);
        search
    }

    fn walk(&mut self, dir: &Path, depth: usize) {
        if self.folders >= MAX_DIRS {
            self.stopped = Some(Limit::Folders);
            return;
        }
        self.folders += 1;
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name().to_string_lossy().into_owned();
            // file_type() does not follow symlinks, so a link can never lead out of the folder
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() && is_searched(&name) {
                if depth < MAX_DEPTH {
                    self.walk(&e.path(), depth + 1);
                } else if self.stopped.is_none() && holds_yaml(&e.path()) {
                    // deep folders are common in source code; only one with YAML in it is worth a word
                    self.stopped = Some(Limit::Depth);
                }
            } else if kind.is_file() && is_yaml(&name) {
                if self.files.len() < self.max_files {
                    self.files.push(e.path());
                } else {
                    self.stopped = Some(Limit::Files);
                }
            }
            if matches!(self.stopped, Some(Limit::Files | Limit::Folders)) {
                return;
            }
        }
    }
}

/// Whether the search goes into a folder with this name.
fn is_searched(name: &str) -> bool {
    let hidden = name.starts_with('.') && !PIPELINE_DIRS.contains(&name);
    !hidden && !SKIP_DIRS.contains(&name)
}

fn holds_yaml(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|e| is_yaml(&e.file_name().to_string_lossy()))
    })
}

/// Every YAML file under `base` (up to 10,000, 8 levels deep): pipelines in any folder layout, not only
/// `.github/workflows`. Symbolic links are never followed.
pub fn yaml_files(base: &Path) -> Vec<PathBuf> {
    Search::run(base, MAX_FILES).files
}

/// The full path of `path` when it is one of the files the search finds under `base`. The page names files by path, so
/// everything that reads or writes one asks here first. It checks the one path and does not walk the folder.
pub(crate) fn listed_file(base: &Path, path: &str) -> Result<PathBuf, String> {
    let root = base.canonicalize().map_err(|e| e.to_string())?;
    // links are resolved here, so what is checked is the real place of the file
    let target = root
        .join(path)
        .canonicalize()
        .map_err(|_| "no such file".to_string())?;
    let listed = target.is_file()
        && target.strip_prefix(&root).is_ok_and(|inside| {
            let names: Vec<_> = inside.iter().map(|n| n.to_string_lossy()).collect();
            names.split_last().is_some_and(|(file, folders)| {
                is_yaml(file)
                    && folders.len() <= MAX_DEPTH
                    && folders.iter().all(|f| is_searched(f))
            })
        });
    if listed {
        Ok(target)
    } else {
        Err("only YAML files found in the project can be used".into())
    }
}

/// The CI system a file is for, `None` for other YAML, or why it could not be read.
fn provider_of(path: &Path) -> Result<Option<&'static str>, String> {
    use crate::models::Provider;
    use crate::PipecheckError;
    use serde::Deserialize;
    let size = std::fs::metadata(path).map_or(0, |m| m.len());
    if size > MAX_LOOK {
        return Err("larger than 256 KB".into());
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("cannot be read: {e}"))?;
    match parsers::detect_provider(&text) {
        Ok(Provider::GitHubActions) => Ok(Some("GitHub Actions")),
        Ok(Provider::GitLabCI) => Ok(Some("GitLab CI")),
        Ok(Provider::CircleCI) => Ok(Some("CircleCI")),
        Err(PipecheckError::YamlError(e)) => {
            // several documents in one file are valid YAML (Kubernetes files are), but no pipeline PipeChecker reads
            let several = serde_yaml::Deserializer::from_str(crate::lines::without_mark(&text))
                .all(|d| serde_yaml::Value::deserialize(d).is_ok());
            if is_helm_template(path) {
                Ok(None)
            } else if !several {
                Err(format!("not valid YAML: {e}"))
            } else if in_pipeline_place(path) {
                Err("more than one YAML document in the file".into())
            } else {
                Ok(None)
            }
        }
        Err(_) => Ok(None),
    }
}

/// Whether this is a template of a Helm chart, which becomes YAML only when Helm fills it in.
fn is_helm_template(path: &Path) -> bool {
    path.ancestors().any(|folder| {
        folder.file_name().is_some_and(|name| name == "templates")
            && folder.with_file_name("Chart.yaml").is_file()
    })
}

/// Whether a CI system would read this file, going by where it is.
fn in_pipeline_place(path: &Path) -> bool {
    let path = path.to_string_lossy().replace('\\', "/");
    path.contains("/.github/workflows/")
        || path.contains("/.circleci/")
        || path.ends_with(".gitlab-ci.yml")
}

/// Everything the Project view shows: files, config, git state, templates. The first page of [`project_page`].
pub fn project(base: &Path) -> Value {
    project_page(base, None)
}

/// Like [`project`], with the files that follow `after` in path order (at most 400). `next` is the `after` of the next
/// page, or null; `total` counts every YAML file found; `truncated` says which limit cut the search short, if any.
pub fn project_page(base: &Path, after: Option<&str>) -> Value {
    let root = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
    let search = Search::run(base, MAX_FILES);
    let mut found: Vec<(String, PathBuf)> = search
        .files
        .into_iter()
        .map(|p| (rel(base, &p), p))
        .collect();
    found.sort();
    let total = found.len();
    let start = after.map_or(0, |a| found.partition_point(|(path, _)| path.as_str() <= a));
    let page = &found[start..total.min(start + PAGE)];
    let next = page
        .last()
        .filter(|_| start + page.len() < total)
        .map(|(path, _)| path);
    let mut unreadable: Vec<Value> = Vec::new();
    let mut files: Vec<Value> = page
        .iter()
        .map(|(path, p)| {
            let provider = provider_of(p).unwrap_or_else(|reason| {
                unreadable.push(json!({ "path": path, "reason": reason }));
                None
            });
            json!({
                "path": path,
                "bytes": std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
                "mtime": mtime(p),
                "provider": provider,
                "pipeline": provider.is_some(),
            })
        })
        .collect();
    // pipelines first, then other YAML
    files.sort_by_key(|f| !f["pipeline"].as_bool().unwrap_or(false));
    // a config file with a mistake is reported to the page, not quietly replaced by the defaults
    let (config_file, settings) = folder_settings(base);
    let (config, config_error) = match settings {
        Ok(config) => (config, None),
        Err(e) => (Config::default(), Some(e)),
    };
    json!({
        "base": root.to_string_lossy(),
        "files": files,
        "total": total,
        "next": next,
        "truncated": search.stopped.map(Limit::text),
        "unreadable": unreadable,
        "config": config,
        "config_error": config_error,
        "config_file": config_file.map(|p| rel(&root, &p)),
        "git": {
            "branch": git(base, &["rev-parse", "--abbrev-ref", "HEAD"]),
            "changed": git(base, &["status", "--porcelain"]).map(|s| s.lines().count()),
        },
        "templates": ["node", "rust", "docker", "gitlab-node"],
        "version": env!("CARGO_PKG_VERSION"),
    })
}

fn arg_problem(arg: &str) -> Option<&'static str> {
    if arg.len() > 300 || arg.contains('\0') {
        return Some("argument too long");
    }
    if BLOCKED.contains(&arg) {
        return Some("this command is interactive or starts the server");
    }
    if arg.contains("..") || arg.starts_with('/') || arg.starts_with('~') || arg.contains(":\\") {
        return Some("paths must stay inside the project folder");
    }
    None
}

/// Run the real CLI (`exe`) with `args` in `base`. No shell is involved.
pub fn run_cli_with(exe: &Path, base: &Path, args: &[String]) -> Result<Value, String> {
    if args.len() > 24 {
        return Err("too many arguments".into());
    }
    if let Some((a, why)) = args.iter().find_map(|a| arg_problem(a).map(|p| (a, p))) {
        return Err(format!("rejected \"{a}\": {why}"));
    }
    let started = Instant::now();
    let mut child = Command::new(exe)
        .args(args)
        .current_dir(base)
        .env("NO_COLOR", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not start: {e}"))?;
    fn reader<R: Read + Send + 'static>(s: R) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = s.take(MAX_OUTPUT).read_to_end(&mut buf);
            String::from_utf8_lossy(&buf).into_owned()
        })
    }
    let out = reader(child.stdout.take().expect("piped stdout"));
    let err = reader(child.stderr.take().expect("piped stderr"));
    let mut timed_out = false;
    let code = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) if started.elapsed() > TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                timed_out = true;
                break None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(15)),
            Err(e) => return Err(e.to_string()),
        }
    };
    Ok(json!({
        "command": format!("pipechecker {}", args.join(" ")).trim_end().to_string(),
        "code": code,
        "stdout": out.join().unwrap_or_default(),
        "stderr": err.join().unwrap_or_default(),
        "ms": started.elapsed().as_millis() as u64,
        "timed_out": timed_out,
    }))
}

pub fn run_cli(base: &Path, args: &[String]) -> Result<Value, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    run_cli_with(&exe, base, args)
}

/// The file name a backup of `file` starts with: its path below `base` with the slashes made `__`, then a dot.
fn backup_stem(base: &Path, file: &Path) -> String {
    format!("{}.", rel(base, file).replace(['/', '\\'], "__"))
}

/// Copy `file` into `base/.pipechecker-backups/` before it is overwritten; returns the copy's path below `base`.
///
/// The name carries the time in whole seconds, and a copy made in the same second as an earlier one gets `-1`, `-2`,
/// ... after the seconds, so a second write never replaces the backup of the first (which may hold the original).
pub(crate) fn backup(base: &Path, file: &Path) -> Option<String> {
    let dir = base.join(".pipechecker-backups");
    std::fs::create_dir_all(&dir).ok()?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let stem = backup_stem(base, file);
    let mut source = std::fs::File::open(file).ok()?;
    for n in 0..10_000u32 {
        let name = if n == 0 {
            format!("{stem}{stamp}.bak")
        } else {
            format!("{stem}{stamp}-{n}.bak")
        };
        let made = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(dir.join(&name));
        match made {
            Ok(mut out) => {
                if std::io::copy(&mut source, &mut out).is_err() {
                    let _ = std::fs::remove_file(dir.join(&name));
                    return None;
                }
                return Some(format!(".pipechecker-backups/{name}"));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

/// One earlier copy of a file kept in `.pipechecker-backups/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupCopy {
    /// Absolute path of the copy.
    pub path: PathBuf,
    /// Unix seconds when it was taken.
    pub taken: u64,
    /// Which copy of that second (0 for the first).
    pub seq: u32,
}

/// The copies of `file` that `backup` made under `base`, newest first. A name only counts when what follows the
/// file's own name is a number of seconds (and maybe `-N`) and `.bak`, so `ci.yml` does not claim the copies of
/// `ci.yml.old`.
pub fn backups_of(base: &Path, file: &Path) -> Vec<BackupCopy> {
    let dir = base.join(".pipechecker-backups");
    let stem = backup_stem(base, file);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut found: Vec<BackupCopy> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let middle = name.strip_prefix(&stem)?.strip_suffix(".bak")?;
            let (secs, seq) = match middle.split_once('-') {
                Some((s, n)) => (s, n.parse::<u32>().ok()?),
                None => (middle, 0),
            };
            Some(BackupCopy {
                path: e.path(),
                taken: secs.parse().ok()?,
                seq,
            })
        })
        .collect();
    found.sort_by_key(|c| std::cmp::Reverse((c.taken, c.seq)));
    found
}

/// Copy `file` with [`backup`], then replace its text; without the copy nothing is written. Returns the copy's path.
fn save_over(base: &Path, file: &Path, text: &str) -> Result<String, String> {
    let kept = backup(base, file)
        .ok_or_else(|| format!("could not back up {}: nothing written", rel(base, file)))?;
    replace_file(file, text).map_err(|e| format!("could not write: {e}"))?;
    Ok(kept)
}

/// Save new text for a discovered workflow file, keeping a backup of the old one.
pub fn save_file(base: &Path, path: &str, content: &str) -> Result<Value, String> {
    save_file_read_at(base, path, content, None)
}

/// Like [`save_file`]. `read_at` is the file's `mtime` when the text was read ([`project`] gives it): when the file on
/// disk has another one, somebody changed it in between and nothing is written.
pub fn save_file_read_at(
    base: &Path,
    path: &str,
    content: &str,
    read_at: Option<u64>,
) -> Result<Value, String> {
    if content.len() > 1024 * 1024 {
        return Err("file too large (limit 1 MB)".into());
    }
    let root = base.canonicalize().map_err(|e| e.to_string())?;
    let target = listed_file(base, path)?;
    if read_at.is_some_and(|t| t != mtime(&target)) {
        return Err(format!("{path} changed since it was read: nothing written"));
    }
    let kept = save_over(&root, &target, content)?;
    Ok(json!({ "saved": path, "backup": kept, "bytes": content.len() }))
}

/// Where the person's verdicts on values are kept: `~/.pipechecker/feedback.jsonl`. `None` without a home folder.
pub fn feedback_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"))?;
    Some(
        PathBuf::from(home)
            .join(".pipechecker")
            .join("feedback.jsonl"),
    )
}

/// One `env:` / `with:` value of a workflow that can be given a verdict, described without the value itself.
pub struct LabelTarget {
    pub job: Option<String>,
    pub key: String,
    /// `env-workflow`, `env-job`, `env-step` or `with`.
    pub place: &'static str,
    /// Which one it is among the values with the same job, key and place (steps repeat keys).
    pub occurrence: usize,
    /// First characters only.
    pub preview: String,
    pub length: usize,
    /// Whether PC006 reports it.
    pub flagged: bool,
    pub score: Option<f32>,
}

impl LabelTarget {
    /// Whether `message` is the PC006 finding for this value.
    pub fn is_reported_as(&self, message: &str) -> bool {
        let job = self.job.as_deref().unwrap_or("");
        let start = match self.place {
            "env-workflow" => format!("Pipeline env '{}' may", self.key),
            "env-job" => format!("Job '{job}' env '{}' may", self.key),
            "env-step" => format!("Job '{job}' step env '{}' may", self.key),
            _ => format!("Job '{job}' step input '{}' may", self.key),
        };
        message.starts_with(&start)
    }
}

/// Every value of `content` the secret check looks at, in the order [`save_label`] counts occurrences.
/// `use_ml` is the config's `ml_secret_detection`.
pub fn label_targets(content: &str, use_ml: bool) -> Result<Vec<LabelTarget>, String> {
    use crate::auditors::secrets;
    let provider = parsers::detect_provider(content).map_err(|e| e.to_string())?;
    let pipeline = parsers::parse(content, provider).map_err(|e| e.to_string())?;
    let mut seen: std::collections::HashMap<(Option<String>, String, &str), usize> =
        Default::default();
    let mut out = Vec::new();
    for (job, key, value, place) in crate::gui_report::raw_values(&pipeline) {
        let n = seen.entry((job.clone(), key.clone(), place)).or_insert(0);
        let occurrence = *n;
        *n += 1;
        // the audit looks at `with:` inputs only when the learned detector is on
        let e = secrets::explain_value(&key, &value, place, use_ml);
        out.push(LabelTarget {
            job,
            preview: crate::gui_report::mask(&value),
            length: value.chars().count(),
            flagged: e.flagged && (use_ml || place != "with"),
            score: e.score,
            key,
            place,
            occurrence,
        });
    }
    Ok(out)
}

/// What the detector did with one value of `content` (the one `target` names): the network, the forest, the team
/// head, the verdict. `None` when the value is no longer in the file or the file changed under the target.
pub fn trace_of(
    content: &str,
    target: &LabelTarget,
) -> Option<crate::auditors::secret_model::Trace> {
    let (key, value, place) = value_of(content, target)?;
    let judged = crate::auditors::secrets::judged_value(&key, &value, place);
    let mut trace = crate::auditors::secret_model::trace(&key, &judged, place);
    trace.wrapped = judged != value;
    Some(trace)
}

/// Which positions of the value `target` names push the score up; see `secret_model::explain_positions`.
pub fn heat_of(content: &str, target: &LabelTarget) -> Option<Vec<f32>> {
    let (key, value, place) = value_of(content, target)?;
    let judged = crate::auditors::secrets::judged_value(&key, &value, place);
    Some(crate::auditors::secret_model::explain_positions(
        &key, &judged, place,
    ))
}

fn value_of(content: &str, target: &LabelTarget) -> Option<(String, String, &'static str)> {
    let provider = parsers::detect_provider(content).ok()?;
    let pipeline = parsers::parse(content, provider).ok()?;
    let (_, key, value, place) = crate::gui_report::raw_values(&pipeline)
        .into_iter()
        .filter(|(j, k, _, p)| *j == target.job && *k == target.key && *p == target.place)
        .nth(target.occurrence)?;
    if crate::gui_report::mask(&value) != target.preview {
        return None;
    }
    Some((key, value, place))
}

/// Keep the person's verdict ("secret" or "not_secret") on one value of one file.
///
/// The value is identified by file, job, key, place and which occurrence of that triple it is (steps repeat keys),
/// and it is looked up again in the file on disk, so the page never sends the value and a changed file is refused.
/// The record holds the model's input features, not the value, so `ml/secrets/feedback.py` can use it to measure and
/// retrain the detector. Features are not encryption: a short, guessable password can still be confirmed by someone who
/// holds the file and guesses, so the file is created private (mode 600) and stays on this computer.
pub fn save_label(feedback: &Path, base: &Path, body: &Value) -> Result<Value, String> {
    use crate::auditors::{secret_model, secrets};
    let text = |k: &str| body.get(k).and_then(Value::as_str);
    let (Some(path), Some(key), Some(place), Some(label), Some(preview)) = (
        text("path"),
        text("key"),
        text("place"),
        text("label"),
        text("preview"),
    ) else {
        return Err("need path, key, place, label and preview".into());
    };
    if label != "secret" && label != "not_secret" {
        return Err("label must be \"secret\" or \"not_secret\"".into());
    }
    let job = text("job");
    let occurrence = body.get("occurrence").and_then(Value::as_u64).unwrap_or(0) as usize;
    let length = body.get("length").and_then(Value::as_u64);
    let root = base.canonicalize().map_err(|e| e.to_string())?;
    let target = listed_file(base, path)?;
    let content = std::fs::read_to_string(&target).map_err(|e| e.to_string())?;
    if content.len() > 1024 * 1024 {
        return Err("file too large (limit 1 MB)".into());
    }
    let provider = parsers::detect_provider(&content).map_err(|e| e.to_string())?;
    let pipeline = parsers::parse(&content, provider).map_err(|e| e.to_string())?;
    let found = crate::gui_report::raw_values(&pipeline)
        .into_iter()
        .filter(|(j, k, _, p)| j.as_deref() == job && k.as_str() == key && *p == place)
        .nth(occurrence);
    let Some((_, _, value, _)) = found else {
        return Err("that value is no longer in the file; check the file again".into());
    };
    let chars = value.chars().count();
    if crate::gui_report::mask(&value) != preview || length.is_some_and(|l| l as usize != chars) {
        return Err("the file changed since it was checked; check it again".into());
    }
    let e = secrets::explain_value(key, &value, place, true);
    // the features of what the verdict rests on, so that retraining learns from the secret, not from its wrapper
    let (sparse, dense) =
        secret_model::features(key, &secrets::judged_value(key, &value, place), place);
    let (n_sparse, n_dense, hidden) = secret_model::input_sizes();
    let record = json!({
        "v": 1,
        "ts": SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        "label": label,
        "file": path,
        "root": root.file_name().map(|n| n.to_string_lossy().into_owned()),
        "job": job,
        "key": key,
        "place": place,
        "occurrence": occurrence,
        "length": chars,
        "score": e.score,
        "flagged": e.flagged,
        "heuristic": e.heuristic,
        "feature_version": secret_model::FEATURE_VERSION,
        "n_sparse": n_sparse,
        "n_dense": n_dense,
        "hidden": hidden,
        "sparse": sparse,
        "dense": dense,
    });
    let dir = feedback
        .parent()
        .ok_or_else(|| "bad feedback path".to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(feedback)
        .map_err(|e| format!("could not open {}: {e}", feedback.display()))?;
    use std::io::Write;
    writeln!(file, "{record}").map_err(|e| format!("could not write: {e}"))?;
    let mut summary = read_labels(feedback);
    summary["saved"] = json!(label);
    Ok(summary)
}

/// The latest verdict for each value, without any features: `{path, lines, labelled, secret, not_secret, items}`.
pub fn read_labels(feedback: &Path) -> Value {
    let text = std::fs::read_to_string(feedback).unwrap_or_default();
    let mut latest: std::collections::BTreeMap<String, Value> = Default::default();
    let mut lines = 0usize;
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        lines += 1;
        let id = format!(
            "{}|{}|{}|{}|{}|{}",
            v["root"], v["file"], v["job"], v["key"], v["place"], v["occurrence"]
        );
        let item = json!({
            "root": v["root"], "file": v["file"], "job": v["job"], "key": v["key"],
            "place": v["place"], "occurrence": v["occurrence"], "label": v["label"],
        });
        latest.insert(id, item); // a later line replaces an earlier verdict on the same value
    }
    let items: Vec<Value> = latest.into_values().take(5000).collect();
    let count = |l: &str| items.iter().filter(|i| i["label"] == l).count();
    json!({
        "path": feedback.to_string_lossy(),
        "lines": lines,
        "labelled": items.len(),
        "secret": count("secret"),
        "not_secret": count("not_secret"),
        "items": items,
    })
}

/// Write the dashboard's rule toggles and ignore list to the settings file in force, or to a new `.pipecheckerrc.yml`.
pub fn save_config(base: &Path, body: &Value) -> Result<Value, String> {
    let mut config: Config =
        serde_json::from_value(body.clone()).map_err(|e| format!("bad config: {e}"))?;
    if config.ignore.len() > 200
        || config
            .ignore
            .iter()
            .any(|g| g.len() > 300 || g.contains(".."))
    {
        return Err("bad ignore list".into());
    }
    let root = base.canonicalize().map_err(|e| e.to_string())?;
    let (file, settings) = folder_settings(base);
    // a file with a mistake is left alone: what it was meant to say would be lost
    let old = settings?;
    // The panel only shows the on/off switches, so keep what is written by hand: the per-rule levels (PC011: info) and
    // the team's own weights.
    config.codes = old.codes;
    config.ml_user_weights = config.ml_user_weights.or(old.ml_user_weights);
    let yaml = serde_yaml::to_string(&config).map_err(|e| e.to_string())?;
    let (target, kept) = match file {
        Some(file) => {
            // the copy goes beside the settings file, which may be above the chosen folder
            let kept = save_over(file.parent().unwrap_or(&root), &file, &yaml)?;
            (file, Some(kept))
        }
        None => {
            let new = root.join(".pipecheckerrc.yml");
            replace_file(&new, &yaml).map_err(|e| format!("could not write: {e}"))?;
            (new, None)
        }
    };
    Ok(json!({ "saved": rel(&root, &target), "backup": kept }))
}

fn expand(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::var("HOME")
            .map(|h| PathBuf::from(h).join(rest))
            .unwrap_or_else(|_| PathBuf::from(p)),
        None if p == "~" => std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(p)),
        None => PathBuf::from(p),
    }
}

/// List one folder for the in-page folder picker: sub-folders and YAML files only.
pub fn browse(path: Option<&str>) -> Result<Value, String> {
    let home = std::env::var("HOME").ok().map(PathBuf::from);
    let start = match path.filter(|p| !p.is_empty()) {
        Some(p) => expand(p),
        None => home.clone().unwrap_or_else(|| PathBuf::from("/")),
    };
    let dir = start
        .canonicalize()
        .map_err(|_| "that folder does not exist".to_string())?;
    if !dir.is_dir() {
        return Err("that is a file, not a folder".into());
    }
    let mut entries: Vec<(bool, String, Value)> = Vec::new();
    for e in std::fs::read_dir(&dir)
        .map_err(|e| format!("cannot read this folder: {e}"))?
        .flatten()
    {
        let name = e.file_name().to_string_lossy().into_owned();
        let p = e.path();
        if p.is_dir() {
            if name.starts_with('.') && !PIPELINE_DIRS.contains(&name.as_str()) {
                continue;
            }
            // how many YAML files sit directly inside, or in .github/workflows
            let count = |d: &Path| {
                std::fs::read_dir(d)
                    .map(|r| {
                        r.flatten()
                            .filter(|x| is_yaml(&x.file_name().to_string_lossy()))
                            .count()
                    })
                    .unwrap_or(0)
            };
            let yaml = count(&p) + count(&p.join(".github/workflows"));
            entries.push((
                true,
                name.to_lowercase(),
                json!({ "name": name, "kind": "dir", "yaml": yaml }),
            ));
        } else if is_yaml(&name) {
            entries.push((
                false,
                name.to_lowercase(),
                json!({ "name": name, "kind": "yaml" }),
            ));
        }
    }
    entries.sort_by(|a, b| (!a.0, &a.1).cmp(&(!b.0, &b.1)));
    let truncated = entries.len() > 600;
    entries.truncate(600);
    let crumbs: Vec<Value> = {
        let mut acc = PathBuf::new();
        dir.components()
            .map(|c| {
                acc.push(c.as_os_str());
                let label = match c {
                    std::path::Component::RootDir => "/".to_string(),
                    other => other.as_os_str().to_string_lossy().into_owned(),
                };
                json!({ "name": label, "path": acc.to_string_lossy() })
            })
            .collect()
    };
    let total = Search::run(&dir, PICKER_FILES).files;
    let pipelines = total
        .iter()
        .filter(|p| matches!(provider_of(p), Ok(Some(_))))
        .count();
    let quick: Vec<Value> = home
        .iter()
        .flat_map(|h| {
            [
                ("Home", h.clone()),
                ("Desktop", h.join("Desktop")),
                ("Documents", h.join("Documents")),
                ("Downloads", h.join("Downloads")),
            ]
        })
        .filter(|(_, p)| p.is_dir())
        .map(|(n, p)| json!({ "name": n, "path": p.to_string_lossy() }))
        .collect();
    Ok(json!({
        "path": dir.to_string_lossy(),
        "parent": dir.parent().map(|p| p.to_string_lossy().into_owned()),
        "crumbs": crumbs,
        "entries": entries.into_iter().map(|e| e.2).collect::<Vec<_>>(),
        "truncated": truncated,
        "yaml_total": total.len(),
        "pipelines": pipelines,
        "quick": quick,
    }))
}

/// Ask the operating system for a folder or a YAML file with its own window (macOS only).
/// `Ok(None)` means the person cancelled.
pub fn native_pick(kind: &str) -> Result<Option<String>, String> {
    if !cfg!(target_os = "macos") {
        return Err(
            "the system window is only available on macOS; use the built-in browser".into(),
        );
    }
    // `activate` brings the window in front of the browser instead of opening behind it
    let script = if kind == "file" {
        "tell current application\nactivate\nreturn POSIX path of (choose file with prompt \"Choose a pipeline YAML file\" of type {\"yml\", \"yaml\"})\nend tell"
    } else {
        "tell current application\nactivate\nreturn POSIX path of (choose folder with prompt \"Choose the folder to scan\")\nend tell"
    };
    let out = Command::new("osascript")
        .args(["-e", script])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("could not open the system window: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return if err.contains("-128") || err.to_lowercase().contains("cancel") {
            Ok(None)
        } else {
            Err("the system window failed".into())
        };
    }
    let p = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Ok((!p.is_empty()).then_some(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn project_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pipechecker_ops_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".github/workflows")).unwrap();
        fs::write(
            dir.join(".github/workflows/ci.yml"),
            "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n",
        )
        .unwrap();
        dir
    }

    #[test]
    fn project_lists_files_and_config() {
        let dir = project_dir("info");
        let p = project(&dir);
        assert_eq!(p["files"][0]["path"], ".github/workflows/ci.yml");
        assert_eq!(p["config"]["rules"]["missing_secrets"], true);
        assert_eq!(p["templates"].as_array().unwrap().len(), 4);
    }

    /// A Kubernetes file with several documents is valid YAML, with a byte order mark too, and is not a pipeline.
    #[test]
    fn a_file_with_a_mark_and_several_documents_is_not_called_invalid() {
        let dir = project_dir("mark");
        let file = dir.join("deploy.yml");
        let documents = "a: 1\nb: 2\n---\na: 3\nb: 4\n";
        for text in [documents.to_string(), format!("\u{feff}{documents}")] {
            fs::write(&file, text).unwrap();
            assert_eq!(provider_of(&file), Ok(None));
        }
    }

    #[test]
    fn dangerous_arguments_are_rejected_before_anything_runs() {
        let exe = PathBuf::from("/definitely/not/a/binary");
        for bad in [
            vec!["gui"],
            vec!["--watch"],
            vec!["../../etc/passwd"],
            vec!["/etc/passwd"],
            vec!["~/secrets"],
        ] {
            let args: Vec<String> = bad.iter().map(|s| s.to_string()).collect();
            let e = run_cli_with(&exe, Path::new("."), &args).unwrap_err();
            assert!(e.starts_with("rejected"), "{bad:?}: {e}");
        }
        let many: Vec<String> = (0..30).map(|i| format!("a{i}")).collect();
        assert!(run_cli_with(&exe, Path::new("."), &many).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn run_cli_spawns_a_program_without_a_shell() {
        // `echo` stands in for the CLI: the semicolon must stay a plain argument, not start a second command
        let r = run_cli_with(
            Path::new("/bin/echo"),
            Path::new("."),
            &["hello;".to_string(), "world".to_string()],
        )
        .unwrap();
        assert_eq!(r["stdout"].as_str().unwrap().trim(), "hello; world");
        assert_eq!(r["code"], 0);
    }

    #[test]
    fn save_file_keeps_a_backup_and_refuses_other_paths() {
        let dir = project_dir("save");
        fs::write(dir.join("notes.txt"), "keep me").unwrap();
        let ok = save_file(&dir, ".github/workflows/ci.yml", "on: push\njobs: {}\n").unwrap();
        assert!(dir.join(ok["backup"].as_str().unwrap()).exists());
        assert!(fs::read_to_string(dir.join(".github/workflows/ci.yml"))
            .unwrap()
            .contains("jobs: {}"));
        for bad in [
            "notes.txt",
            "../outside.yml",
            ".github/workflows/missing.yml",
        ] {
            assert!(save_file(&dir, bad, "x").is_err(), "{bad}");
        }
        assert_eq!(
            fs::read_to_string(dir.join("notes.txt")).unwrap(),
            "keep me"
        );
    }

    #[test]
    fn a_save_without_a_backup_is_refused() {
        let dir = project_dir("nobackup");
        let ci = dir.join(".github/workflows/ci.yml");
        let settings = dir.join(".pipecheckerrc.yml");
        fs::write(&settings, "ignore: []\n").unwrap();
        // a plain file where the folder of copies belongs
        fs::write(dir.join(".pipechecker-backups"), "").unwrap();
        let before = fs::read_to_string(&ci).unwrap();
        for refused in [
            save_file(&dir, ".github/workflows/ci.yml", "on: push\n"),
            save_config(&dir, &json!({ "ignore": ["x"], "rules": {} })),
        ] {
            let e = refused.unwrap_err();
            assert!(e.contains("could not back up"), "{e}");
        }
        assert_eq!(fs::read_to_string(&ci).unwrap(), before);
        assert_eq!(fs::read_to_string(&settings).unwrap(), "ignore: []\n");
    }

    #[test]
    fn finds_yaml_in_any_layout_and_skips_junk_folders() {
        let dir = project_dir("yaml");
        fs::create_dir_all(dir.join("deploy/prod")).unwrap();
        fs::create_dir_all(dir.join("node_modules/pkg")).unwrap();
        fs::create_dir_all(dir.join(".git/hooks")).unwrap();
        fs::write(
            dir.join("deploy/prod/pipeline.yaml"),
            "stages:\n  - build\nbuild:\n  stage: build\n  script:\n    - echo hi\n",
        )
        .unwrap();
        fs::write(dir.join("deploy/settings.yml"), "just: a setting\n").unwrap();
        fs::write(dir.join("node_modules/pkg/ignored.yml"), "x: 1\n").unwrap();
        fs::write(dir.join(".git/hooks/ignored.yml"), "x: 1\n").unwrap();
        fs::write(dir.join("notes.txt"), "not yaml").unwrap();
        let found: Vec<String> = yaml_files(&dir).iter().map(|p| rel(&dir, p)).collect();
        assert!(
            found.contains(&".github/workflows/ci.yml".to_string()),
            "{found:?}"
        );
        assert!(
            found.contains(&"deploy/prod/pipeline.yaml".to_string()),
            "{found:?}"
        );
        assert!(found.contains(&"deploy/settings.yml".to_string()));
        assert!(!found
            .iter()
            .any(|f| f.contains("node_modules") || f.contains(".git/")));
        // pipelines are listed first and labelled; plain YAML is kept but marked as not a pipeline
        let p = project(&dir);
        let files = p["files"].as_array().unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(files[0]["pipeline"], true);
        let settings = files
            .iter()
            .find(|f| f["path"] == "deploy/settings.yml")
            .unwrap();
        assert_eq!(settings["pipeline"], false);
        let gitlab = files
            .iter()
            .find(|f| f["path"] == "deploy/prod/pipeline.yaml")
            .unwrap();
        assert_eq!(gitlab["provider"], "GitLab CI");
    }

    #[test]
    fn a_search_that_stops_early_says_why() {
        let dir = project_dir("limits");
        for i in 0..3 {
            fs::write(dir.join(format!("f{i}.yml")), "x: 1\n").unwrap();
        }
        // four files in all: exactly at the limit nothing was left out
        assert_eq!(Search::run(&dir, 4).stopped, None);
        let cut = Search::run(&dir, 3);
        assert_eq!((cut.files.len(), cut.stopped), (3, Some(Limit::Files)));

        let level8 = dir.join("1/2/3/4/5/6/7/8");
        fs::create_dir_all(level8.join("9")).unwrap();
        fs::write(level8.join("in.yml"), "x: 1\n").unwrap();
        assert!(project(&dir)["truncated"].is_null(), "no YAML is left out");
        fs::write(level8.join("9/out.yml"), "x: 1\n").unwrap();
        let p = project(&dir);
        assert_eq!(p["truncated"], "8 folder levels");
        assert_eq!(p["total"], 5);
        assert!(listed_file(&dir, "1/2/3/4/5/6/7/8/in.yml").is_ok());
        assert!(listed_file(&dir, "1/2/3/4/5/6/7/8/9/out.yml").is_err());
    }

    #[test]
    fn a_listed_file_is_one_the_search_finds() {
        let dir = project_dir("listed");
        for folder in ["node_modules/pkg", ".hidden", "deploy"] {
            fs::create_dir_all(dir.join(folder)).unwrap();
            fs::write(dir.join(folder).join("x.yml"), "x: 1\n").unwrap();
        }
        fs::write(dir.join("notes.txt"), "x").unwrap();
        for good in [
            ".github/workflows/ci.yml",
            "deploy/x.yml",
            "./deploy/../deploy/x.yml",
        ] {
            assert!(listed_file(&dir, good).is_ok(), "{good}");
        }
        for bad in [
            "",
            ".",
            "deploy",
            "notes.txt",
            "missing.yml",
            "node_modules/pkg/x.yml",
            ".hidden/x.yml",
            "../x.yml",
            "/etc/hosts",
        ] {
            assert!(listed_file(&dir, bad).is_err(), "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn yaml_search_never_follows_symlinks() {
        let dir = project_dir("links");
        let outside = std::env::temp_dir().join(format!("pipechecker_out_{}", std::process::id()));
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.yml"), "x: 1\n").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
        std::os::unix::fs::symlink(outside.join("secret.yml"), dir.join("file-link.yml")).unwrap();
        let found: Vec<String> = yaml_files(&dir).iter().map(|p| rel(&dir, p)).collect();
        assert!(
            !found
                .iter()
                .any(|f| f.contains("link") || f.contains("secret")),
            "{found:?}"
        );
        for path in ["link/secret.yml", "file-link.yml"] {
            assert!(listed_file(&dir, path).is_err(), "{path}");
        }
    }

    #[test]
    fn browse_lists_folders_and_yaml_for_the_picker() {
        let dir = project_dir("browse");
        fs::create_dir_all(dir.join("apps/web")).unwrap();
        fs::write(dir.join("apps/web/ci.yml"), "on: push\njobs: {}\n").unwrap();
        fs::write(dir.join("readme.md"), "x").unwrap();
        fs::write(dir.join("top.yaml"), "a: 1\n").unwrap();
        let b = browse(Some(&dir.to_string_lossy())).unwrap();
        let names: Vec<(&str, &str)> = b["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| (e["name"].as_str().unwrap(), e["kind"].as_str().unwrap()))
            .collect();
        // folders first, then YAML files; other files are not listed
        assert_eq!(names.first().map(|n| n.1), Some("dir"), "{names:?}");
        assert!(names.contains(&("top.yaml", "yaml")));
        assert!(!names.iter().any(|n| n.0 == "readme.md"));
        assert!(names.contains(&(".github", "dir")));
        assert!(b["yaml_total"].as_u64().unwrap() >= 3);
        assert_eq!(
            b["crumbs"].as_array().unwrap().last().unwrap()["path"],
            b["path"]
        );
        assert!(browse(Some("/definitely/not/here")).is_err());
        assert!(browse(Some(&dir.join("top.yaml").to_string_lossy())).is_err());
    }

    #[test]
    fn config_roundtrips_through_the_file() {
        let dir = project_dir("cfg");
        let body = json!({ "ignore": ["old-*.yml"], "rules": { "timeout_validation": false } });
        save_config(&dir, &body).unwrap();
        let p = project(&dir);
        assert_eq!(p["config"]["rules"]["timeout_validation"], false);
        assert_eq!(p["config"]["rules"]["missing_secrets"], true);
        assert_eq!(p["config"]["ignore"][0], "old-*.yml");
        assert_eq!(p["config_file"], ".pipecheckerrc.yml");
        assert!(save_config(&dir, &json!({ "ignore": ["../x"] })).is_err());
    }

    #[test]
    fn saving_the_panel_keeps_rule_levels_written_by_hand() {
        let dir = project_dir("cfg_levels");
        std::fs::write(
            dir.join(".pipecheckerrc.yml"),
            "ml_user_weights: team.json\nrules:\n  PC011: info\n  PC007: off\n",
        )
        .unwrap();
        save_config(
            &dir,
            &json!({ "rules": { "timeout_validation": false }, "ignore": [] }),
        )
        .unwrap();
        let p = project(&dir);
        assert_eq!(p["config"]["rules"]["timeout_validation"], false);
        assert_eq!(p["config"]["rules"]["PC011"], "info");
        assert_eq!(p["config"]["rules"]["PC007"], "off");
        assert_eq!(p["config"]["ml_user_weights"], "team.json");
        assert!(p["config_error"].is_null());
    }

    #[test]
    fn a_config_with_a_mistake_is_reported_to_the_page() {
        let dir = project_dir("cfg_bad");
        std::fs::write(
            dir.join(".pipecheckerrc.yml"),
            "rules:\n  timeout_validaton: false\n",
        )
        .unwrap();
        let p = project(&dir);
        assert!(p["config_error"]
            .as_str()
            .unwrap()
            .contains("timeout_validaton"));
        // the panel still has sensible defaults to show
        assert_eq!(p["config"]["rules"]["timeout_validation"], true);
    }

    #[test]
    fn writes_in_the_same_second_never_replace_an_earlier_backup() {
        let dir = project_dir("backup-same-second");
        let file = dir.join(".github/workflows/ci.yml");
        let mut kept = Vec::new();
        for n in 0..5 {
            fs::write(&file, format!("version {n}\n")).unwrap();
            kept.push(backup(&dir, &file).expect("a backup is made"));
        }
        let mut distinct = kept.clone();
        distinct.sort();
        distinct.dedup();
        assert_eq!(distinct.len(), 5, "{kept:?}");
        let copies = backups_of(&dir, &file);
        assert_eq!(copies.len(), 5);
        // every version survives, and newest comes first
        let texts: Vec<String> = copies
            .iter()
            .map(|c| fs::read_to_string(&c.path).unwrap())
            .collect();
        assert_eq!(
            texts,
            [
                "version 4\n",
                "version 3\n",
                "version 2\n",
                "version 1\n",
                "version 0\n"
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backups_of_only_claims_the_copies_of_that_file() {
        let dir = project_dir("backup-claims");
        let file = dir.join(".github/workflows/ci.yml");
        let other = dir.join(".github/workflows/ci.yml.old");
        fs::write(&other, "x").unwrap();
        backup(&dir, &file).unwrap();
        backup(&dir, &other).unwrap();
        let store = dir.join(".pipechecker-backups");
        fs::write(store.join(".github__workflows__ci.yml.notanumber.bak"), "x").unwrap();
        fs::write(store.join(".github__workflows__ci.yml.12-x.bak"), "x").unwrap();
        fs::write(store.join(".github__workflows__ci.yml.12.txt"), "x").unwrap();
        assert_eq!(backups_of(&dir, &file).len(), 1);
        assert_eq!(backups_of(&dir, &other).len(), 1);
        assert!(backups_of(&dir.join("nowhere"), &file).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }
}
