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

use crate::{discover_workflows, load_from, Config, DiscoveryOptions};

const MAX_OUTPUT: u64 = 2 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(60);
const CONFIG_NAMES: [&str; 3] = [
    ".pipecheckerrc.yml",
    ".pipecheckerrc.yaml",
    ".pipechecker.yml",
];
/// Arguments the console must not start: interactive modes, and the server itself.
const BLOCKED: [&str; 6] = ["gui", "hack", "completions", "--tui", "--watch", "-w"];

fn rel(base: &Path, p: &Path) -> String {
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

fn config_path(base: &Path) -> Option<PathBuf> {
    CONFIG_NAMES
        .iter()
        .map(|n| base.join(n))
        .find(|p| p.exists())
}

/// Everything the Project view shows: files, config, git state, templates.
pub fn project(base: &Path) -> Value {
    let root = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
    let files: Vec<Value> = discover_workflows(base, &DiscoveryOptions::default())
        .into_iter()
        .map(PathBuf::from)
        .filter(|p| {
            p.canonicalize()
                .map(|c| c.starts_with(&root))
                .unwrap_or(false)
        })
        .map(|p| {
            json!({
                "path": rel(base, &p),
                "bytes": std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0),
                "mtime": mtime(&p),
            })
        })
        .collect();
    let cfg_file = config_path(base);
    let config: Config = cfg_file
        .as_ref()
        .map(|p| load_from(&p.to_string_lossy()))
        .unwrap_or_default();
    json!({
        "base": root.to_string_lossy(),
        "files": files,
        "config": config,
        "config_file": cfg_file.map(|p| rel(base, &p)),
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

fn backup(base: &Path, file: &Path) -> Option<String> {
    let dir = base.join(".pipechecker-backups");
    std::fs::create_dir_all(&dir).ok()?;
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    let name = format!("{}.{stamp}.bak", rel(base, file).replace(['/', '\\'], "__"));
    std::fs::copy(file, dir.join(&name)).ok()?;
    Some(format!(".pipechecker-backups/{name}"))
}

/// Save new text for a discovered workflow file, keeping a backup of the old one.
pub fn save_file(base: &Path, path: &str, content: &str) -> Result<Value, String> {
    if content.len() > 1024 * 1024 {
        return Err("file too large (limit 1 MB)".into());
    }
    let root = base.canonicalize().map_err(|e| e.to_string())?;
    let target = root
        .join(path)
        .canonicalize()
        .map_err(|_| "no such file".to_string())?;
    let listed = discover_workflows(base, &DiscoveryOptions::default())
        .into_iter()
        .filter_map(|p| PathBuf::from(p).canonicalize().ok())
        .any(|p| p == target && p.starts_with(&root));
    if !listed {
        return Err("only workflow files found in the project can be saved".into());
    }
    let kept = backup(&root, &target);
    std::fs::write(&target, content).map_err(|e| format!("could not write: {e}"))?;
    Ok(json!({ "saved": path, "backup": kept, "bytes": content.len() }))
}

/// Write `.pipecheckerrc.yml` from the dashboard's rule toggles and ignore list.
pub fn save_config(base: &Path, body: &Value) -> Result<Value, String> {
    let config: Config =
        serde_json::from_value(body.clone()).map_err(|e| format!("bad config: {e}"))?;
    if config.ignore.len() > 200
        || config
            .ignore
            .iter()
            .any(|g| g.len() > 300 || g.contains(".."))
    {
        return Err("bad ignore list".into());
    }
    let target = base.join(".pipecheckerrc.yml");
    let kept = target.exists().then(|| backup(base, &target)).flatten();
    let yaml = serde_yaml::to_string(&config).map_err(|e| e.to_string())?;
    std::fs::write(&target, yaml).map_err(|e| format!("could not write: {e}"))?;
    Ok(json!({ "saved": ".pipecheckerrc.yml", "backup": kept }))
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

    #[test]
    fn dangerous_arguments_are_rejected_before_anything_runs() {
        let exe = PathBuf::from("/definitely/not/a/binary");
        for bad in [
            vec!["gui"],
            vec!["--tui"],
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
}
