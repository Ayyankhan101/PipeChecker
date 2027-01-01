//! Configuration file support for pipechecker
//!
//! Supports `.pipecheckerrc.yml`, `.pipecheckerrc.yaml`, or `.pipechecker.yml`
//! configuration files for specifying ignore patterns and rule settings.
//!
//! ```yaml
//! ignore:
//!   - .github/workflows/old-*.yml
//! rules:
//!   timeout_validation: false   # switch a whole check off by name
//!   PC011: info                 # or set one rule code: off, info, warning or error
//! ```
//!
//! The command-line program stops with a clear message when the file cannot be parsed or has a key it
//! does not know ([`try_load`]); [`load`] and [`load_from`] are the forgiving versions for library users.
//!
//! # Example
//! ```no_run
//! use pipechecker::config::load;
//!
//! let config = load();
//! assert!(config.should_ignore(".github/workflows/old-test.yml"));
//! ```

use crate::models::{rule_codes, Issue, Severity};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// What to do with the findings of one rule code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Do not report it at all.
    Off,
    Info,
    Warning,
    Error,
}

/// Rules the command line leaves out until the config turns them on (`PC007: info`).
///
/// PC007 ("a step uses a secret") is true of about a quarter of real workflows and tells the
/// author nothing they did not already know.
///
/// Built from the rules marked `off_by_default` in [`crate::rules::RULES`].
pub const OFF_BY_DEFAULT: &[&str] = &crate::rules::OFF_CODES;

/// Pipechecker configuration loaded from a `.pipecheckerrc.yml` file.
///
/// Supports glob patterns for ignoring files, toggling individual checks and setting the level of
/// individual rule codes.
#[derive(Debug, Clone, Default)]
pub struct Config {
    pub ignore: Vec<String>,
    /// Path of a team head for the secret detector (`ml_user_weights:`), as written in the file. Relative paths are
    /// resolved against the config file. See `auditors::user_head`.
    pub ml_user_weights: Option<String>,

    pub rules: Rules,

    /// Per-rule-code levels from the `rules:` section, e.g. `PC011` set to [`Level::Info`].
    pub codes: BTreeMap<String, Level>,
}

/// Rule configuration toggling individual audit checks on or off.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Rules {
    #[serde(default = "default_true")]
    pub circular_dependencies: bool,

    #[serde(default = "default_true")]
    pub missing_secrets: bool,

    #[serde(default = "default_true")]
    pub docker_latest_tag: bool,

    #[serde(default = "default_true")]
    pub timeout_validation: bool,

    #[serde(default = "default_true")]
    pub permissions_check: bool,

    #[serde(default = "default_true")]
    pub schema_validation: bool,

    #[serde(default = "default_true")]
    pub concurrency_validation: bool,

    #[serde(default = "default_true")]
    pub artifacts_check: bool,

    #[serde(default = "default_true")]
    pub deprecated_feature_check: bool,

    #[serde(default = "default_true")]
    pub cost_efficiency_check: bool,

    /// Use the learned secret detector for PC006 (see docs/ML_SECRET_DETECTOR.md).
    #[serde(default = "default_true")]
    pub ml_secret_detection: bool,
}

fn default_true() -> bool {
    true
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            circular_dependencies: true,
            missing_secrets: true,
            docker_latest_tag: true,
            timeout_validation: true,
            permissions_check: true,
            schema_validation: true,
            concurrency_validation: true,
            artifacts_check: true,
            deprecated_feature_check: true,
            cost_efficiency_check: true,
            ml_secret_detection: true,
        }
    }
}

impl Rules {
    /// Switch by name, as written in the config file. `false` if the name is not a known check.
    fn set(&mut self, name: &str, on: bool) -> bool {
        match name {
            "circular_dependencies" => self.circular_dependencies = on,
            "missing_secrets" => self.missing_secrets = on,
            "docker_latest_tag" => self.docker_latest_tag = on,
            "timeout_validation" => self.timeout_validation = on,
            "permissions_check" => self.permissions_check = on,
            "schema_validation" => self.schema_validation = on,
            "concurrency_validation" => self.concurrency_validation = on,
            "artifacts_check" => self.artifacts_check = on,
            "deprecated_feature_check" => self.deprecated_feature_check = on,
            "cost_efficiency_check" => self.cost_efficiency_check = on,
            "ml_secret_detection" => self.ml_secret_detection = on,
            _ => return false,
        }
        true
    }

    const NAMES: &'static str = "circular_dependencies, missing_secrets, docker_latest_tag, \
        timeout_validation, permissions_check, schema_validation, concurrency_validation, \
        artifacts_check, deprecated_feature_check, cost_efficiency_check, ml_secret_detection";
}

// ---------------------------------------------------------------------------
// Reading and writing: `rules:` holds both the old on/off names and rule codes
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(untagged)]
enum Entry {
    Flag(bool),
    Word(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default)]
    ignore: Vec<String>,
    #[serde(default)]
    rules: BTreeMap<String, Entry>,
    #[serde(default)]
    ml_user_weights: Option<String>,
}

impl<'de> Deserialize<'de> for Config {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let raw = RawConfig::deserialize(d)?;
        let mut config = Config {
            ignore: raw.ignore,
            ml_user_weights: raw.ml_user_weights,
            ..Config::default()
        };
        for (key, entry) in raw.rules {
            let upper = key.to_uppercase();
            let looks_like_code = upper.len() == 5
                && upper.starts_with("PC")
                && upper[2..].bytes().all(|b| b.is_ascii_digit());
            if looks_like_code {
                if !rule_codes::ALL.contains(&upper.as_str()) {
                    return Err(D::Error::custom(format!(
                        "unknown rule code `{key}` (known codes: {})",
                        crate::rules::known_codes_text()
                    )));
                }
                let level = match entry {
                    Entry::Flag(false) => Level::Off,
                    // `true` means "on, as usual": nothing to record
                    Entry::Flag(true) => continue,
                    Entry::Word(w) => match w.to_lowercase().as_str() {
                        "off" => Level::Off,
                        "info" => Level::Info,
                        "warning" | "warn" => Level::Warning,
                        "error" => Level::Error,
                        other => {
                            return Err(D::Error::custom(format!(
                            "rule `{key}`: expected off, info, warning or error, found `{other}`"
                        )))
                        }
                    },
                };
                config.codes.insert(upper, level);
            } else {
                let on = match entry {
                    Entry::Flag(b) => b,
                    Entry::Word(w) => {
                        return Err(D::Error::custom(format!(
                            "rule `{key}`: expected true or false, found `{w}`"
                        )))
                    }
                };
                if !config.rules.set(&key, on) {
                    return Err(D::Error::custom(format!(
                        "unknown rule option `{key}`. Use a rule code such as PC011, or one of: {}",
                        Rules::NAMES
                    )));
                }
            }
        }
        Ok(config)
    }
}

impl Serialize for Config {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct RulesOut<'a> {
            #[serde(flatten)]
            toggles: &'a Rules,
            #[serde(flatten)]
            codes: &'a BTreeMap<String, Level>,
        }
        #[derive(Serialize)]
        struct Out<'a> {
            ignore: &'a Vec<String>,
            #[serde(skip_serializing_if = "Option::is_none")]
            ml_user_weights: &'a Option<String>,
            rules: RulesOut<'a>,
        }
        Out {
            ignore: &self.ignore,
            ml_user_weights: &self.ml_user_weights,
            rules: RulesOut {
                toggles: &self.rules,
                codes: &self.codes,
            },
        }
        .serialize(s)
    }
}

// ---------------------------------------------------------------------------
// Finding the file
// ---------------------------------------------------------------------------

const FILE_NAMES: [&str; 3] = [
    ".pipecheckerrc.yml",
    ".pipecheckerrc.yaml",
    ".pipechecker.yml",
];

/// The nearest folder at or above `start` that holds `.git`. `start` must be absolute: this works on its text.
pub(crate) fn git_root(start: &Path) -> Option<&Path> {
    start.ancestors().find(|d| d.join(".git").exists())
}

/// The config file that applies to `start`: in that folder, or in a parent folder up to the root of
/// the git repository it is in. Outside a git repository only `start` itself is searched, so a stray
/// file in a parent folder (for example your home folder) is never picked up by accident.
pub fn find_from(start: &Path) -> Option<PathBuf> {
    let last = git_root(start).unwrap_or(start);
    for dir in start.ancestors() {
        for name in FILE_NAMES {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        if dir == last {
            break;
        }
    }
    None
}

fn find_here() -> Option<PathBuf> {
    match std::env::current_dir() {
        Ok(cwd) => find_from(&cwd),
        Err(_) => FILE_NAMES.iter().map(PathBuf::from).find(|p| p.is_file()),
    }
}

/// Load configuration from file or return defaults
///
/// Searches for `.pipecheckerrc.yml`, `.pipecheckerrc.yaml`, or `.pipechecker.yml` in the current
/// directory and, inside a git repository, its parents. Returns default config if none found or if the
/// file cannot be read: use [`try_load`] to learn why.
pub fn load() -> Config {
    try_load().unwrap_or_default()
}

/// Load configuration from a specific path
///
/// Returns default config if the file doesn't exist or can't be parsed: use [`try_load_from`] to learn why.
pub fn load_from(path: &str) -> Config {
    try_load_from(path).unwrap_or_default()
}

/// Like [`load`], but a file that exists and cannot be used is an error naming the file and the problem.
pub fn try_load() -> Result<Config, String> {
    match find_here() {
        Some(path) => try_load_from(&path.to_string_lossy()),
        None => Ok(Config::default()),
    }
}

/// Like [`load_from`], but a missing, unreadable or invalid file is an error naming the file and the problem.
pub fn try_load_from(path: &str) -> Result<Config, String> {
    let content =
        fs::read_to_string(path).map_err(|e| format!("{path}: cannot read config: {e}"))?;
    let config: Config = serde_yaml::from_str(crate::lines::without_mark(&content))
        .map_err(|e| format!("{path}: {e}"))?;
    config.activate_user_head(Path::new(path));
    Ok(config)
}

impl Config {
    /// Switch on the team head named by `ml_user_weights`, if any. A file that is missing or does not match the shipped
    /// model is reported once on stderr and the shipped detector is used; the findings never silently differ.
    fn activate_user_head(&self, config_file: &Path) {
        use crate::auditors::{secret_model, user_head};
        use std::sync::atomic::{AtomicBool, Ordering};
        static WARNED: AtomicBool = AtomicBool::new(false);
        static ANNOUNCED: AtomicBool = AtomicBool::new(false);
        let Some(name) = &self.ml_user_weights else {
            // the config no longer names a head: stop using one a previous load switched on
            secret_model::set_user_head(None);
            return;
        };
        let path = config_file
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join(name);
        match user_head::load(&path) {
            Ok(head) => {
                if !ANNOUNCED.swap(true, Ordering::Relaxed) {
                    eprintln!(
                        "PC006: using team head {} ({} keys, {} labels)",
                        path.display(),
                        head.keys.len(),
                        head.labels
                    );
                }
                secret_model::set_user_head(Some(head));
            }
            Err(e) => {
                secret_model::set_user_head(None);
                if !WARNED.swap(true, Ordering::Relaxed) {
                    eprintln!(
                        "warning: ml_user_weights not used, the shipped detector runs instead: {e}"
                    );
                }
            }
        }
    }

    /// Check if a file should be ignored based on configured patterns
    ///
    /// A pattern with `*` must match the whole path; any other pattern matches when the path contains it.
    /// Paths are compared the way they are printed: `/` separators, no leading `./`.
    pub fn should_ignore(&self, file: &str) -> bool {
        let file = file.replace('\\', "/");
        let file = file.strip_prefix("./").unwrap_or(&file);
        self.ignore.iter().any(|pattern| {
            let pattern = pattern.strip_prefix("./").unwrap_or(pattern);
            if pattern.contains('*') {
                let re = format!("^{}$", pattern.replace('*', ".*"));
                regex::Regex::new(&re)
                    .map(|r| r.is_match(file))
                    .unwrap_or(false)
            } else {
                file.contains(pattern)
            }
        })
    }

    /// Apply the per-rule-code levels: drop findings of codes set to `off`, re-level the rest.
    ///
    /// Codes in [`OFF_BY_DEFAULT`] are dropped unless the config sets a level for them.
    pub fn apply_levels(&self, issues: &mut Vec<Issue>) {
        let _ = self.split_levels(issues);
    }

    /// Like [`Config::apply_levels`], and hands back the findings it dropped, in their order.
    pub fn split_levels(&self, issues: &mut Vec<Issue>) -> Vec<Issue> {
        let mut dropped = Vec::new();
        issues.retain_mut(|issue| {
            let Some(code) = issue.rule_code else {
                return true;
            };
            let level = match self.codes.get(code) {
                Some(level) => level,
                None if OFF_BY_DEFAULT.contains(&code) => {
                    dropped.push(issue.clone());
                    return false;
                }
                None => return true,
            };
            match level {
                Level::Off => {
                    dropped.push(issue.clone());
                    return false;
                }
                Level::Info => issue.severity = Severity::Info,
                Level::Warning => issue.severity = Severity::Warning,
                Level::Error => issue.severity = Severity::Error,
            }
            true
        });
        dropped
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_ignore(patterns: &[&str]) -> Config {
        Config {
            ignore: patterns.iter().map(|s| s.to_string()).collect(),
            ..Config::default()
        }
    }

    // --- should_ignore tests ---

    #[test]
    fn test_should_ignore_empty_config() {
        let config = Config::default();
        assert!(!config.should_ignore(".github/workflows/ci.yml"));
        assert!(!config.should_ignore("any/path.yml"));
    }

    #[test]
    fn test_should_ignore_exact_match() {
        let config = with_ignore(&[".github/workflows/old.yml"]);
        assert!(config.should_ignore(".github/workflows/old.yml"));
        assert!(!config.should_ignore(".github/workflows/new.yml"));
    }

    #[test]
    fn test_should_ignore_contains_match() {
        let config = with_ignore(&["old"]);
        assert!(config.should_ignore(".github/workflows/old-test.yml"));
        assert!(config.should_ignore("old-deploy.yml"));
        assert!(!config.should_ignore(".github/workflows/new.yml"));
    }

    #[test]
    fn test_should_ignore_wildcard_github_style() {
        let config = with_ignore(&["*.yml"]);
        assert!(config.should_ignore("ci.yml"));
        assert!(config.should_ignore(".github/workflows/deploy.yml"));
        assert!(!config.should_ignore("script.sh"));
    }

    #[test]
    fn test_should_ignore_wildcard_path_pattern() {
        let config = with_ignore(&[".*test.*"]);
        assert!(config.should_ignore(".github/workflows/test-ci.yml"));
        assert!(config.should_ignore("my-test-file.yml"));
        assert!(!config.should_ignore(".github/workflows/ci.yml"));
    }

    #[test]
    fn test_should_ignore_multiple_patterns() {
        let config = with_ignore(&["old", "*.bak.yml", "temp"]);
        assert!(config.should_ignore("old-pipeline.yml"));
        assert!(config.should_ignore("backup.bak.yml"));
        assert!(config.should_ignore("temp-deploy.yml"));
        assert!(!config.should_ignore("production.yml"));
    }

    #[test]
    fn test_should_ignore_wildcard_complex_path() {
        let config = with_ignore(&[".github/workflows/*draft*"]);
        assert!(config.should_ignore(".github/workflows/draft-pr.yml"));
        assert!(config.should_ignore(".github/workflows/my-draft-pipeline.yml"));
        assert!(!config.should_ignore(".github/workflows/ci.yml"));
    }

    #[test]
    fn test_should_ignore_invalid_regex() {
        // Invalid regex pattern should return false (not panic)
        let config = with_ignore(&["[invalid"]);
        assert!(!config.should_ignore("any-file.yml"));
    }

    #[test]
    fn anchored_patterns_match_paths_that_start_with_dot_slash() {
        let config = with_ignore(&[".github/workflows/*draft*"]);
        assert!(config.should_ignore("./.github/workflows/draft.yml"));
        assert!(config.should_ignore(".\\.github\\workflows\\draft.yml"));
    }

    // --- Rules defaults ---

    #[test]
    fn test_rules_default_values() {
        let rules = Rules::default();
        assert!(rules.circular_dependencies);
        assert!(rules.missing_secrets);
        assert!(rules.docker_latest_tag);
    }

    // --- Config default ---

    #[test]
    fn test_config_default() {
        let config = Config::default();
        assert!(config.ignore.is_empty());
        assert!(config.rules.circular_dependencies);
        assert!(config.rules.missing_secrets);
        assert!(config.rules.docker_latest_tag);
        assert!(config.codes.is_empty());
    }

    // --- reading ---

    #[test]
    fn rules_can_mix_old_names_and_codes() {
        let c: Config = serde_yaml::from_str(
            "rules:\n  timeout_validation: false\n  PC011: info\n  pc007: off\n",
        )
        .unwrap();
        assert!(!c.rules.timeout_validation);
        assert_eq!(c.codes.get("PC011"), Some(&Level::Info));
        assert_eq!(c.codes.get("PC007"), Some(&Level::Off));
    }

    #[test]
    fn unknown_names_codes_and_levels_are_errors_that_say_what_was_wrong() {
        let e = |y: &str| serde_yaml::from_str::<Config>(y).unwrap_err().to_string();
        assert!(e("rules:\n  timeout_validaton: false\n").contains("timeout_validaton"));
        assert!(e("rules:\n  PC999: off\n").contains("PC999"));
        assert!(e("rules:\n  PC024: off\n").contains("PC024"));
        assert!(e("rules:\n  PC011: loud\n").contains("loud"));
        assert!(e("ignor: []\n").contains("ignor"));
        assert!(e("rules:\n  timeout_validation: maybe\n").contains("maybe"));
    }

    #[test]
    fn pc032_is_a_known_code_and_the_message_names_the_last_code() {
        let c: Config = serde_yaml::from_str("rules:\n  PC032: info\n").unwrap();
        assert_eq!(c.codes.get("PC032"), Some(&Level::Info));
        let e = serde_yaml::from_str::<Config>("rules:\n  PC035: off\n")
            .unwrap_err()
            .to_string();
        assert!(e.contains("PC035"), "{e}");
        assert!(e.contains("PC034"), "{e}");
    }

    #[test]
    fn pc032_is_dropped_unless_the_config_sets_a_level() {
        let issue = || Issue::with_code(Severity::Info, "tag", None, "PC032");
        let mut issues = vec![issue()];
        Config::default().apply_levels(&mut issues);
        assert!(issues.is_empty(), "off by default");

        let mut c = Config::default();
        c.codes.insert("PC032".into(), Level::Info);
        let mut issues = vec![issue()];
        c.apply_levels(&mut issues);
        assert_eq!(issues.len(), 1, "`PC032: info` turns it on");
    }

    #[test]
    fn writing_and_reading_back_gives_the_same_config() {
        let mut c = Config::default();
        c.ignore.push("x".into());
        c.rules.artifacts_check = false;
        c.codes.insert("PC011".into(), Level::Warning);
        let back: Config = serde_yaml::from_str(&serde_yaml::to_string(&c).unwrap()).unwrap();
        assert_eq!(back.ignore, c.ignore);
        assert!(!back.rules.artifacts_check);
        assert_eq!(back.codes, c.codes);
    }

    #[test]
    fn apply_levels_drops_and_relevels() {
        let mut c = Config::default();
        c.codes.insert("PC011".into(), Level::Off);
        c.codes.insert("PC007".into(), Level::Error);
        let mut issues = vec![
            Issue::with_code(Severity::Warning, "a", None, "PC011"),
            Issue::with_code(Severity::Info, "b", None, "PC007"),
            Issue::with_code(Severity::Warning, "c", None, "PC014"),
        ];
        c.apply_levels(&mut issues);
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].severity, Severity::Error);
        assert_eq!(issues[1].severity, Severity::Warning);
    }

    #[test]
    fn pc007_is_dropped_unless_the_config_sets_a_level() {
        let issue = || Issue::with_code(Severity::Info, "uses a secret", None, "PC007");

        let mut issues = vec![issue()];
        Config::default().apply_levels(&mut issues);
        assert!(issues.is_empty(), "off by default");

        let mut c = Config::default();
        c.codes.insert("PC007".into(), Level::Info);
        let mut issues = vec![issue()];
        c.apply_levels(&mut issues);
        assert_eq!(issues.len(), 1, "`PC007: info` turns it on");
    }

    // --- finding the file ---

    fn temp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pc_cfg_{tag}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_search_climbs_to_the_git_root_and_no_further() {
        let root = temp("climb");
        fs::create_dir_all(root.join("repo/.git")).unwrap();
        fs::create_dir_all(root.join("repo/a/b")).unwrap();
        fs::write(root.join(".pipechecker.yml"), "ignore: []\n").unwrap();
        // the file above the repository is out of reach
        assert_eq!(find_from(&root.join("repo/a/b")), None);
        fs::write(root.join("repo/.pipecheckerrc.yml"), "ignore: []\n").unwrap();
        assert_eq!(
            find_from(&root.join("repo/a/b")),
            Some(root.join("repo/.pipecheckerrc.yml"))
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn outside_a_repository_only_the_folder_itself_is_searched() {
        let root = temp("nogit");
        fs::create_dir_all(root.join("a")).unwrap();
        fs::write(root.join(".pipechecker.yml"), "ignore: []\n").unwrap();
        assert_eq!(find_from(&root.join("a")), None);
        assert_eq!(find_from(&root), Some(root.join(".pipechecker.yml")));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn try_load_from_names_the_file_in_every_failure() {
        let e = try_load_from("/definitely/not/here.yml").unwrap_err();
        assert!(e.contains("/definitely/not/here.yml"), "{e}");
        let root = temp("bad");
        let p = root.join("c.yml");
        fs::write(&p, "rules: [\n").unwrap();
        assert!(try_load_from(&p.to_string_lossy())
            .unwrap_err()
            .contains("c.yml"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn split_levels_hands_back_what_apply_levels_drops() {
        let mut c = Config::default();
        c.codes.insert("PC011".into(), Level::Off);
        c.codes.insert("PC014".into(), Level::Error);
        let make = || {
            vec![
                Issue::with_code(Severity::Warning, "a", None, "PC011"),
                Issue::with_code(Severity::Warning, "b", None, "PC014"),
                Issue::with_code(Severity::Info, "c", None, "PC007"),
                Issue::with_code(Severity::Info, "d", None, "PC009"),
            ]
        };
        let (mut applied, mut split) = (make(), make());
        c.apply_levels(&mut applied);
        let dropped = c.split_levels(&mut split);
        assert_eq!(applied.len(), split.len());
        assert!(applied
            .iter()
            .zip(&split)
            .all(|(a, b)| a.message == b.message && a.severity == b.severity));
        let codes: Vec<_> = dropped.iter().map(|i| i.rule_code).collect();
        assert_eq!(
            codes,
            [Some("PC011"), Some("PC007")],
            "an off rule and a rule that is off by default"
        );
        assert_eq!(
            split
                .iter()
                .find(|i| i.rule_code == Some("PC014"))
                .unwrap()
                .severity,
            Severity::Error
        );
    }
}
