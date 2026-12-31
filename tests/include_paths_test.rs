//! Where a GitLab `include: local:` is looked up, and what a job may need when an included file can define it.
//! Every test has its own folder, and none of them is the folder the tests run in.

use pipechecker::{audit_file, AuditOptions, Issue, Severity};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("pc-include-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// Write a file and return its path.
    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        path
    }

    fn git(&self) {
        fs::create_dir_all(self.0.join(".git")).unwrap();
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn including(entry: &str) -> String {
    format!("include: {entry}\nstages: [build]\nbuild:\n  stage: build\n  script: make\n")
}

/// The findings of one rule, as (severity, message).
fn found(path: &Path, code: &str) -> Vec<(Severity, String)> {
    let issues = audit_file(path.to_str().unwrap(), AuditOptions::default())
        .unwrap()
        .issues;
    let of_rule = |i: &Issue| i.rule_code == Some(code);
    issues
        .into_iter()
        .filter(of_rule)
        .map(|i| (i.severity, i.message))
        .collect()
}

#[test]
fn an_include_beside_the_ci_file_is_found() {
    let dir = Dir::new();
    dir.file("shared.yml", "");
    for name in ["./shared.yml", "/shared.yml", "shared.yml"] {
        let ci = dir.file(
            ".gitlab-ci.yml",
            &including(&format!("[{{local: {name}}}]")),
        );
        assert_eq!(found(&ci, "PC028"), [], "{name}");
    }
}

#[test]
fn an_include_is_found_from_the_git_root() {
    let dir = Dir::new();
    dir.git();
    dir.file("ci/shared.yml", "");
    for name in ["ci/shared.yml", "/ci/shared.yml", "../../ci/shared.yml"] {
        let ci = dir.file("apps/web/.gitlab-ci.yml", &including(name));
        assert_eq!(found(&ci, "PC028"), [], "{name}");
    }
}

#[test]
fn a_relative_path_to_the_ci_file_still_reaches_the_git_root() {
    let dir = Dir::new();
    dir.git();
    dir.file("ci/shared.yml", "");
    dir.file("apps/web/.gitlab-ci.yml", &including("/ci/shared.yml"));
    let out = Command::new(env!("CARGO_BIN_EXE_pipechecker"))
        .args([".gitlab-ci.yml", "--format", "json"])
        .current_dir(dir.0.join("apps/web"))
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("\"issues\""), "{text}");
    assert!(!text.contains("PC028"), "{text}");
}

#[test]
fn a_missing_include_is_still_reported() {
    let dir = Dir::new();
    let ci = dir.file(".gitlab-ci.yml", &including("[{local: ./nope.yml}]"));
    let message = "Local include not found: ./nope.yml".to_string();
    assert_eq!(found(&ci, "PC028"), [(Severity::Warning, message)]);
}

#[test]
fn an_include_that_leaves_the_project_is_not_looked_up() {
    let dir = Dir::new();
    dir.file("x.yml", "");
    let ci = dir.file("a/b/.gitlab-ci.yml", &including("../../x.yml"));
    let message = "Local include is outside the project: ../../x.yml".to_string();
    assert_eq!(found(&ci, "PC028"), [(Severity::Warning, message)]);
}

#[test]
fn wildcards_and_variables_are_not_called_missing() {
    let dir = Dir::new();
    for name in ["/ci/*.yml", "$DIR/x.yml"] {
        let ci = dir.file(
            ".gitlab-ci.yml",
            &including(&format!("[{{local: '{name}'}}]")),
        );
        let message = format!("Local include not checked: {name}");
        assert_eq!(found(&ci, "PC028"), [(Severity::Info, message)]);
    }
}

#[test]
fn one_mapping_is_read() {
    let dir = Dir::new();
    let ci = dir.file(".gitlab-ci.yml", &including("{local: nope.yml}"));
    let message = "Local include not found: nope.yml".to_string();
    assert_eq!(found(&ci, "PC028"), [(Severity::Warning, message)]);
}

#[test]
fn a_need_that_an_include_may_define_does_not_block() {
    let dir = Dir::new();
    let jobs = "stages: [build]\nbuild:\n  stage: build\n  needs: [x]\n  script: make\n";
    let may = "Job 'build' needs 'x', which is not in this file. An included file may define it.";
    for entry in [
        "{template: Jobs/Build.gitlab-ci.yml}",
        "[{component: gitlab.com/a/b@1}]",
        "[{project: a/b, file: [/x.yml]}]",
        "https://example.com/x.yml",
    ] {
        let ci = dir.file(".gitlab-ci.yml", &format!("include: {entry}\n{jobs}"));
        assert_eq!(
            found(&ci, "PC004"),
            [(Severity::Info, may.into())],
            "{entry}"
        );
    }
    let missing = "Job 'build' depends on non-existent job 'x'";
    for start in ["", "include: []\n", "include:\n"] {
        let ci = dir.file(".gitlab-ci.yml", &format!("{start}{jobs}"));
        assert_eq!(
            found(&ci, "PC004"),
            [(Severity::Error, missing.into())],
            "{start}"
        );
    }
}

/// One reusable workflow called by two jobs is two jobs: nothing about them is missing, unknown or circular.
#[test]
fn two_callers_of_one_reusable_workflow() {
    let dir = Dir::new();
    dir.git();
    dir.file(
        ".github/workflows/build.yml",
        "on: workflow_call\njobs:\n  make:\n    runs-on: ubuntu-latest\n    steps:\n      - run: make\n",
    );
    let ci = dir.file(
        ".github/workflows/ci.yml",
        "on: push\njobs:\n  linux:\n    uses: ./.github/workflows/build.yml\n  mac:\n    needs: linux\n    uses: ./.github/workflows/build.yml\n",
    );
    for code in ["PC003", "PC004", "PC005"] {
        assert_eq!(found(&ci, code), [], "{code}");
    }
}
