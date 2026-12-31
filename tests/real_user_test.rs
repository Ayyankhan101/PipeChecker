//! How a real user runs the tool in a real project: whole-folder checks, CI exit codes, `--diff`,
//! config, suppression and baselines. Every test runs the real binary in its own throwaway folder.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

const BIN: &str = env!("CARGO_BIN_EXE_pipechecker");

/// Passes every check, no findings at all.
const CLEAN: &str = r#"name: clean
on: [push]
permissions:
  contents: read
concurrency:
  group: ${{ github.workflow }}-${{ github.ref }}
  cancel-in-progress: true
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: actions/checkout@v7
      - run: echo hi
"#;

/// Only an Info finding (PC007, "uses a secret").
const INFO_ONLY: &str = r#"name: info
on: [push]
permissions:
  contents: read
concurrency:
  group: ${{ github.workflow }}-${{ github.ref }}
  cancel-in-progress: true
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    steps:
      - uses: actions/checkout@v7
      - run: echo ${{ secrets.TOKEN }}
"#;

/// Exactly one Warning (PC014, no `permissions:`) and no errors. It has no timeout either, which
/// is only an Info finding (PC011).
const WARN_ONLY: &str = r#"name: warn
on: [push]
concurrency:
  group: warn
  cancel-in-progress: true
jobs:
  build:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - run: echo hi
"#;

/// A real error: `needs` points at a job that does not exist (PC004).
const BAD: &str = r#"name: bad
on: [push]
permissions:
  contents: read
concurrency:
  group: bad
  cancel-in-progress: true
jobs:
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 10
    needs: [ghost]
    steps:
      - uses: actions/checkout@v7
"#;

struct Proj {
    dir: PathBuf,
}

impl Proj {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pipechecker_ru_{}_{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Proj { dir }
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn wf(&self, name: &str, content: &str) {
        self.write(&format!(".github/workflows/{name}"), content);
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_in(".", args, &[])
    }

    fn run_env(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        self.run_in(".", args, env)
    }

    fn run_in(&self, sub: &str, args: &[&str], env: &[(&str, &str)]) -> Output {
        let mut cmd = Command::new(BIN);
        cmd.args(args).current_dir(self.dir.join(sub));
        // The suite may itself run on a pull request: keep CI settings out of the child.
        for var in [
            "GITHUB_BASE_REF",
            "CI_MERGE_REQUEST_TARGET_BRANCH_NAME",
            "NO_COLOR",
        ] {
            cmd.env_remove(var);
        }
        for (k, v) in env {
            cmd.env(k, v);
        }
        cmd.output().expect("run pipechecker")
    }

    fn git(&self, args: &[&str]) {
        self.git_in(".", args);
    }

    fn git_in(&self, sub: &str, args: &[&str]) {
        let out = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .current_dir(self.dir.join(sub))
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A repository whose first commit holds `clean.yml`, with a feature branch checked out.
    fn repo(&self, base_branch: &str) {
        self.git(&["init", "-q", "-b", base_branch]);
        self.wf("clean.yml", CLEAN);
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", "base"]);
        self.git(&["checkout", "-q", "-b", "feature"]);
    }
}

impl Drop for Proj {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// All of stdout must be exactly one JSON document.
fn json(o: &Output) -> serde_json::Value {
    serde_json::from_slice(&o.stdout)
        .unwrap_or_else(|e| panic!("stdout is not one JSON document ({e}):\n{}", out(o)))
}

// ---------------------------------------------------------------------------
// Exit codes
// ---------------------------------------------------------------------------

#[test]
fn ci_all_fails_when_any_workflow_has_an_error() {
    let p = Proj::new();
    p.wf("clean.yml", CLEAN);
    p.wf("bad.yml", BAD);
    let o = p.run(&["--ci", "--all"]);
    assert_eq!(
        o.status.code(),
        Some(1),
        "stdout: {}\nstderr: {}",
        out(&o),
        err(&o)
    );
    assert_eq!(json(&o).as_array().unwrap().len(), 2);
}

#[test]
fn ci_all_passes_when_everything_is_clean() {
    let p = Proj::new();
    p.wf("clean.yml", CLEAN);
    p.wf("info.yml", INFO_ONLY);
    let o = p.run(&["--ci", "--all"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
}

#[test]
fn all_with_json_fails_on_an_error_too() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    assert_eq!(p.run(&["--all", "--format", "json"]).status.code(), Some(1));
    assert_eq!(p.run(&["--all"]).status.code(), Some(1));
}

#[test]
fn strict_does_not_fail_on_info_only() {
    let p = Proj::new();
    p.wf("info.yml", INFO_ONLY);
    assert_eq!(
        p.run(&["--strict", ".github/workflows/info.yml"])
            .status
            .code(),
        Some(0)
    );
    assert_eq!(p.run(&["--strict", "--all"]).status.code(), Some(0));
    assert_eq!(
        p.run(&["--ci", ".github/workflows/info.yml"]).status.code(),
        Some(0)
    );
}

#[test]
fn strict_fails_on_a_warning_and_plain_run_does_not() {
    let p = Proj::new();
    p.wf("warn.yml", WARN_ONLY);
    assert_eq!(
        p.run(&["--strict", ".github/workflows/warn.yml"])
            .status
            .code(),
        Some(1)
    );
    assert_eq!(p.run(&["--strict", "--all"]).status.code(), Some(1));
    assert_eq!(
        p.run(&[".github/workflows/warn.yml"]).status.code(),
        Some(0)
    );
    assert_eq!(p.run(&["--all"]).status.code(), Some(0));
}

#[test]
fn warnings_are_shown_when_not_strict() {
    let p = Proj::new();
    p.wf("warn.yml", WARN_ONLY);
    for args in [vec!["--all"], vec![".github/workflows/warn.yml"]] {
        let o = p.run(&args);
        assert!(out(&o).contains("PC014"), "{args:?}: {}", out(&o));
    }
}

#[test]
fn a_file_that_cannot_be_read_is_an_error_not_a_pass() {
    let p = Proj::new();
    assert_eq!(p.run(&["missing.yml"]).status.code(), Some(1));
    p.wf("clean.yml", CLEAN);
    p.write("broken.yml", "{{{ not yaml");
    assert_eq!(p.run(&["broken.yml"]).status.code(), Some(1));
}

// ---------------------------------------------------------------------------
// Output formats are one clean document
// ---------------------------------------------------------------------------

#[test]
fn all_json_is_one_array_with_the_file_name_on_each_entry() {
    let p = Proj::new();
    p.wf("clean.yml", CLEAN);
    p.wf("bad.yml", BAD);
    let v = json(&p.run(&["--all", "--format", "json"]));
    let files: Vec<&str> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["file"].as_str().unwrap())
        .collect();
    assert_eq!(
        files,
        [".github/workflows/bad.yml", ".github/workflows/clean.yml"]
    );
    assert!(v[0]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["rule_code"] == "PC004"));
}

#[test]
fn single_file_json_stays_one_object_and_names_the_file() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    let v = json(&p.run(&["--format", "json", ".github/workflows/bad.yml"]));
    assert!(v.is_object());
    assert_eq!(v["file"], ".github/workflows/bad.yml");
    assert!(v["issues"].is_array());
}

#[test]
fn all_sarif_is_one_document_with_every_file() {
    let p = Proj::new();
    p.wf("warn.yml", WARN_ONLY);
    p.wf("bad.yml", BAD);
    let v = json(&p.run(&["--all", "--format", "sarif"]));
    assert_eq!(v["version"], "2.1.0");
    assert_eq!(v["runs"].as_array().unwrap().len(), 1);
    let results = v["runs"][0]["results"].as_array().unwrap();
    let uris: Vec<&str> = results
        .iter()
        .map(|r| {
            r["locations"][0]["physicalLocation"]["artifactLocation"]["uri"]
                .as_str()
                .unwrap()
        })
        .collect();
    assert!(uris.contains(&".github/workflows/bad.yml"), "{uris:?}");
    assert!(uris.contains(&".github/workflows/warn.yml"), "{uris:?}");
    assert!(uris.iter().all(|u| !u.starts_with("./")));
}

#[test]
fn github_format_prints_workflow_annotations() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    p.wf("warn.yml", WARN_ONLY);
    let o = p.run(&["--all", "--format", "github"]);
    let text = out(&o);
    assert!(
        text.contains("::error file=.github/workflows/bad.yml,line=12,col=5,title=PC004::"),
        "{text}"
    );
    assert!(
        text.contains("::warning file=.github/workflows/warn.yml,"),
        "{text}"
    );
    assert!(!text.contains("file=./"), "{text}");
    assert_eq!(o.status.code(), Some(1));
}

#[test]
fn github_format_keeps_each_finding_on_one_line() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    let text = out(&p.run(&["--format", "github", ".github/workflows/bad.yml"]));
    assert!(text
        .lines()
        .filter(|l| l.starts_with("::error"))
        .all(|l| !l.contains('\r')));
}

#[test]
fn machine_formats_keep_stdout_clean_in_diff_mode() {
    let p = Proj::new();
    p.repo("master");
    let o = p.run(&["--ci", "--diff"]);
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert_eq!(json(&o), serde_json::json!([]));
    let o = p.run(&["--diff", "--format", "sarif"]);
    let v = json(&o);
    assert_eq!(v["runs"][0]["results"], serde_json::json!([]));
}

// ---------------------------------------------------------------------------
// Folders and auto-detect
// ---------------------------------------------------------------------------

#[test]
fn a_folder_argument_checks_every_workflow_in_it() {
    // the bundled GitHub Action passes `.github/workflows` by default
    let p = Proj::new();
    p.wf("clean.yml", CLEAN);
    p.wf("bad.yml", BAD);
    let o = p.run(&[".github/workflows"]);
    assert_eq!(o.status.code(), Some(1), "{}\n{}", out(&o), err(&o));
    assert!(out(&o).contains("bad.yml"), "{}", out(&o));
    assert!(!err(&o).contains("Is a directory"));
}

#[test]
fn a_folder_with_no_workflows_is_an_error() {
    let p = Proj::new();
    fs::create_dir_all(p.dir.join("empty")).unwrap();
    assert_eq!(p.run(&["empty"]).status.code(), Some(1));
}

#[test]
fn project_root_folder_finds_the_workflows_in_it() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    assert_eq!(p.run(&["."]).status.code(), Some(1));
}

#[test]
fn no_argument_checks_every_workflow_in_the_project() {
    let p = Proj::new();
    p.wf("aaa.yml", BAD);
    p.wf("ci.yml", CLEAN);
    p.wf("zzz.yml", BAD);
    let o = p.run(&[]);
    assert_eq!(o.status.code(), Some(1), "{}\n{}", out(&o), err(&o));
    assert!(
        err(&o).contains("Checking 3 workflow file(s)"),
        "{}",
        err(&o)
    );
    for name in ["aaa.yml", "zzz.yml"] {
        assert!(out(&o).contains(name), "{name} was skipped: {}", out(&o));
    }
}

#[test]
fn no_argument_and_all_give_the_same_answer() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    p.wf("warn.yml", WARN_ONLY);
    let bare = p.run(&["--format", "json"]);
    let all = p.run(&["--all", "--format", "json"]);
    assert_eq!(bare.status.code(), all.status.code());
    assert_eq!(json(&bare), json(&all));
    assert!(json(&bare).is_array());
}

#[test]
fn no_argument_in_a_project_with_one_workflow_still_checks_it() {
    let p = Proj::new();
    p.wf("only.yml", CLEAN);
    assert_eq!(p.run(&[]).status.code(), Some(0));
    p.wf("only.yml", BAD);
    assert_eq!(p.run(&[]).status.code(), Some(1));
}

#[test]
fn no_argument_with_no_workflows_says_where_it_looked() {
    let p = Proj::new();
    let o = p.run(&[]);
    assert_eq!(o.status.code(), Some(1));
    assert!(err(&o).contains(".github/workflows"), "{}", err(&o));
    assert!(err(&o).contains(".gitlab-ci.yml"), "{}", err(&o));
}

#[test]
fn a_bare_watch_starts_by_checking_the_whole_project() {
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::mpsc;
    use std::time::Duration;

    let p = Proj::new();
    p.wf("bad.yml", BAD);
    p.wf("clean.yml", CLEAN);
    let mut child = Command::new(BIN)
        .arg("--watch")
        .current_dir(&p.dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut seen = String::new();
        let mut buf = [0u8; 512];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 {
                break;
            }
            seen.push_str(&String::from_utf8_lossy(&buf[..n]));
            if seen.contains("bad.yml") {
                let _ = tx.send(seen);
                return;
            }
        }
    });
    let first = rx.recv_timeout(Duration::from_secs(20));
    let _ = child.kill();
    let _ = child.wait();
    assert!(
        first.is_ok(),
        "a bare --watch printed nothing about bad.yml"
    );
}

/// Editors and PipeChecker itself save by putting a new file in the place of the old one. A watch on the file is lost
/// then (Linux), so the second save is the one that shows it. The files beside it are not checked.
#[test]
fn watching_one_file_goes_on_after_it_is_replaced() {
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    let p = Proj::new();
    p.wf("one.yml", CLEAN);
    p.wf("other.yml", CLEAN);
    let mut child = Command::new(BIN)
        .args(["./.github/workflows/one.yml", "--watch"])
        .current_dir(&p.dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let seen = Arc::new(Mutex::new(String::new()));
    let writer = Arc::clone(&seen);
    std::thread::spawn(move || {
        let mut buf = [0u8; 512];
        while let Ok(n) = stdout.read(&mut buf) {
            if n == 0 {
                break;
            }
            writer
                .lock()
                .unwrap()
                .push_str(&String::from_utf8_lossy(&buf[..n]));
        }
    });
    let folder = p.dir.join(".github/workflows");
    let mut missed = None;
    for (n, job) in ["first", "second", "third"].into_iter().enumerate() {
        let text = BAD.replace("ghost", &format!("ghost-{job}"));
        assert_ne!(text, BAD);
        // the watch starts after the first pass, at a moment nobody can see from outside: save again until it shows
        let wanted = format!("ghost-{job}");
        let end = Instant::now() + Duration::from_secs(20);
        while !seen.lock().unwrap().contains(&wanted) {
            if Instant::now() > end {
                missed = Some(n);
                break;
            }
            fs::write(folder.join("other.yml"), BAD.replace("ghost", "neighbour")).unwrap();
            fs::write(folder.join("new.tmp"), &text).unwrap();
            fs::rename(folder.join("new.tmp"), folder.join("one.yml")).unwrap();
            std::thread::sleep(Duration::from_millis(500));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    let seen = seen.lock().unwrap();
    assert_eq!(missed, None, "a save was not noticed: {seen}");
    assert!(!seen.contains("neighbour"), "{seen}");
}

#[test]
fn fix_without_a_file_still_picks_one_and_says_so() {
    let p = Proj::new();
    p.wf("aaa.yml", CLEAN);
    p.wf("ci.yml", CLEAN);
    let o = p.run(&["--fix", "--fix-dry-run"]);
    let text = format!("{}{}", out(&o), err(&o));
    assert!(
        text.contains("Auto-detected: .github/workflows/ci.yml"),
        "{text}"
    );
    assert!(text.contains("1 of 2"), "{text}");
}

// ---------------------------------------------------------------------------
// --diff
// ---------------------------------------------------------------------------

#[test]
fn diff_finds_the_base_branch_when_it_is_called_master() {
    let p = Proj::new();
    p.repo("master");
    p.wf("bad.yml", BAD);
    p.git(&["add", "-A"]);
    p.git(&["commit", "-q", "-m", "add bad"]);
    let o = p.run(&["--diff"]);
    assert_eq!(o.status.code(), Some(1), "{}\n{}", out(&o), err(&o));
    assert!(out(&o).contains("bad.yml"));
    assert!(!out(&o).contains("clean.yml"));
}

#[test]
fn diff_fails_loudly_when_no_base_branch_can_be_found() {
    let p = Proj::new();
    p.repo("trunk");
    let o = p.run(&["--diff"]);
    assert_eq!(o.status.code(), Some(2), "{}", out(&o));
    assert!(err(&o).contains("--diff-branch"), "{}", err(&o));
    // naming the base explicitly fixes it
    let o = p.run(&["--diff", "--diff-branch", "trunk"]);
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
}

#[test]
fn diff_fails_loudly_when_the_named_base_does_not_exist() {
    let p = Proj::new();
    p.repo("master");
    let o = p.run(&["--diff", "--diff-branch", "nope"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(err(&o).contains("nope"), "{}", err(&o));
}

#[test]
fn diff_outside_a_git_repository_is_an_error() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    let o = p.run(&["--diff"]);
    assert_eq!(o.status.code(), Some(2), "{}", out(&o));
    assert!(err(&o).to_lowercase().contains("git"), "{}", err(&o));
}

#[test]
fn diff_reads_the_pull_request_base_from_github_actions() {
    let p = Proj::new();
    p.repo("trunk");
    // what actions/checkout leaves after fetching the base of a pull request
    p.git(&["update-ref", "refs/remotes/origin/release", "trunk"]);
    p.wf("bad.yml", BAD);
    p.git(&["add", "-A"]);
    p.git(&["commit", "-q", "-m", "add bad"]);
    let o = p.run_env(&["--diff"], &[("GITHUB_BASE_REF", "release")]);
    assert_eq!(o.status.code(), Some(1), "{}\n{}", out(&o), err(&o));
}

#[test]
fn diff_reads_the_merge_request_base_from_gitlab() {
    let p = Proj::new();
    p.repo("trunk");
    p.git(&["update-ref", "refs/remotes/origin/stable", "trunk"]);
    p.wf("bad.yml", BAD);
    p.git(&["add", "-A"]);
    p.git(&["commit", "-q", "-m", "add bad"]);
    let o = p.run_env(
        &["--diff"],
        &[("CI_MERGE_REQUEST_TARGET_BRANCH_NAME", "stable")],
    );
    assert_eq!(o.status.code(), Some(1), "{}\n{}", out(&o), err(&o));
}

#[test]
fn diff_includes_uncommitted_and_untracked_workflows() {
    let p = Proj::new();
    p.repo("master");
    p.wf("bad.yml", BAD); // never added to git
    let o = p.run(&["--diff"]);
    assert_eq!(o.status.code(), Some(1), "{}\n{}", out(&o), err(&o));
}

#[test]
fn diff_ignores_a_workflow_that_was_deleted() {
    let p = Proj::new();
    p.git(&["init", "-q", "-b", "master"]);
    p.wf("old.yml", BAD);
    p.wf("clean.yml", CLEAN);
    p.git(&["add", "-A"]);
    p.git(&["commit", "-q", "-m", "base"]);
    p.git(&["checkout", "-q", "-b", "feature"]);
    fs::remove_file(p.dir.join(".github/workflows/old.yml")).unwrap();
    p.git(&["add", "-A"]);
    p.git(&["commit", "-q", "-m", "drop old"]);
    let o = p.run(&["--ci", "--diff"]);
    assert_eq!(o.status.code(), Some(0), "{}\n{}", out(&o), err(&o));
    assert_eq!(json(&o), serde_json::json!([]));
}

#[test]
fn diff_works_from_a_subfolder_of_the_repository() {
    let p = Proj::new();
    p.repo("master");
    p.wf("bad.yml", BAD);
    p.write("app/src/readme.txt", "x");
    let o = p.run_in("app/src", &["--diff"], &[]);
    assert_eq!(o.status.code(), Some(1), "{}\n{}", out(&o), err(&o));
}

// ---------------------------------------------------------------------------
// Config: found, strict about mistakes, per-rule-code
// ---------------------------------------------------------------------------

#[test]
fn a_broken_config_file_is_an_error() {
    let p = Proj::new();
    p.wf("warn.yml", WARN_ONLY);
    p.write(".pipecheckerrc.yml", "rules: [\n");
    let o = p.run(&["--all"]);
    assert_eq!(o.status.code(), Some(2), "{}", out(&o));
    assert!(err(&o).contains(".pipecheckerrc.yml"), "{}", err(&o));
}

#[test]
fn a_misspelled_config_key_is_an_error_that_names_it() {
    let p = Proj::new();
    p.wf("warn.yml", WARN_ONLY);
    p.write(".pipecheckerrc.yml", "rules:\n  timeout_validaton: false\n");
    let o = p.run(&["--all"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(err(&o).contains("timeout_validaton"), "{}", err(&o));
    // a misspelled top-level key too
    p.write(".pipecheckerrc.yml", "ignor:\n  - x\n");
    let o = p.run(&["--all"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(err(&o).contains("ignor"), "{}", err(&o));
}

#[test]
fn a_config_given_with_dash_dash_config_must_exist_and_parse() {
    let p = Proj::new();
    p.wf("warn.yml", WARN_ONLY);
    let o = p.run(&["--all", "--config", "nope.yml"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(err(&o).contains("nope.yml"), "{}", err(&o));
}

#[test]
fn a_rule_code_can_be_turned_off_in_config() {
    let p = Proj::new();
    p.wf("warn.yml", WARN_ONLY);
    p.write(".pipecheckerrc.yml", "rules:\n  PC014: off\n");
    let o = p.run(&["--all", "--strict"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert!(!out(&o).contains("PC014"));
}

#[test]
fn a_rule_code_can_be_lowered_to_info_or_raised_to_error() {
    let p = Proj::new();
    p.wf("warn.yml", WARN_ONLY);
    p.write(".pipecheckerrc.yml", "rules:\n  PC014: info\n");
    let o = p.run(&["--all", "--strict"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    // a single-file run lists info findings: still shown, just quieter
    let o = p.run(&[".github/workflows/warn.yml"]);
    assert!(
        out(&o).contains("INFO") && out(&o).contains("PC014"),
        "{}",
        out(&o)
    );

    p.write(".pipecheckerrc.yml", "rules:\n  PC014: error\n");
    assert_eq!(p.run(&["--all"]).status.code(), Some(1));
}

#[test]
fn rule_code_and_old_style_toggles_work_together() {
    let p = Proj::new();
    p.wf("warn.yml", WARN_ONLY);
    p.write(
        ".pipecheckerrc.yml",
        "rules:\n  timeout_validation: true\n  PC014: warning\n  PC007: off\n",
    );
    assert_eq!(p.run(&["--all", "--strict"]).status.code(), Some(1));
}

#[test]
fn an_unknown_rule_code_or_level_is_an_error() {
    let p = Proj::new();
    p.wf("warn.yml", WARN_ONLY);
    p.write(".pipecheckerrc.yml", "rules:\n  PC999: off\n");
    let o = p.run(&["--all"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(err(&o).contains("PC999"), "{}", err(&o));
    p.write(".pipecheckerrc.yml", "rules:\n  PC014: loud\n");
    let o = p.run(&["--all"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(err(&o).contains("loud"), "{}", err(&o));
}

#[test]
fn config_is_found_from_a_subfolder_up_to_the_git_root() {
    let p = Proj::new();
    p.git(&["init", "-q", "-b", "master"]);
    p.wf("warn.yml", WARN_ONLY);
    p.write(".pipecheckerrc.yml", "rules:\n  PC014: off\n");
    fs::create_dir_all(p.dir.join("services/api")).unwrap();
    let o = p.run_in(
        "services/api",
        &["--strict", "../../.github/workflows/warn.yml"],
        &[],
    );
    assert_eq!(o.status.code(), Some(0), "{}\n{}", out(&o), err(&o));
}

#[test]
fn config_search_does_not_climb_above_the_git_root() {
    let p = Proj::new();
    p.write(".pipecheckerrc.yml", "rules:\n  PC014: off\n"); // outside the repo below
    fs::create_dir_all(p.dir.join("repo")).unwrap();
    p.git_in("repo", &["init", "-q", "-b", "master"]);
    p.write("repo/.github/workflows/warn.yml", WARN_ONLY);
    let o = p.run_in("repo", &["--strict", ".github/workflows/warn.yml"], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
}

#[test]
fn the_example_config_shipped_in_the_repo_loads_cleanly() {
    let p = Proj::new();
    p.wf("clean.yml", CLEAN);
    p.write(
        ".pipecheckerrc.yml",
        include_str!("../.pipecheckerrc.example.yml"),
    );
    let o = p.run(&["--all"]);
    assert_eq!(o.status.code(), Some(0), "{}\n{}", out(&o), err(&o));
}

#[test]
fn ignore_patterns_match_the_paths_the_tool_prints() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    p.wf("clean.yml", CLEAN);
    for pattern in [
        ".github/workflows/bad.yml",
        ".github/workflows/*bad*",
        "bad.yml",
        "*.github/workflows/b*",
    ] {
        p.write(
            ".pipecheckerrc.yml",
            &format!("ignore:\n  - \"{pattern}\"\n"),
        );
        let o = p.run(&["--all"]);
        assert_eq!(o.status.code(), Some(0), "pattern {pattern}: {}", out(&o));
    }
}

#[test]
fn dash_dash_config_is_used_for_ignore_as_well_as_rules() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    p.write("other.yml", "ignore:\n  - bad.yml\n");
    let o = p.run(&["--all", "--config", "other.yml"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
}

// ---------------------------------------------------------------------------
// Inline suppression
// ---------------------------------------------------------------------------

fn warn_with(header: &str, job_line_suffix: &str) -> String {
    WARN_ONLY.replace(
        "jobs:\n  build:",
        &format!("{header}jobs:\n  build:{job_line_suffix}"),
    )
}

#[test]
fn a_comment_above_the_job_silences_that_rule_for_that_job() {
    let p = Proj::new();
    let wf = WARN_ONLY.replace("  build:\n", "  # pipechecker: ignore PC014\n  build:\n");
    p.wf("warn.yml", &wf);
    let o = p.run(&["--strict", ".github/workflows/warn.yml"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert!(!out(&o).contains("PC014"));
}

#[test]
fn a_comment_on_the_job_line_silences_that_rule_too() {
    let p = Proj::new();
    p.wf("warn.yml", &warn_with("", "  # pipechecker: ignore PC014"));
    let o = p.run(&["--strict", ".github/workflows/warn.yml"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
}

#[test]
fn a_comment_for_another_code_silences_nothing() {
    let p = Proj::new();
    p.wf("warn.yml", &warn_with("", "  # pipechecker: ignore PC011"));
    let o = p.run(&["--strict", ".github/workflows/warn.yml"]);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
}

#[test]
fn several_codes_can_share_one_comment() {
    let p = Proj::new();
    p.wf(
        "warn.yml",
        &warn_with("", "  # pipechecker: ignore PC011, PC014"),
    );
    assert_eq!(
        p.run(&["--strict", ".github/workflows/warn.yml"])
            .status
            .code(),
        Some(0)
    );
}

#[test]
fn ignore_file_silences_a_rule_everywhere_in_the_file() {
    let p = Proj::new();
    let wf = format!("# pipechecker: ignore-file PC014\n{WARN_ONLY}");
    p.wf("warn.yml", &wf);
    assert_eq!(
        p.run(&["--strict", ".github/workflows/warn.yml"])
            .status
            .code(),
        Some(0)
    );
}

#[test]
fn a_suppression_in_one_job_does_not_hide_the_same_rule_in_another_job() {
    let p = Proj::new();
    let wf = WARN_ONLY.replace("  build:\n", "  # pipechecker: ignore PC014\n  build:\n")
        + "  second:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n";
    p.wf("warn.yml", &wf);
    let o = p.run(&["--format", "json", ".github/workflows/warn.yml"]);
    let v = json(&o);
    let jobs: Vec<&str> = v["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["rule_code"] == "PC014")
        .map(|i| i["location"]["job"].as_str().unwrap())
        .collect();
    assert_eq!(jobs, ["second"]);
}

#[test]
fn a_job_comment_covers_a_finding_deep_inside_the_job() {
    // PC008 is reported against a step far from the job's first line
    let p = Proj::new();
    let wf = r#"name: deep
on: [push]
permissions:
  contents: read
concurrency:
  group: deep
  cancel-in-progress: true
jobs:
  # pipechecker: ignore PC008
  build:
    runs-on: ubuntu-latest
    timeout-minutes: 5
    steps:
      - uses: actions/checkout@v7
      - run: echo one
      - run: echo two
      - run: echo ${{ env.NEVER_SET }}
"#;
    p.wf("deep.yml", wf);
    let o = p.run(&["--strict", ".github/workflows/deep.yml"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    p.wf(
        "deep.yml",
        &wf.replace("  # pipechecker: ignore PC008\n", ""),
    );
    assert_eq!(
        p.run(&["--strict", ".github/workflows/deep.yml"])
            .status
            .code(),
        Some(1)
    );
}

// ---------------------------------------------------------------------------
// Baseline: adopt on an existing project
// ---------------------------------------------------------------------------

#[test]
fn a_baseline_lets_an_existing_project_fail_only_on_new_findings() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    p.wf("warn.yml", WARN_ONLY);
    assert_eq!(p.run(&["--all", "--strict"]).status.code(), Some(1));

    let o = p.run(&["--all", "--write-baseline", "base.json"]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "writing a baseline is not a failure: {}",
        err(&o)
    );
    assert!(p.dir.join("base.json").exists());

    let o = p.run(&["--all", "--strict", "--baseline", "base.json"]);
    assert_eq!(o.status.code(), Some(0), "{}\n{}", out(&o), err(&o));
    assert!(out(&o).contains("baseline") || err(&o).contains("baseline"));

    // a new problem in a new file fails again, and only the new one is listed
    p.wf("new.yml", &BAD.replace("ghost", "phantom"));
    let o = p.run(&["--all", "--strict", "--baseline", "base.json"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(out(&o).contains("phantom"), "{}", out(&o));
    assert!(!out(&o).contains("ghost"), "{}", out(&o));
}

#[test]
fn a_failed_scan_leaves_the_existing_baseline_unchanged() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    p.wf("warn.yml", WARN_ONLY);
    let args = ["--all", "--write-baseline", "base.json"];
    let o = p.run(&args);
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    let baseline = p.dir.join("base.json");
    let original = fs::read_to_string(&baseline).unwrap();
    assert!(original.contains("ghost"), "{original}");

    p.wf("bad.yml", "name: bad\non: [push\n");
    let o = p.run(&args);
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert!(err(&o).contains("Error auditing"), "{}", err(&o));
    assert_eq!(fs::read_to_string(baseline).unwrap(), original);
}

#[test]
fn a_baseline_survives_edits_that_move_lines() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    p.run(&["--all", "--write-baseline", "base.json"]);
    p.wf("bad.yml", &format!("# a new comment\n# another\n{BAD}"));
    let o = p.run(&["--all", "--baseline", "base.json"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
}

#[test]
fn a_second_identical_finding_is_not_hidden_by_a_baseline_of_one() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    p.run(&["--all", "--write-baseline", "base.json"]);
    let two = BAD.to_string()
        + "  second:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    needs: [ghost]\n    steps:\n      - run: echo hi\n";
    p.wf("bad.yml", &two);
    let o = p.run(&["--all", "--baseline", "base.json"]);
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
}

#[test]
fn a_missing_or_broken_baseline_file_is_an_error() {
    let p = Proj::new();
    p.wf("clean.yml", CLEAN);
    assert_eq!(
        p.run(&["--all", "--baseline", "nope.json"]).status.code(),
        Some(2)
    );
    p.write("base.json", "not json");
    assert_eq!(
        p.run(&["--all", "--baseline", "base.json"]).status.code(),
        Some(2)
    );
}

#[test]
fn baseline_in_json_output_marks_how_many_were_hidden() {
    let p = Proj::new();
    p.wf("bad.yml", BAD);
    p.run(&["--all", "--write-baseline", "base.json"]);
    let o = p.run(&["--all", "--format", "json", "--baseline", "base.json"]);
    assert_eq!(o.status.code(), Some(0));
    let v = json(&o);
    assert_eq!(v[0]["issues"], serde_json::json!([]));
    assert_eq!(v[0]["baselined"], 1);
}

// ---------------------------------------------------------------------------
// Findings that were wrong
// ---------------------------------------------------------------------------

fn env_wf(steps: &str) -> String {
    format!(
        "name: env\non: [push]\npermissions:\n  contents: read\nconcurrency:\n  group: env\n  cancel-in-progress: true\njobs:\n  build:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    steps:\n{steps}"
    )
}

fn pc008_names(p: &Proj) -> Vec<String> {
    let o = p.run(&["--format", "json", ".github/workflows/env.yml"]);
    json(&o)["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["rule_code"] == "PC008")
        .map(|i| i["message"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_variable_the_workflow_writes_to_github_env_is_not_undeclared() {
    for write in [
        "echo \"VERSION=1.2.3\" >> $GITHUB_ENV",
        "echo \"VERSION=1.2.3\" >> \"$GITHUB_ENV\"",
        "echo VERSION=1.2.3 >> ${GITHUB_ENV}",
        "echo 'VERSION=1.2.3' >> $GITHUB_ENV",
        "printf 'VERSION=%s\\n' 1.2.3 >> $GITHUB_ENV",
    ] {
        let p = Proj::new();
        p.wf(
            "env.yml",
            &env_wf(&format!(
                "      - run: {write}\n      - run: echo ${{{{ env.VERSION }}}}\n"
            )),
        );
        assert_eq!(pc008_names(&p), Vec::<String>::new(), "after: {write}");
    }
}

#[test]
fn a_multiline_value_written_to_github_env_counts_too() {
    let p = Proj::new();
    p.wf(
        "env.yml",
        &env_wf(
            "      - run: |\n          echo \"NOTES<<EOF\" >> $GITHUB_ENV\n          echo hello >> $GITHUB_ENV\n          echo \"EOF\" >> $GITHUB_ENV\n      - run: echo ${{ env.NOTES }}\n",
        ),
    );
    assert_eq!(pc008_names(&p), Vec::<String>::new());
}

#[test]
fn a_truly_undeclared_variable_is_still_reported() {
    let p = Proj::new();
    p.wf(
        "env.yml",
        &env_wf(
            "      - run: echo \"VERSION=1\" >> $GITHUB_ENV\n      - run: echo ${{ env.VERSION }} ${{ env.TYPO_VAR }}\n",
        ),
    );
    let found = pc008_names(&p);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("TYPO_VAR"));
}

#[test]
fn a_variable_used_before_it_is_written_is_still_reported() {
    let p = Proj::new();
    p.wf(
        "env.yml",
        &env_wf("      - run: echo ${{ env.LATE }}\n      - run: echo \"LATE=1\" >> $GITHUB_ENV\n"),
    );
    assert_eq!(pc008_names(&p).len(), 1);
}

#[test]
fn a_variable_written_in_another_job_is_not_visible_here() {
    let p = Proj::new();
    let wf = env_wf("      - run: echo ${{ env.OTHER }}\n")
        + "  first:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    steps:\n      - run: echo \"OTHER=1\" >> $GITHUB_ENV\n";
    p.wf("env.yml", &wf);
    assert_eq!(pc008_names(&p).len(), 1);
}

#[test]
fn when_the_names_written_cannot_be_read_the_job_is_not_blamed() {
    // `cat file >> $GITHUB_ENV` writes names we cannot see: say nothing rather than guess
    let p = Proj::new();
    p.wf(
        "env.yml",
        &env_wf(
            "      - run: cat vars.txt >> $GITHUB_ENV\n      - run: echo ${{ env.FROM_FILE }}\n",
        ),
    );
    assert_eq!(pc008_names(&p), Vec::<String>::new());
}

#[test]
fn a_minimal_gitlab_pipeline_is_audited_directly_and_with_all() {
    let p = Proj::new();
    p.write(".gitlab-ci.yml", "build:\n  script:\n    - echo hello\n");

    let direct = p.run(&["--format", "json", ".gitlab-ci.yml"]);
    let all = p.run(&["--format", "json", "--all"]);
    assert_eq!(direct.status.code(), Some(0), "{}", err(&direct));
    assert_eq!(all.status.code(), Some(0), "{}", err(&all));

    let direct = json(&direct);
    assert_eq!(direct["provider"], "GitLabCI");
    assert_eq!(direct["file"], ".gitlab-ci.yml");
    assert!(direct["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|issue| issue["rule_code"] == "PC011"));
    assert_eq!(json(&all), serde_json::json!([direct]));
}

#[test]
fn gitlab_human_readable_job_timeouts_count_as_a_timeout() {
    for timeout in [
        "15 minutes",
        "1h 30m",
        "1 hour 30 minutes",
        "3600 seconds",
        "2 hours",
    ] {
        let p = Proj::new();
        p.write(
            ".gitlab-ci.yml",
            &format!(
                "stages: [test]\ntest:\n  stage: test\n  timeout: {timeout}\n  script:\n    - echo hi\n"
            ),
        );
        let o = p.run(&["--format", "json", ".gitlab-ci.yml"]);
        let v = json(&o);
        let missing: Vec<_> = v["issues"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["rule_code"] == "PC011")
            .collect();
        assert!(missing.is_empty(), "timeout: {timeout} -> {missing:?}");
    }
}

#[test]
fn gitlab_job_without_a_timeout_is_still_reported() {
    let p = Proj::new();
    p.write(
        ".gitlab-ci.yml",
        "stages: [test]\ntest:\n  stage: test\n  script:\n    - echo hi\n",
    );
    let v = json(&p.run(&["--format", "json", ".gitlab-ci.yml"]));
    assert!(v["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|i| i["rule_code"] == "PC011"));
}

// ---------------------------------------------------------------------------
// Defaults: PC011 is advice (Info), PC007 is off until asked for
// ---------------------------------------------------------------------------

#[test]
fn a_missing_timeout_is_info_so_it_never_fails_a_run() {
    let p = Proj::new();
    let no_timeout = CLEAN.replace("    timeout-minutes: 10\n", "");
    p.wf("ci.yml", &no_timeout);
    let v = json(&p.run(&["--format", "json", ".github/workflows/ci.yml"]));
    let found: Vec<_> = v["issues"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["rule_code"] == "PC011")
        .collect();
    assert_eq!(found.len(), 1, "{v}");
    assert_eq!(found[0]["severity"], "Info");
    for flags in [vec!["--strict"], vec!["--ci"]] {
        let mut args = flags.clone();
        args.push("--all");
        assert_eq!(p.run(&args).status.code(), Some(0), "{flags:?}");
    }
}

#[test]
fn a_project_can_make_a_missing_timeout_count_again() {
    let p = Proj::new();
    p.wf("ci.yml", &CLEAN.replace("    timeout-minutes: 10\n", ""));
    p.write(".pipecheckerrc.yml", "rules:\n  PC011: warning\n");
    assert_eq!(p.run(&["--strict", "--all"]).status.code(), Some(1));
}

#[test]
fn circleci_has_no_job_timeout_so_none_is_asked_for() {
    let p = Proj::new();
    p.write(
        ".circleci/config.yml",
        "version: 2.1\njobs:\n  build:\n    docker:\n      - image: cimg/base:2024.01\n    steps:\n      - checkout\n      - run: echo hi\nworkflows:\n  main:\n    jobs:\n      - build\n",
    );
    let v = json(&p.run(&["--format", "json", ".circleci/config.yml"]));
    let text = v.to_string();
    assert!(!text.contains("PC011"), "{text}");
    assert!(!text.contains("max_time"), "{text}");
}

#[test]
fn using_a_secret_is_not_reported_unless_asked_for() {
    let p = Proj::new();
    p.wf("ci.yml", INFO_ONLY);
    let seen = |p: &Proj| {
        json(&p.run(&["--format", "json", ".github/workflows/ci.yml"]))["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["rule_code"] == "PC007")
    };
    assert!(!seen(&p), "PC007 should be off by default");
    p.write(".pipecheckerrc.yml", "rules:\n  PC007: info\n");
    assert!(seen(&p), "`PC007: info` should turn it on");
}

#[test]
fn a_checkout_that_keeps_its_token_is_not_reported_unless_asked_for() {
    // CLEAN checks out without `persist-credentials: false` and pushes nothing.
    let p = Proj::new();
    p.wf("ci.yml", CLEAN);
    let seen = |p: &Proj| {
        json(&p.run(&["--format", "json", ".github/workflows/ci.yml"]))["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["rule_code"] == "PC030")
    };
    assert!(!seen(&p), "PC030 should be off by default");
    assert_eq!(p.run(&["--strict", "--all"]).status.code(), Some(0));
    p.write(".pipecheckerrc.yml", "rules:\n  PC030: info\n");
    assert!(seen(&p), "`PC030: info` should turn it on");
    // Info never fails a run, even with --strict.
    assert_eq!(p.run(&["--strict", "--all"]).status.code(), Some(0));
    p.wf(
        "ci.yml",
        &CLEAN.replace(
            "      - uses: actions/checkout@v7\n",
            "      - uses: actions/checkout@v7\n        with:\n          persist-credentials: false\n",
        ),
    );
    assert!(!seen(&p), "setting it to false clears the finding");
}

#[test]
fn an_action_that_follows_a_branch_is_pointed_out_but_never_fails_a_strict_run() {
    // CLEAN, plus one step on a moving branch. PC031 is Info: a team on `pipecheck@main` with `strict: "true"`
    // must not turn red the day the rule ships.
    let p = Proj::new();
    p.wf(
        "ci.yml",
        &CLEAN.replace(
            "      - run: echo hi\n",
            "      - uses: owner/tool@main\n      - run: echo hi\n",
        ),
    );
    let o = p.run(&["--strict", ".github/workflows/ci.yml"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert!(out(&o).contains("PC031"), "{}", out(&o));
    assert_eq!(p.run(&["--strict", "--all"]).status.code(), Some(0));
}

// ---------------------------------------------------------------------------
// Housekeeping that protects users
// ---------------------------------------------------------------------------

#[test]
fn every_finding_carries_a_rule_code() {
    // codes are what config, suppression, baselines and SARIF key on
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut checked = 0;
    let mut stack = vec![root];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("yml" | "yaml")
            ) {
                let o = Command::new(BIN)
                    .args(["--format", "json"])
                    .arg(&path)
                    .current_dir(std::env::temp_dir())
                    .output()
                    .unwrap();
                let Ok(v) = serde_json::from_slice::<serde_json::Value>(&o.stdout) else {
                    continue;
                };
                for issue in v["issues"].as_array().unwrap() {
                    assert!(
                        issue["rule_code"].is_string(),
                        "{} has a finding with no rule code: {}",
                        path.display(),
                        issue["message"]
                    );
                    checked += 1;
                }
            }
        }
    }
    assert!(checked > 20, "only {checked} findings checked");
}

#[test]
fn every_file_in_templates_is_used_by_the_binary() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let main_rs = fs::read_to_string(root.join("src/main.rs")).unwrap();
    for entry in fs::read_dir(root.join("templates")).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            main_rs.contains(&format!("templates/{name}")),
            "templates/{name} is not used anywhere"
        );
    }
}

#[test]
fn the_gitlab_starter_template_audits_clean() {
    // it used to trip a false PC011: the parser did not understand `timeout: 15 minutes`
    let p = Proj::new();
    assert!(p
        .run(&["--init", "--template", "gitlab-node"])
        .status
        .success());
    let o = p.run(&["--strict", ".gitlab-ci.yml"]);
    assert_eq!(o.status.code(), Some(0), "{}", out(&o));
    assert!(out(&o).contains("0 errors, 0 warnings"), "{}", out(&o));
}

#[test]
fn a_repeated_format_flag_takes_the_last_one() {
    // the Action adds `--format github`, and a caller's own `args: --format sarif` must not clash with it
    let p = Proj::new();
    p.wf("warn.yml", WARN_ONLY);
    let o = p.run(&[
        "--format",
        "github",
        "--format",
        "json",
        ".github/workflows/warn.yml",
    ]);
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert!(json(&o).is_object());
}

#[test]
fn the_action_keeps_a_format_the_caller_chose() {
    let action = fs::read_to_string(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".github/actions/pipecheck/action.yml"),
    )
    .unwrap();
    assert!(
        action.contains("*\" --format\"*"),
        "the default format must be skipped when args has one"
    );
}

#[test]
fn a_run_history_for_a_workflow_still_applies_to_diff_mode() {
    // --diff passes absolute paths: the history is looked up by file name
    let p = Proj::new();
    p.repo("master");
    p.wf(
        "slow.yml",
        &WARN_ONLY.replace(
            "    runs-on: ubuntu-latest",
            "    runs-on: ubuntu-latest\n    timeout-minutes: 120",
        ),
    );
    // PC025 needs at least 20 runs to say anything
    let runs: Vec<String> = (0..25)
        .map(|i| {
            format!(
                r#"{{"conclusion":"success","event":"push","attempt":1,"duration_seconds":{}}}"#,
                120 + i
            )
        })
        .collect();
    p.write(
        "runs.json",
        &format!(r#"{{"slow.yml":[{}]}}"#, runs.join(",")),
    );
    let o = p.run(&["--diff", "--run-history", "runs.json", "--format", "json"]);
    assert!(out(&o).contains("PC025"), "{}\n{}", out(&o), err(&o));
}

#[test]
fn the_installed_pre_commit_hook_runs_a_strict_check() {
    let p = Proj::new();
    p.git(&["init", "-q", "-b", "master"]);
    let o = p.run(&["--install-hook"]);
    assert!(o.status.success(), "{}", err(&o));
    let hook = fs::read_to_string(p.dir.join(".git/hooks/pre-commit")).unwrap();
    assert!(hook.contains("pipechecker"), "{hook}");
    assert!(hook.contains("--strict"), "{hook}");
}

#[test]
fn fix_preview_and_fix_print_changed_lines_only() {
    let p = Proj::new();
    p.wf(
        "ci.yml",
        "name: CI\non: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    env:\n      DB_PASSWORD: value-that-must-not-print\n    steps:\n      - uses: actions/checkout\n      - run: echo done\n",
    );
    for args in [&["--fix", "--fix-dry-run"][..], &["--fix"][..]] {
        let o = p.run(args);
        let text = format!("{}{}", out(&o), err(&o));
        assert!(!text.contains("value-that-must-not-print"), "{text}");
        assert!(!text.contains("DB_PASSWORD"), "{text}");
        assert!(!text.contains("echo done"), "{text}");
        assert!(text.contains("line 9: - uses: actions/checkout@"), "{text}");
    }
}

#[test]
fn fix_that_changes_nothing_still_lists_the_warnings_and_does_not_say_all_is_pinned() {
    let p = Proj::new();
    let text = "name: CI\non: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    env:\n      DB_PASSWORD: value-that-must-not-print\n    steps:\n      - uses: unknown-org/unknown-action\n      - uses: dtolnay/rust-toolchain\n      - run: echo done\n";
    p.wf("ci.yml", text);
    for args in [&["--fix", "--fix-dry-run"][..], &["--fix"][..]] {
        let o = p.run(args);
        let shown = format!("{}{}", out(&o), err(&o));
        assert!(o.status.success(), "{shown}");
        for action in ["unknown-org/unknown-action", "dtolnay/rust-toolchain"] {
            assert!(
                shown.contains(&format!(
                    "  \u{26a0}\u{fe0f}  Unknown action (no auto-fix available): {action}"
                )),
                "{shown}"
            );
        }
        assert!(shown.contains("Nothing to fix automatically"), "{shown}");
        assert!(!shown.contains("already pinned"), "{shown}");
        assert!(!shown.contains("value-that-must-not-print"), "{shown}");
        assert!(!shown.contains("echo done"), "{shown}");
    }
    let on_disk = fs::read_to_string(p.dir.join(".github/workflows/ci.yml")).unwrap();
    assert_eq!(on_disk, text, "a fix that changes nothing wrote the file");
}

#[test]
fn fix_that_changes_nothing_and_has_no_warnings_says_all_is_pinned() {
    let p = Proj::new();
    p.wf("ci.yml", CLEAN);
    let o = p.run(&["--fix"]);
    let shown = format!("{}{}", out(&o), err(&o));
    assert!(shown.contains("All actions are already pinned"), "{shown}");
    assert!(!shown.contains("Nothing to fix automatically"), "{shown}");
}

#[test]
fn fix_preview_lists_warnings_and_never_prints_a_file_line_that_looks_like_one() {
    let p = Proj::new();
    p.wf(
        "ci.yml",
        "name: CI\non: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    env:\n      DB_PASSWORD: value-that-must-not-print\n    steps:\n      - uses: unknown-org/unknown-action\n      - uses: actions/checkout\n      - run: |\n          ⚠️ deploy value-that-must-not-print\n",
    );
    let o = p.run(&["--fix", "--fix-dry-run"]);
    let text = format!("{}{}", out(&o), err(&o));
    assert!(
        text.contains("Unknown action (no auto-fix available): unknown-org/unknown-action"),
        "{text}"
    );
    assert!(
        text.contains("line 10: - uses: actions/checkout@"),
        "{text}"
    );
    assert!(!text.contains("value-that-must-not-print"), "{text}");
}

// ---------------------------------------------------------------------------
// Info notes that a report leaves out say how many there are
// ---------------------------------------------------------------------------

/// CLEAN without its timeout: one Info finding (PC011) and nothing else.
fn one_note() -> String {
    let wf = CLEAN.replace("    timeout-minutes: 10\n", "");
    assert_ne!(wf, CLEAN, "CLEAN has no timeout to take out");
    wf
}

/// Two jobs without a timeout: two Info findings (PC011) and nothing else.
fn two_notes() -> String {
    format!(
        "{}  second:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n",
        one_note()
    )
}

const NOTE_ONE: &str = "1 info note not shown. Add --verbose to see them.";
const NOTE_THREE: &str = "3 info notes not shown. Add --verbose to see them.";

/// A folder of two workflows holding one and two Info findings, and a clean one.
fn folder_with_notes() -> Proj {
    let p = Proj::new();
    p.wf("one.yml", &one_note());
    p.wf("two.yml", &two_notes());
    p.wf("clean.yml", CLEAN);
    p
}

#[test]
fn a_folder_report_says_how_many_info_notes_it_leaves_out_right_after_the_total() {
    let p = folder_with_notes();
    for args in [&["--all"][..], &[".github/workflows"][..]] {
        let o = p.run(args);
        assert_eq!(o.status.code(), Some(0), "{}", err(&o));
        let text = out(&o);
        let lines: Vec<&str> = text.lines().collect();
        let total = lines
            .iter()
            .position(|l| l.starts_with("Total: 0 errors, 0 warnings across 3 files"))
            .unwrap_or_else(|| panic!("no total line:\n{text}"));
        assert_eq!(
            lines[total + 1],
            format!("\u{2139}\u{fe0f}  {NOTE_THREE}"),
            "{text}"
        );
        assert!(
            lines[total + 2].starts_with("\u{23f1}\u{fe0f}  Checked in"),
            "{text}"
        );
        assert_eq!(text.matches("not shown").count(), 1, "{text}");
        assert!(
            !text.contains("[PC011]"),
            "the notes themselves stay hidden:\n{text}"
        );
        // the per-file line is as it was
        assert!(text.contains("\u{2705} No issues found"), "{text}");
    }
}

#[test]
fn one_hidden_info_note_is_written_in_the_singular() {
    let p = Proj::new();
    p.wf("one.yml", &one_note());
    p.wf("clean.yml", CLEAN);
    let text = out(&p.run(&["--all"]));
    assert!(
        text.contains(&format!("\u{2139}\u{fe0f}  {NOTE_ONE}\n")),
        "{text}"
    );
    assert!(!text.contains("info notes"), "{text}");
}

#[test]
fn the_info_note_line_is_absent_with_verbose_quiet_or_nothing_hidden() {
    let p = folder_with_notes();
    let verbose = out(&p.run(&["--all", "--verbose"]));
    assert!(!verbose.contains("not shown"), "{verbose}");
    assert_eq!(verbose.matches("[PC011]").count(), 3, "{verbose}");
    let quiet = out(&p.run(&["--all", "--quiet"]));
    assert!(!quiet.contains("not shown"), "{quiet}");

    let clean = Proj::new();
    clean.wf("a.yml", CLEAN);
    clean.wf("b.yml", CLEAN);
    let text = out(&clean.run(&["--all"]));
    assert!(
        text.contains("Total: 0 errors, 0 warnings across 2 files"),
        "{text}"
    );
    assert!(!text.contains("not shown"), "{text}");
}

#[test]
fn a_single_file_report_already_shows_its_info_notes_and_adds_no_line() {
    let p = Proj::new();
    p.wf("one.yml", &one_note());
    let o = p.run(&[".github/workflows/one.yml"]);
    let text = out(&o);
    assert!(text.contains("[PC011]"), "{text}");
    assert!(!text.contains("not shown"), "{text}");
    assert!(!err(&o).contains("not shown"), "{}", err(&o));
}

#[test]
fn the_github_format_says_so_on_stderr_after_its_summary_line_and_stdout_stays_annotations() {
    let p = folder_with_notes();
    let o = p.run(&["--all", "--format", "github"]);
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert_eq!(out(&o), "", "nothing to annotate, nothing on stdout");
    let stderr = err(&o);
    let lines: Vec<&str> = stderr.lines().collect();
    let summary = lines
        .iter()
        .position(|l| *l == "pipechecker: 0 errors, 0 warnings across 3 files")
        .unwrap_or_else(|| panic!("no summary line:\n{stderr}"));
    assert_eq!(
        lines[summary + 1],
        format!("pipechecker: {NOTE_THREE}"),
        "{stderr}"
    );
    assert_eq!(lines.len(), summary + 2, "nothing after it:\n{stderr}");
    assert!(!stderr.contains("::notice"), "{stderr}");

    // one file in the github format hides Info too, so it gets the line too
    let one = p.run(&["--format", "github", ".github/workflows/one.yml"]);
    assert_eq!(out(&one), "");
    assert!(
        err(&one).ends_with(&format!(
            "pipechecker: 0 errors, 0 warnings across 1 files\npipechecker: {NOTE_ONE}\n"
        )),
        "{}",
        err(&one)
    );

    // with --verbose the notes are annotations, with --quiet nothing is said
    let verbose = p.run(&["--all", "--format", "github", "--verbose"]);
    assert_eq!(
        out(&verbose).matches("::notice ").count(),
        3,
        "{}",
        out(&verbose)
    );
    assert!(!err(&verbose).contains("not shown"), "{}", err(&verbose));
    let quiet = p.run(&["--all", "--format", "github", "--quiet"]);
    assert_eq!(out(&quiet), "");
    assert!(!err(&quiet).contains("not shown"), "{}", err(&quiet));
}

#[test]
fn json_and_sarif_never_mention_the_hidden_notes() {
    let p = folder_with_notes();
    for format in ["json", "sarif"] {
        let o = p.run(&["--all", "--format", format]);
        // the whole of stdout is one document, and the notes are in it (JSON and SARIF always carry Info)
        let doc = json(&o);
        let notes = if format == "json" {
            out(&o).matches("PC011").count()
        } else {
            // the rule list names PC011 too, so count the results
            let results = doc["runs"][0]["results"].as_array().unwrap();
            results.iter().filter(|r| r["ruleId"] == "PC011").count()
        };
        assert_eq!(notes, 3, "{format}");
        assert!(!out(&o).contains("not shown"), "{format}");
        assert!(!err(&o).contains("not shown"), "{format}: {}", err(&o));
    }
}

/// A report that could not be written is not a report, and must not look like a panic either.
#[cfg(unix)]
#[test]
fn a_report_nobody_reads_is_an_error_and_not_a_panic() {
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    let p = folder_with_notes();
    let nothing = Proj::new();
    nothing.repo("master");
    for (project, args) in [
        (&p, vec!["--all", "--format", "sarif"]),
        (&p, vec!["--all", "--format", "json"]),
        (&p, vec!["--all", "--format", "github", "--verbose"]),
        (&p, vec!["--all"]),
        (&p, vec![".github/workflows/one.yml"]),
        (&nothing, vec!["--diff", "--format", "sarif"]),
    ] {
        let (ours, theirs) = UnixStream::pair().unwrap();
        drop(ours);
        let o = Command::new(BIN)
            .args(&args)
            .current_dir(&project.dir)
            // on a pull request CI sets these, and --diff would stop before it writes a report
            .env_remove("GITHUB_BASE_REF")
            .env_remove("CI_MERGE_REQUEST_TARGET_BRANCH_NAME")
            .stdout(OwnedFd::from(theirs))
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
            .wait_with_output()
            .unwrap();
        let stderr = err(&o);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {stderr}");
        assert!(
            stderr.contains("pipechecker: cannot write the report: "),
            "{args:?}: {stderr}"
        );
        assert!(!stderr.contains("panicked"), "{args:?}: {stderr}");
    }
}

// ---------------------------------------------------------------------------
// A scan that could not check every file
// ---------------------------------------------------------------------------

const BROKEN: &str = "jobs: [";

/// One clean file and one that is not YAML.
fn half_broken() -> Proj {
    let p = Proj::new();
    p.wf("broken.yml", BROKEN);
    p.wf("clean.yml", CLEAN);
    p
}

/// The part of a `json-v2` document that says what was checked.
fn counts(doc: &serde_json::Value) -> serde_json::Value {
    let mut counts = doc.clone();
    let map = counts.as_object_mut().unwrap();
    for key in ["schema", "tool", "errors", "files"] {
        map.remove(key).expect(key);
    }
    counts
}

#[test]
fn a_broken_file_makes_json_v2_partial() {
    let p = half_broken();
    let o = p.run(&["--all", "--format", "json-v2"]);
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    let doc = json(&o);
    assert_eq!(doc["schema"], 2);
    assert_eq!(doc["tool"], env!("CARGO_PKG_VERSION"));
    let expected = serde_json::json!({
        "status": "partial", "policyResult": "unknown",
        "discovered": 2, "ignored": 0, "selected": 2, "audited": 1, "failed": 1,
        "findings": 0, "reason": null,
    });
    assert_eq!(counts(&doc), expected);
    assert_eq!(doc["errors"][0]["path"], ".github/workflows/broken.yml");
    assert_eq!(doc["errors"][0]["kind"], "invalid_yaml");
    let message = doc["errors"][0]["message"].as_str().unwrap();
    assert!(message.contains("YAML parsing error"), "{message}");
    assert_eq!(doc["errors"].as_array().unwrap().len(), 1);
    // the files are the objects of `--format json`
    assert_eq!(doc["files"], json(&p.run(&["--all", "--format", "json"])));
}

#[test]
fn json_v2_says_how_the_check_ended() {
    let p = Proj::new();
    p.wf("a.yml", WARN_ONLY);
    let result = |args: &[&str]| {
        let o = p.run(args);
        let doc = json(&o);
        assert_eq!(doc["status"], "complete");
        (
            o.status.code(),
            doc["policyResult"].as_str().unwrap().to_string(),
        )
    };
    let args = ["--all", "--format", "json-v2"];
    assert_eq!(result(&args), (Some(0), "pass".into()));
    let strict = ["--all", "--format", "json-v2", "--strict"];
    assert_eq!(result(&strict), (Some(1), "fail".into()));
    p.wf("bad.yml", BAD);
    assert_eq!(result(&args), (Some(1), "fail".into()));
    // a finding that fails the run is known even when another file could not be read
    p.wf("broken.yml", BROKEN);
    let doc = json(&p.run(&args));
    assert_eq!(doc["status"], "partial");
    assert_eq!(doc["policyResult"], "fail");
    // one file gives the same kind of document
    let one = json(&p.run(&[".github/workflows/bad.yml", "--format", "json-v2"]));
    assert_eq!(one["files"].as_array().unwrap().len(), 1);
    assert_eq!(one["findings"], 1);
}

#[test]
fn json_v1_is_unchanged_by_a_broken_file() {
    let p = half_broken();
    let o = p.run(&["--all", "--format", "json"]);
    assert_eq!(o.status.code(), Some(1));
    let doc = json(&o);
    assert_eq!(doc.as_array().unwrap().len(), 1);
    assert_eq!(doc[0]["file"], ".github/workflows/clean.yml");
    assert!(err(&o).contains("Error auditing .github/workflows/broken.yml: "));
}

#[test]
fn an_empty_diff_gives_a_reason() {
    let p = Proj::new();
    p.repo("master");
    let o = p.run(&["--diff", "--format", "json-v2"]);
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    let expected = serde_json::json!({
        "status": "complete", "policyResult": "pass",
        "discovered": 0, "ignored": 0, "selected": 0, "audited": 0, "failed": 0,
        "findings": 0, "reason": "No workflow files changed since master",
    });
    assert_eq!(counts(&json(&o)), expected);
}

#[test]
fn selected_equals_audited_plus_failed() {
    let p = half_broken();
    p.wf("old.yml", BAD);
    p.write(".pipecheckerrc.yml", "ignore:\n  - old.yml\n");
    let doc = json(&p.run(&["--all", "--format", "json-v2"]));
    assert_eq!(doc["discovered"], 3);
    assert_eq!(doc["ignored"], 1);
    assert_eq!(doc["selected"], 2);
    assert_eq!(doc["audited"], 1);
    assert_eq!(doc["failed"], 1);
    p.write(".pipecheckerrc.yml", "ignore:\n  - \"*.yml\"\n");
    let o = p.run(&["--all", "--format", "json-v2"]);
    assert_eq!(o.status.code(), Some(0));
    let doc = json(&o);
    assert_eq!(doc["ignored"], 3);
    assert_eq!(doc["selected"], 0);
    assert_eq!(doc["status"], "complete");
    assert_eq!(
        doc["reason"],
        "Every workflow file is ignored by the settings"
    );
}

#[test]
fn a_single_broken_file_gives_a_json_v2_document() {
    let p = half_broken();
    let file = ".github/workflows/broken.yml";
    let o = p.run(&[file, "--format", "json-v2"]);
    assert_eq!(o.status.code(), Some(1));
    let doc = json(&o);
    assert_eq!(doc["status"], "failed");
    assert_eq!(doc["policyResult"], "unknown");
    assert_eq!(doc["files"], serde_json::json!([]));
    let missing = json(&p.run(&["nope.yml", "--format", "json-v2"]));
    assert_eq!(missing["errors"][0]["kind"], "unreadable");
    p.write("notes.yml", "title: hello\n");
    let other = json(&p.run(&["notes.yml", "--format", "json-v2"]));
    assert_eq!(other["errors"][0]["kind"], "unknown_provider");
    // version 1 has no way to say it, and still prints nothing
    let o = p.run(&[file, "--format", "json"]);
    assert_eq!((o.status.code(), out(&o)), (Some(1), String::new()));
}

/// An empty but valid SARIF file, uploaded, closes every code-scanning alert the repository has.
#[test]
fn sarif_prints_nothing_when_no_file_could_be_checked() {
    let p = Proj::new();
    p.wf("a.yml", BROKEN);
    p.wf("b.yml", BROKEN);
    for target in ["--all", ".github/workflows/a.yml"] {
        let o = p.run(&[target, "--format", "sarif"]);
        assert_eq!((o.status.code(), out(&o)), (Some(1), String::new()));
        assert!(err(&o).contains("Error auditing"), "{}", err(&o));
    }
}

#[test]
fn sarif_says_which_file_could_not_be_checked() {
    let p = half_broken();
    let doc = json(&p.run(&["--all", "--format", "sarif"]));
    let run = &doc["runs"][0]["invocations"][0];
    assert_eq!(run["executionSuccessful"], false);
    let notes = run["toolExecutionNotifications"].as_array().unwrap();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["level"], "error");
    let text = notes[0]["message"]["text"].as_str().unwrap();
    assert!(text.contains("YAML parsing error"), "{text}");
    assert_eq!(
        notes[0]["locations"][0]["physicalLocation"]["artifactLocation"]["uri"],
        ".github/workflows/broken.yml"
    );
    let clean = json(&p.run(&[".github/workflows/clean.yml", "--format", "sarif"]));
    assert_eq!(
        clean["runs"][0]["invocations"],
        serde_json::json!([{ "executionSuccessful": true, "toolExecutionNotifications": [] }])
    );
}

#[test]
fn the_text_report_says_partial() {
    let p = half_broken();
    let line = "⚠️  1 of 2 files could not be checked. This result is partial.";
    let text = out(&p.run(&["--all"]));
    let (_, after) = text.split_once("Total: ").expect("a total");
    assert!(after.contains(line), "{text}");
    assert!(out(&p.run(&["--all", "--quiet"])).contains(line));
    p.wf("broken.yml", CLEAN);
    assert!(!out(&p.run(&["--all"])).contains("could not be checked"));
}

#[test]
fn github_format_annotates_the_broken_file() {
    let p = half_broken();
    let file = ".github/workflows/broken.yml";
    let start = format!("::error file={file},title=Not checked::YAML parsing error");
    for target in ["--all", file] {
        let o = p.run(&[target, "--format", "github"]);
        assert_eq!(o.status.code(), Some(1));
        assert!(out(&o).starts_with(&start), "{}", out(&o));
        assert!(err(&o).contains("could not be checked"), "{}", err(&o));
    }
}

// ---------------------------------------------------------------------------
// The terminal animation and settings with a mistake
// ---------------------------------------------------------------------------

#[test]
fn hack_stops_on_settings_with_a_mistake() {
    let p = Proj::new();
    p.wf("clean.yml", CLEAN);
    p.write(".pipecheckerrc.yml", "rules:\n  PC999: error\n");
    let o = p.run(&["hack"]);
    assert_eq!(o.status.code(), Some(2), "{}", err(&o));
    assert!(err(&o).contains("PC999"), "{}", err(&o));
}
