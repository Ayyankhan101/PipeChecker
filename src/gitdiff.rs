//! `--diff`: which workflow files did this branch change?
//!
//! The base branch is found in this order: the name given with `--diff-branch`, the pull/merge request
//! target a CI system announces (`GITHUB_BASE_REF`, `CI_MERGE_REQUEST_TARGET_BRANCH_NAME`), the
//! remote's default branch, then `main` and `master`. If nothing can be found the run fails: a diff
//! that silently finds nothing would let every pull request through.

use std::path::{Path, PathBuf};
use std::process::Command;

pub struct Changed {
    /// The repository's top folder; `files` are relative to it.
    pub root: PathBuf,
    pub base: String,
    /// Changed workflow files, `/`-separated, sorted. Deleted files are not listed.
    pub files: Vec<String>,
}

const FETCH_HINT: &str =
    "In CI, fetch the base branch first (GitHub Actions: actions/checkout with `fetch-depth: 0`).";

fn git(root: Option<&Path>, args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(["-c", "core.quotepath=off"]).args(args);
    if let Some(root) = root {
        cmd.current_dir(root);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("could not run git: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn ref_exists(root: &Path, name: &str) -> bool {
    git(
        Some(root),
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{name}^{{commit}}"),
        ],
    )
    .is_ok()
}

/// `origin/<name>` when the clone has it (CI checkouts usually do, local branches may be stale), else `<name>`.
fn find_ref(root: &Path, name: &str) -> Option<String> {
    [format!("origin/{name}"), name.to_string()]
        .into_iter()
        .find(|r| ref_exists(root, r))
}

fn resolve_base(root: &Path, explicit: Option<&str>) -> Result<String, String> {
    if let Some(name) = explicit {
        return find_ref(root, name).ok_or_else(|| {
            format!("base branch `{name}` was not found (looked for `origin/{name}` and `{name}`). {FETCH_HINT}")
        });
    }
    for var in ["GITHUB_BASE_REF", "CI_MERGE_REQUEST_TARGET_BRANCH_NAME"] {
        if let Ok(name) = std::env::var(var) {
            if !name.is_empty() {
                return find_ref(root, &name).ok_or_else(|| {
                    format!("{var} is `{name}`, but this clone has neither `origin/{name}` nor `{name}`. {FETCH_HINT}")
                });
            }
        }
    }
    if let Ok(head) = git(
        Some(root),
        &["symbolic-ref", "--quiet", "refs/remotes/origin/HEAD"],
    ) {
        if let Some(short) = head.trim().strip_prefix("refs/remotes/") {
            if ref_exists(root, short) {
                return Ok(short.to_string());
            }
        }
    }
    ["origin/main", "origin/master", "main", "master"]
        .into_iter()
        .find(|c| ref_exists(root, c))
        .map(str::to_string)
        .ok_or_else(|| {
            format!("could not find a base branch to compare with (tried origin/HEAD, origin/main, origin/master, main, master). Name it with --diff-branch <BRANCH>. {FETCH_HINT}")
        })
}

fn is_workflow_path(path: &str) -> bool {
    (path.contains(".github/workflows")
        || path.contains(".gitlab-ci")
        || path.contains(".circleci"))
        && (path.ends_with(".yml") || path.ends_with(".yaml"))
}

fn split_paths(raw: &str) -> impl Iterator<Item = String> + '_ {
    raw.split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
}

/// Workflow files this branch changed since it split from the base branch, including changes that are
/// not committed yet (staged, unstaged and new files).
pub fn changed_workflows(explicit_base: Option<&str>) -> Result<Changed, String> {
    let top = git(None, &["rev-parse", "--show-toplevel"]).map_err(|_| {
        "--diff needs a git repository, and this folder is not inside one".to_string()
    })?;
    let root = PathBuf::from(top.trim());
    let base = resolve_base(&root, explicit_base)?;
    let fork = git(Some(&root), &["merge-base", &base, "HEAD"]).map_err(|_| {
        format!("cannot find where this branch split from `{base}`; the clone may be shallow. {FETCH_HINT}")
    })?;
    let fork = fork.trim();

    let mut files: Vec<String> = split_paths(&git(
        Some(&root),
        &["diff", "--name-only", "-z", "--diff-filter=ACMRT", fork],
    )?)
    .chain(split_paths(&git(
        Some(&root),
        &["ls-files", "--others", "--exclude-standard", "-z"],
    )?))
    .filter(|p| is_workflow_path(p) && root.join(p).is_file())
    .collect();
    files.sort();
    files.dedup();
    Ok(Changed { root, base, files })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_workflow_files_count() {
        for yes in [
            ".github/workflows/ci.yml",
            "x/.github/workflows/ci.yaml",
            ".gitlab-ci.yml",
            ".circleci/config.yml",
        ] {
            assert!(is_workflow_path(yes), "{yes}");
        }
        for no in [
            "README.md",
            "src/main.rs",
            ".github/workflows/notes.txt",
            "docs/ci.yml",
        ] {
            assert!(!is_workflow_path(no), "{no}");
        }
    }

    #[test]
    fn paths_are_split_on_nul() {
        let v: Vec<_> = split_paths("a b.yml\0c.yml\0").collect();
        assert_eq!(v, ["a b.yml", "c.yml"]);
    }
}
