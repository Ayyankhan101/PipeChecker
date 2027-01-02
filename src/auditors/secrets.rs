//! Secrets auditor - detects hardcoded secrets and secret usage patterns
//!
//! This module scans pipeline configurations for:
//! - Hardcoded secrets in environment variables at all levels (pipeline, job, step)
//! - Secret references in `run:` blocks (`${{ secrets.X }}`)
//! - Secret references in `with:` input blocks
//! - Undeclared environment variable references (`${{ env.X }}`)
//! - Hardcoded values in `env:` fields that look like secrets

use crate::error::Result;
use crate::models::{rule_codes, Issue, Pipeline, Severity};
use regex::Regex;
use std::borrow::Cow;
use std::sync::OnceLock;
static SECRET_REGEX: OnceLock<Regex> = OnceLock::new();
static ENV_REGEX: OnceLock<Regex> = OnceLock::new();
use std::collections::HashSet;

/// Patterns that indicate hardcoded secrets
const SECRET_VALUE_PATTERNS: &[&str] = &[
    "api_key",
    "apikey",
    "api-key",
    "api_secret",
    "apisecret",
    "api-secret",
    "secret_key",
    "secretkey",
    "secret-key",
    "access_key",
    "accesskey",
    "access-key",
    "auth_token",
    "authtoken",
    "auth-token",
    "private_key",
    "privatekey",
    "private-key",
    "password",
    "passwd",
    "token",
];

/// How a value was judged by [`hardcoded_secret_verdict`].
pub struct Verdict {
    /// Learned detector score, when it took part in the decision.
    pub ml_score: Option<f32>,
    /// The alarm came from something found inside the value (see [`judged_value`]), not from the value as written.
    pub wrapped: bool,
    /// Only the key rule raised the alarm ([`is_keyed_secret`]): the models' score alone would not have.
    pub keyed: bool,
}

impl Verdict {
    /// The score to rank the finding by: none when only the key rule raised the alarm, since the score did not decide.
    pub fn deciding_score(&self) -> Option<f32> {
        self.ml_score.filter(|_| !self.keyed)
    }
}

/// Decide whether `key: value` is a hardcoded secret.
///
/// With `use_ml == false` this is the original hand-written heuristic. With `use_ml == true`:
/// exact rules first rule out values that cannot be credentials (references, numbers, versions, hashes under hash
/// keys, ...); then the learned scorer confirms the heuristic's suspicion or adds a flag when it is sure. A value that
/// raises nothing as written is then unwrapped and decoded, and each thing inside is judged the same way.
pub fn hardcoded_secret_verdict(
    key: &str,
    value: &str,
    where_: &str,
    use_ml: bool,
) -> Option<Verdict> {
    if !use_ml {
        return is_potential_secret(key, value).then_some(Verdict {
            ml_score: None,
            wrapped: false,
            keyed: false,
        });
    }
    alarm(key, value, where_, true)
        .map(|(score, keyed)| Verdict {
            ml_score: Some(score),
            wrapped: false,
            keyed,
        })
        .or_else(|| {
            inside_alarm(key, value, where_).map(|(_, score)| Verdict {
                ml_score: Some(score),
                wrapped: true,
                keyed: false,
            })
        })
}

/// The score when `value` raises the alarm, and whether only the key rule raised it. `key_rule` is off for a value
/// found inside another one: the outer name does not say what an ID inside JSON or a URL is.
fn alarm(key: &str, value: &str, where_: &str, key_rule: bool) -> Option<(f32, bool)> {
    if clearly_not_secret(key, value) {
        return None;
    }
    let score = super::secret_model::score(key, value, where_);
    let by_score = (is_potential_secret(key, value)
        && score >= super::secret_model::confirm_threshold())
        || score >= super::secret_model::sure_threshold();
    (by_score || (key_rule && is_keyed_secret(key, value))).then_some((score, !by_score))
}

/// The key rule: a value that is only a UUID or only 32 or more hex characters cannot be told from an identifier by
/// its characters, so the key decides. Under a key that names a credential (`CODECOV_TOKEN`, `heroku-api-key`) it is
/// flagged whatever the learned score; under any other key (`TENANT_ID`, `CACHE_KEY`) the rule says nothing. Spaces
/// and line ends around the value are ignored, as the exact rules ignore them.
pub fn is_keyed_secret(key: &str, value: &str) -> bool {
    is_bare_id(value.trim()) && is_credential_named(key)
}

/// Only a UUID (any case, braces allowed) or only 32 or more hex characters, and not a placeholder such as all
/// zeros: a real one has at least four different characters.
fn is_bare_id(v: &str) -> bool {
    static BARE_ID: OnceLock<Regex> = OnceLock::new();
    let shaped = BARE_ID
        .get_or_init(|| {
            Regex::new(
                r"^(?:\{?[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}\}?|[0-9a-fA-F]{32,})$",
            )
            .unwrap()
        })
        .is_match(v);
    let different = v
        .bytes()
        .filter(u8::is_ascii_hexdigit)
        .map(|b| b.to_ascii_lowercase())
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    shaped && different >= 4
}

/// The key names a credential (`*_TOKEN`, `*_SECRET`, `*_PASSWORD`, `*_API_KEY`, ...) and does not name something
/// else (`*_ID`, `*_URL`, `*_NAME`, an author, a hash, ...). The two lists are `SECRETISH` and `NONCRED_KEY` in
/// `ml/secrets/gen_data.py`, which decide the same thing for the training data; keep them equal.
fn is_credential_named(key: &str) -> bool {
    static SECRETISH: OnceLock<Regex> = OnceLock::new();
    static NOT_A_CREDENTIAL: OnceLock<Regex> = OnceLock::new();
    let secretish = SECRETISH.get_or_init(|| {
        Regex::new(
            r"(?i)token|secret|password|passwd|api[_-]?key|private[_-]?key|credential|auth|apikey|pat\b",
        )
        .unwrap()
    });
    let not_a_credential = NOT_A_CREDENTIAL.get_or_init(|| {
        Regex::new(concat!(
            r"(?i)sha|commit|hash|digest|checksum|\bref\b|_ref|rev|tree|version|name|path|dir|url|uri|host|branch|tag",
            r"|label|id$|_id|-id|flags|opts|options|regex|pattern|limit|memory|size|timeout|email|author|description",
            r"|title|message|username|login|user$",
        ))
        .unwrap()
    });
    secretish.is_match(key) && !not_a_credential.is_match(key)
}

/// The first thing wrapped or encoded inside `value` that raises the alarm, and its score. The key rule does not
/// apply inside a value.
fn inside_alarm(key: &str, value: &str, where_: &str) -> Option<(String, f32)> {
    super::unwrap::inner_values(value)
        .into_iter()
        .find_map(|inner| alarm(key, &inner, where_, false).map(|(score, _)| (inner, score)))
}

/// The text a verdict on `value` rests on: the value itself, unless only something inside it raises the alarm.
pub fn judged_value<'a>(key: &str, value: &'a str, where_: &str) -> Cow<'a, str> {
    if alarm(key, value, where_, true).is_none() {
        if let Some((inner, _)) = inside_alarm(key, value, where_) {
            return Cow::Owned(inner);
        }
    }
    Cow::Borrowed(value)
}

/// Everything the secret check knows about one `key: value` pair, for reports and dashboards.
pub struct ValueExplanation {
    /// Why the exact rules ruled it out (see [`exact_skip_reason`]), if they did.
    pub skip_reason: Option<&'static str>,
    /// What the original name-based heuristic says.
    pub heuristic: bool,
    /// The learned detector's score; `None` when the exact rules decided or the detector is off.
    pub score: Option<f32>,
    /// The final verdict, identical to what PC006 reports.
    pub flagged: bool,
    /// How the verdict was reached: `skipped`, `heuristic` (detector off), `sure`, `confirmed`, `keyed` (a bare UUID
    /// or hex value under a credential-named key, see [`is_keyed_secret`]), `wrapped` (something inside the value
    /// raised it; `score` is that part's) or `passed`.
    pub path: &'static str,
}

/// Explain the PC006 decision for one value without producing an issue.
pub fn explain_value(key: &str, value: &str, where_: &str, use_ml: bool) -> ValueExplanation {
    let plain = explain_as_written(key, value, where_, use_ml);
    if use_ml && !plain.flagged {
        if let Some((_, score)) = inside_alarm(key, value, where_) {
            return ValueExplanation {
                skip_reason: None,
                heuristic: plain.heuristic,
                score: Some(score),
                flagged: true,
                path: "wrapped",
            };
        }
    }
    plain
}

fn explain_as_written(key: &str, value: &str, where_: &str, use_ml: bool) -> ValueExplanation {
    let heuristic = is_potential_secret(key, value);
    if !use_ml {
        return ValueExplanation {
            skip_reason: None,
            heuristic,
            score: None,
            flagged: heuristic,
            path: "heuristic",
        };
    }
    if let Some(reason) = exact_skip_reason(key, value) {
        return ValueExplanation {
            skip_reason: Some(reason),
            heuristic,
            score: None,
            flagged: false,
            path: "skipped",
        };
    }
    let score = super::secret_model::score(key, value, where_);
    let sure = score >= super::secret_model::sure_threshold();
    let confirmed = heuristic && score >= super::secret_model::confirm_threshold();
    let keyed = is_keyed_secret(key, value);
    ValueExplanation {
        skip_reason: None,
        heuristic,
        score: Some(score),
        flagged: sure || confirmed || keyed,
        path: if sure {
            "sure"
        } else if confirmed {
            "confirmed"
        } else if keyed {
            "keyed"
        } else {
            "passed"
        },
    }
}

fn score_note(v: &Verdict) -> String {
    v.ml_score
        .map(|s| {
            let inside = if v.wrapped {
                "found inside an encoded or wrapped value; "
            } else {
                ""
            };
            let keyed = if v.keyed {
                "the name says it is a credential and the value is a bare ID or hex string; "
            } else {
                ""
            };
            format!(" ({inside}{keyed}learned detector score {s:.2})")
        })
        .unwrap_or_default()
}

/// Audit a pipeline for secret-related issues with the original hand-written heuristic only.
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>> {
    audit_with(pipeline, false)
}

/// Audit a pipeline for secret-related issues; `use_ml` adds the learned detector to PC006.
pub fn audit_with(pipeline: &Pipeline, use_ml: bool) -> Result<Vec<Issue>> {
    let mut issues = Vec::new();

    let secret_pattern =
        SECRET_REGEX.get_or_init(|| Regex::new(r"\$\{\{\s*secrets\.(\w+)\s*\}\}").unwrap());
    let env_pattern = ENV_REGEX.get_or_init(|| Regex::new(r"\$\{\{\s*env\.(\w+)\s*\}\}").unwrap());

    // Check for pull_request_target security risk (GitHub Actions only)
    if pipeline.provider == crate::models::Provider::GitHubActions {
        check_pull_request_target(pipeline, &mut issues);
    }

    let workflow_env: HashSet<String> = pipeline.env.iter().map(|e| e.key.clone()).collect();

    // Check pipeline-level env vars for hardcoded secrets
    for env_var in &pipeline.env {
        if let Some(verdict) =
            hardcoded_secret_verdict(&env_var.key, &env_var.value, "env-workflow", use_ml)
        {
            let (line, col) = pipeline.top_entry_line("env", &env_var.key);
            issues.push(
                Issue::for_job_with_code(
                    Severity::Warning,
                    &format!(
                        "Pipeline env '{}' may contain a hardcoded secret{}",
                        env_var.key,
                        score_note(&verdict)
                    ),
                    "",
                    line,
                    col,
                    Some(format!(
                        "Use secrets.{} instead of hardcoding",
                        env_var.key.to_lowercase().replace("_", "-")
                    )),
                    rule_codes::HARDCODED_SECRET,
                )
                .with_ml_score(verdict.deciding_score()),
            );
        }
    }

    for job in &pipeline.jobs {
        // Env declared in one job is not visible in another: start each job from the workflow's env.
        let mut declared_env = workflow_env.clone();
        // Set once a step writes variables to $GITHUB_ENV that cannot be named from the text: after
        // that point we cannot tell a typo from a real variable, so PC008 stays quiet for the job.
        let mut env_names_unreadable = false;
        // Add job-level env vars to declared set
        for env_var in &job.env {
            declared_env.insert(env_var.key.clone());
        }

        // Check job-level env vars for hardcoded secrets
        for env_var in &job.env {
            if let Some(verdict) =
                hardcoded_secret_verdict(&env_var.key, &env_var.value, "env-job", use_ml)
            {
                let (line, col) = pipeline.job_entry_line(&job.id, "env", &env_var.key);
                issues.push(
                    Issue::for_job_with_code(
                        Severity::Warning,
                        &format!(
                            "Job '{}' env '{}' may contain a hardcoded secret{}",
                            job.id,
                            env_var.key,
                            score_note(&verdict)
                        ),
                        &job.id,
                        line,
                        col,
                        Some(
                            "Use repository secrets or workflow-level env vars instead".to_string(),
                        ),
                        rule_codes::HARDCODED_SECRET,
                    )
                    .with_ml_score(verdict.deciding_score()),
                );
            }
        }

        for (step_index, step) in job.steps.iter().enumerate() {
            // A step that reads an undeclared variable several times gets one PC008 finding for it.
            let mut undeclared = HashSet::new();
            // Check step-level env vars for hardcoded secrets
            for env_var in &step.env {
                if let Some(verdict) =
                    hardcoded_secret_verdict(&env_var.key, &env_var.value, "env-step", use_ml)
                {
                    let (line, col) =
                        pipeline.step_entry_line(&job.id, step_index, "env", &env_var.key);
                    issues.push(
                        Issue::for_job_with_code(
                            Severity::Warning,
                            &format!(
                                "Job '{}' step env '{}' may contain a hardcoded secret{}",
                                job.id,
                                env_var.key,
                                score_note(&verdict)
                            ),
                            &job.id,
                            line,
                            col,
                            Some("Use repository secrets instead of hardcoded values".to_string()),
                            rule_codes::HARDCODED_SECRET,
                        )
                        .with_ml_score(verdict.deciding_score()),
                    );
                }
                declared_env.insert(env_var.key.clone());
            }

            // Check run commands for secret references
            if let Some(run) = &step.run {
                for cap in secret_pattern.captures_iter(run) {
                    let secret_name = &cap[1];
                    let (line, col) = pipeline.step_line(&job.id, step_index, "run");
                    issues.push(Issue::for_job_with_code(
                        Severity::Info,
                        &format!("Job '{}' uses secret: {}", job.id, secret_name),
                        &job.id,
                        line,
                        col,
                        Some("Ensure this secret is configured in repository settings".to_string()),
                        rule_codes::SECRET_REFERENCE,
                    ));
                }

                for cap in env_pattern.captures_iter(run) {
                    let env_name = &cap[1];
                    if !env_names_unreadable
                        && !declared_env.contains(env_name)
                        && undeclared.insert(env_name.to_string())
                    {
                        let (line, col) = pipeline.step_line(&job.id, step_index, "run");
                        issues.push(Issue::for_job_with_code(
                            Severity::Warning,
                            &format!(
                                "Job '{}' references undeclared env var: {}",
                                job.id, env_name
                            ),
                            &job.id,
                            line,
                            col,
                            Some(format!("Declare '{}' in env section", env_name)),
                            rule_codes::UNDECLARED_ENV_VAR,
                        ));
                    }
                }
            }

            // Action inputs (`with:`) often hold credentials, e.g. `password:` of a login action. Only the
            // learned policy looks at them: the old heuristic would flag far too many ordinary inputs.
            if use_ml {
                if let Some(serde_yaml::Value::Mapping(inputs)) = &step.with_inputs {
                    for (k, v) in inputs {
                        let (Some(k), Some(v)) = (k.as_str(), v.as_str()) else {
                            continue;
                        };
                        if let Some(verdict) = hardcoded_secret_verdict(k, v, "with", true) {
                            let (line, col) =
                                pipeline.step_entry_line(&job.id, step_index, "with", k);
                            issues.push(Issue::for_job_with_code(
                                Severity::Warning,
                                &format!(
                                    "Job '{}' step input '{}' may contain a hardcoded secret{}",
                                    job.id,
                                    k,
                                    score_note(&verdict)
                                ),
                                &job.id,
                                line,
                                col,
                                Some("Pass credentials with ${{ secrets.NAME }} instead of writing them in the workflow".to_string()),
                                rule_codes::HARDCODED_SECRET,
                            ).with_ml_score(verdict.deciding_score()));
                        }
                    }
                }
            }

            // Check 'with:' input blocks for secret references
            if let Some(with_val) = &step.with_inputs {
                scan_yaml_for_secrets(
                    with_val,
                    &job.id,
                    step_index,
                    secret_pattern,
                    env_pattern,
                    &declared_env,
                    &mut undeclared,
                    !env_names_unreadable,
                    pipeline,
                    &mut issues,
                );
            }

            // Variables this step writes to $GITHUB_ENV are visible to the steps after it, not to itself.
            if let Some(run) = &step.run {
                let (written, unreadable) = github_env_writes(run);
                declared_env.extend(written);
                env_names_unreadable |= unreadable;
            }
        }
    }

    Ok(issues)
}

/// The variable names a `run:` script writes to the `$GITHUB_ENV` file (visible to later steps as
/// `${{ env.NAME }}`), and whether it also writes names that cannot be read from the text (`cat file >>
/// $GITHUB_ENV`, `tee`, PowerShell). Handles `echo "NAME=v"`, `printf 'NAME=%s\n' v` and the multi-line
/// `echo "NAME<<EOF"` form, with the usual quoting of the file variable.
fn github_env_writes(script: &str) -> (Vec<String>, bool) {
    static REDIRECT: OnceLock<Regex> = OnceLock::new();
    static NAME: OnceLock<Regex> = OnceLock::new();
    let redirect = REDIRECT.get_or_init(|| {
        Regex::new(r#"^\s*(?:echo|printf)\s+(.*?)\s*>>\s*["']?\$\{?GITHUB_ENV\}?["']?\s*$"#)
            .expect("valid regex")
    });
    let name = NAME.get_or_init(|| {
        Regex::new(r#"^(?:-[A-Za-z]+\s+)*["']?([A-Za-z_][A-Za-z0-9_]*)(?:=|(<<)\s*([A-Za-z_][A-Za-z0-9_]*)?)"#)
            .expect("valid regex")
    });

    let mut names = Vec::new();
    let mut unreadable = false;
    let mut delimiter: Option<String> = None;
    for line in script.lines() {
        if !line.contains("GITHUB_ENV") || line.trim_start().starts_with('#') {
            continue;
        }
        let Some(c) = redirect.captures(line) else {
            unreadable = true;
            continue;
        };
        let args = c[1].trim();
        if let Some(end) = &delimiter {
            // inside a multi-line value: only the closing delimiter matters
            if args.trim_matches(|ch| ch == '"' || ch == '\'') == end {
                delimiter = None;
            }
            continue;
        }
        match name.captures(args) {
            Some(n) => {
                names.push(n[1].to_string());
                if n.get(2).is_some() {
                    match n.get(3) {
                        Some(d) => delimiter = Some(d.as_str().to_string()),
                        None => unreadable = true,
                    }
                }
            }
            None => unreadable = true,
        }
    }
    (names, unreadable)
}

/// Recursively scan a YAML value for secret patterns
#[allow(clippy::too_many_arguments)]
fn scan_yaml_for_secrets(
    val: &serde_yaml::Value,
    job_id: &str,
    step_index: usize,
    secret_pattern: &Regex,
    env_pattern: &Regex,
    declared_env: &HashSet<String>,
    undeclared: &mut HashSet<String>,
    check_env: bool,
    pipeline: &Pipeline,
    issues: &mut Vec<Issue>,
) {
    match val {
        serde_yaml::Value::String(s) => {
            for cap in secret_pattern.captures_iter(s) {
                let secret_name = &cap[1];
                let (line, col) = pipeline.step_line(job_id, step_index, "with");
                issues.push(Issue::for_job_with_code(
                    Severity::Info,
                    &format!("Job '{}' uses secret: {}", job_id, secret_name),
                    job_id,
                    line,
                    col,
                    Some("Ensure this secret is configured in repository settings".to_string()),
                    rule_codes::SECRET_REFERENCE,
                ));
            }
            for cap in env_pattern.captures_iter(s) {
                let env_name = &cap[1];
                if check_env
                    && !declared_env.contains(env_name)
                    && undeclared.insert(env_name.to_string())
                {
                    let (line, col) = pipeline.step_line(job_id, step_index, "with");
                    issues.push(Issue::for_job_with_code(
                        Severity::Warning,
                        &format!(
                            "Job '{}' references undeclared env var: {}",
                            job_id, env_name
                        ),
                        job_id,
                        line,
                        col,
                        Some(format!("Declare '{}' in env section", env_name)),
                        rule_codes::UNDECLARED_ENV_VAR,
                    ));
                }
            }
        }
        serde_yaml::Value::Mapping(m) => {
            for (_k, v) in m {
                scan_yaml_for_secrets(
                    v,
                    job_id,
                    step_index,
                    secret_pattern,
                    env_pattern,
                    declared_env,
                    undeclared,
                    check_env,
                    pipeline,
                    issues,
                );
            }
        }
        serde_yaml::Value::Sequence(seq) => {
            for item in seq {
                scan_yaml_for_secrets(
                    item,
                    job_id,
                    step_index,
                    secret_pattern,
                    env_pattern,
                    declared_env,
                    undeclared,
                    check_env,
                    pipeline,
                    issues,
                );
            }
        }
        _ => {}
    }
}

/// Check if a key-value pair looks like it might be a hardcoded secret
/// Values that cannot be a hardcoded credential, decided by exact rules: empty, a `${{ ... }}` reference,
/// a boolean/null word, a number, a version such as `v1.2.3` or `20.11-rc1`, a relative path, text that
/// contains whitespace or starts with a dash (flags, globs, regexes, config snippets), or a database address whose
/// password is only a variable.
/// Applied before the learned scorer so the network only judges values that could really be secrets.
pub fn clearly_not_secret(key: &str, value: &str) -> bool {
    exact_skip_reason(key, value).is_some()
}

/// Why the exact rules rule `value` out as a credential, as a short machine-readable code, or `None` when the value
/// has to be judged by the learned scorer. Codes: `empty`, `reference`, `word`, `number`, `version`, `path`, `text`,
/// `pattern`, `variable`, `public`, `descriptive`, `fingerprint`.
pub fn exact_skip_reason(key: &str, value: &str) -> Option<&'static str> {
    let v = value.trim();
    if v.is_empty() {
        return Some("empty");
    }
    if v.contains("${{") {
        return Some("reference");
    }
    if matches!(
        v.to_ascii_lowercase().as_str(),
        "true" | "false" | "yes" | "no" | "on" | "off" | "null" | "none" | "~"
    ) {
        return Some("word");
    }
    if v.parse::<f64>().is_ok() {
        return Some("number");
    }
    if is_version(v) {
        return Some("version");
    }
    if v.starts_with("./") || v.starts_with("../") || v.starts_with("~/") {
        return Some("path");
    }
    // Command-line flags, globs, regexes and config snippets: multi-word text or a leading dash. Credentials have
    // neither; PEM private keys and Basic/Bearer headers are the exceptions.
    let credential_header = ["-----BEGIN", "Basic ", "Bearer ", "token "]
        .iter()
        .any(|h| v.starts_with(h));
    if !credential_header && (v.chars().any(char::is_whitespace) || v.starts_with('-')) {
        return Some("text");
    }
    if is_pattern(v) {
        return Some("pattern");
    }
    if is_database_address_with_variable_password(v) {
        return Some("variable");
    }
    if is_public_by_form(key, v) {
        return Some("public");
    }
    if names_something_public(key) || (is_descriptive_key(key) && looks_like_a_name(v)) {
        return Some("descriptive");
    }
    is_digest_under_digest_key(key, v).then_some("fingerprint")
}

/// Words that make a key hold something secret.
const SECRETISH: [&str; 13] = [
    "token",
    "secret",
    "password",
    "passwd",
    "pwd",
    "passphrase",
    "key",
    "credential",
    "credentials",
    "auth",
    "cert",
    "private",
    "salt",
];

/// A regular expression anchored with `^` (build-target selectors such as `^vexpress|^qemu`): only letters, digits and
/// regex punctuation, which a password or token rarely is. Found by reading false alarms on GitLab CI files.
fn is_pattern(v: &str) -> bool {
    v.starts_with('^')
        && v.len() > 2
        && v.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    '^' | '$' | '|' | '.' | '*' | '+' | '?' | '(' | ')' | '\\' | '_' | '-'
                )
        })
}

/// A database address whose password is only a variable (`mysql://app:$DB_PASSWORD@db/app`) has no password to leak.
/// A literal password, a long token in the username place, a literal secret parameter (`?password=`, `;password=`) or
/// a second address in the same value is judged as before. The path is not looked at. Found by reading false alarms on
/// GitLab CI files.
fn is_database_address_with_variable_password(v: &str) -> bool {
    const DATABASES: [&str; 11] = [
        "mysql",
        "mariadb",
        "postgres",
        "postgresql",
        "mongodb",
        "redis",
        "rediss",
        "sqlserver",
        "mssql",
        "clickhouse",
        "cockroachdb",
    ];
    let Some((scheme, rest)) = v.split_once("://") else {
        return false;
    };
    // `jdbc:postgresql`, `postgresql+psycopg2` and `mongodb+srv` name the same databases
    let scheme = scheme.to_ascii_lowercase();
    let scheme = scheme.strip_prefix("jdbc:").unwrap_or(&scheme);
    if !DATABASES.contains(&scheme.split('+').next().unwrap_or("")) {
        return false;
    }
    // a second address in the same value could carry a literal password
    if rest.contains("://") {
        return false;
    }
    let authority = rest.split(['/', '?', '#', ';']).next().unwrap_or("");
    let userinfo = authority
        .rsplit_once('@')
        .and_then(|(userinfo, _host)| userinfo.split_once(':'));
    // the username must be a variable or a name: a long token there is still judged
    if !userinfo.is_some_and(|(user, password)| {
        is_variable(password) && (is_variable(user) || looks_like_a_name(user))
    }) {
        return false;
    }
    rest[authority.len()..]
        .split(['/', '?', '&', ';', '#'])
        .filter_map(|pair| pair.split_once('='))
        .all(|(name, value)| {
            let name = name.to_ascii_lowercase();
            is_variable(value)
                || !["pass", "pwd", "secret", "token", "key"]
                    .iter()
                    .any(|w| name.contains(w))
        })
}

/// `$NAME` or `${name}` and nothing else; a name does not start with a digit. Without braces it must be in capitals, as
/// CI variables are written, so that a password such as `$ecret99` is not taken for one.
fn is_variable(s: &str) -> bool {
    let braced = s.strip_prefix("${").and_then(|r| r.strip_suffix('}'));
    let Some(name) = braced.or_else(|| s.strip_prefix('$')) else {
        return false;
    };
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| {
            c.is_ascii_digit()
                || c == '_'
                || c.is_ascii_uppercase()
                || (braced.is_some() && c.is_ascii_lowercase())
        })
}

/// Values that are public by their form: an Ethereum address (`0x` and exactly 40 hex digits; a private key has 64), a
/// Windows path (`C:\...`), and a web address with no user:password and no query string (a download link, not a
/// credentialed URL).
fn is_public_by_form(key: &str, v: &str) -> bool {
    let hex40 =
        v.len() == 42 && v.starts_with("0x") && v[2..].chars().all(|c| c.is_ascii_hexdigit());
    let windows_path = {
        let b = v.as_bytes();
        b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
    };
    // A webhook URL is a secret even without user:password (the token is in the path), so a link is only taken for a
    // plain link when its key names one and no chunk of it is long enough to be a token.
    let plain_url = names_a_link(key)
        && ["http://", "https://"].iter().any(|scheme| {
            v.strip_prefix(scheme).is_some_and(|rest| {
                let authority = rest.split('/').next().unwrap_or("");
                !authority.contains('@')
                    && !rest.contains('?')
                    && !rest.contains('#')
                    && rest
                        .split(['/', '.', '-', '_'])
                        .all(|chunk| chunk.len() <= 20)
            })
        });
    hex40 || windows_path || plain_url
}

/// A key that names a link or download (`JDK_URL`, `DOWNLOAD_LINK`) and no secret word (`WEBHOOK_URL` is a secret).
fn names_a_link(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words
        .iter()
        .any(|w| matches!(*w, "url" | "uri" | "link" | "download"))
        && !words
            .iter()
            .any(|w| SECRETISH.contains(w) || matches!(*w, "webhook" | "hook"))
}

/// A key whose name says the value is meant to be public (`NEXT_PUBLIC_...`, `JWT_PUBLIC_KEY`, a Stripe or Clerk
/// "publishable" key) and that names no secret word besides `key`.
fn names_something_public(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().any(|w| matches!(*w, "public" | "publishable"))
        && !words.iter().any(|w| SECRETISH.contains(w) && *w != "key")
}

/// A value made of short chunks joined by `-`, `_`, `/`, `.` or `:`, like `MOODLE_405_STABLE`, `BSD-3-Clause` or
/// `owner/repo`. A provider token is one long chunk (`ghp_` plus 36 characters), so it is never taken for a name.
fn looks_like_a_name(v: &str) -> bool {
    v.len() <= 64
        && v.split(['-', '_', '/', '.', ':'])
            .all(|chunk| chunk.len() <= 20 && chunk.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// A key that names a descriptive setting, such as `MOODLE_BRANCH`, `GITHUB_REPOSITORY`, `LICENSE_FILE` or
/// `X_AMZ_ALGORITHM`: its value is a branch, a repository, a licence id or an algorithm name, never a credential. Found
/// by reading the false alarms on 1,800 GitLab CI and CircleCI files (ml/README.md, M1b). A key that also names a secret
/// (`LICENSE_KEY`, `BRANCH_TOKEN`) is not skipped.
fn is_descriptive_key(key: &str) -> bool {
    const DESCRIPTIVE: [&str; 9] = [
        "uuid",
        "address",
        "branch",
        "license",
        "licence",
        "algorithm",
        "repository",
        "platform",
        "architecture",
    ];
    let lower = key.to_ascii_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().any(|w| DESCRIPTIVE.contains(w)) && !words.iter().any(|w| SECRETISH.contains(w))
}

/// A git object id or checksum (all hex, 32/40/56/64/96/128 chars) under a key that names a hash, such as
/// `COMMIT`, `GITLEAKS_SHA256`, `GPG_FINGERPRINT` or `rev`. Such values identify content; they do not grant access.
fn is_digest_under_digest_key(key: &str, v: &str) -> bool {
    let hashy_key = key
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| {
            // `sha`, `sha256`, `shasum`, `sha256sum`, `shas`; not `shared` or `shard`
            w.strip_prefix("sha").is_some_and(|rest| {
                matches!(
                    rest.trim_start_matches(|c: char| c.is_ascii_digit()),
                    "" | "s" | "sum" | "sums"
                )
            }) || w.starts_with("commit")
                || w.starts_with("hash")
                || w.starts_with("digest")
                || w.starts_with("checksum")
                || w.starts_with("fingerprint")
                || w == "ref"
                || w == "rev"
                || w == "revision"
                || w == "tree"
        });
    // SSH fingerprints are written as colon-separated hex (`89:9b:ce:...`); drop the colons under a fingerprint key.
    let fingerprint_key = key
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w.starts_with("fingerprint"));
    let digits: String = if fingerprint_key {
        v.chars().filter(|c| *c != ':').collect()
    } else {
        v.to_string()
    };
    hashy_key
        && matches!(digits.len(), 32 | 40 | 56 | 64 | 96 | 128)
        && digits.chars().all(|c| c.is_ascii_hexdigit())
}

fn is_version(v: &str) -> bool {
    let v = v.strip_prefix('v').unwrap_or(v);
    let (core, rest) = match v.find(['-', '+']) {
        Some(i) => v.split_at(i),
        None => (v, ""),
    };
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() >= 2
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'))
        // A pre-release or build tag is made of short pieces (`rc1`, `20191109021931`, `daa7c04131f5`). A piece
        // longer than 20 characters is token-sized: `v1.0-<24 hex>-<146 hex>` is a key, not a version.
        && rest
            .split(['.', '_', '-', '+'])
            .all(|piece| piece.len() <= 20)
}

pub fn is_potential_secret(key: &str, value: &str) -> bool {
    // Skip GitHub Actions secret references — these are the correct way to use secrets
    if value.contains("${{ secrets.") || value.contains("${{secrets.") {
        return false;
    }

    let lower_key = key.to_lowercase();
    let lower_val = value.to_lowercase();

    // Check if the key name suggests it's a secret
    for pattern in SECRET_VALUE_PATTERNS {
        if lower_key.contains(pattern) {
            // If the key is suspicious, any non-empty value that isn't a reference is suspect
            return !value.trim().is_empty();
        }
    }

    // Check if the value contains suspicious patterns
    for pattern in SECRET_VALUE_PATTERNS {
        if lower_val.contains(pattern) {
            return true;
        }
    }

    // Check if value looks like a key/token (long alphanumeric string)
    if value.len() > 20
        && value
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
    {
        return true;
    }

    // Check for base64-like strings that might be encoded secrets
    if value.len() > 40
        && value
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '/' || c == '=')
    {
        return true;
    }

    false
}

/// Whether a `ref:` or `repository:` value of `actions/checkout` names the pull request's own code: its head commit
/// or branch, its merge commit, its fork, or a `refs/pull/...` ref. An expression this cannot see through (a value
/// copied into `env:` first, say) is not recognised.
fn names_pr_head(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    [
        "github.event.pull_request.head",
        "github.head_ref",
        "github.event.pull_request.merge_commit_sha",
        "refs/pull/",
    ]
    .iter()
    .any(|pattern| value.contains(pattern))
}

/// Check for `on: pull_request_target` combined with a checkout of the pull request's code (security risk)
fn check_pull_request_target(pipeline: &Pipeline, issues: &mut Vec<Issue>) {
    let source = &pipeline.source;

    // Detect pull_request_target trigger
    let has_pr_target = source.contains("pull_request_target");
    if !has_pr_target {
        return;
    }

    // A checkout with no `ref:` gets the base branch, which is trusted code. A checkout that fetches the pull
    // request's own code (its head, its merge commit or its fork) brings untrusted code into a job that has the
    // base repository's secrets and a token that can write, and any later step can run it.
    let mut has_pr_head_checkout = false;
    for job in &pipeline.jobs {
        for (step_index, step) in job.steps.iter().enumerate() {
            let Some(uses) = &step.uses else { continue };
            if !uses.starts_with("actions/checkout") {
                continue;
            }
            let names_pr_code = ["ref", "repository"].iter().any(|key| {
                step.with_inputs
                    .as_ref()
                    .and_then(|inputs| inputs.get(*key))
                    .and_then(|value| value.as_str())
                    .is_some_and(names_pr_head)
            });
            if names_pr_code {
                has_pr_head_checkout = true;
                let (line, col) = pipeline.step_line(&job.id, step_index, "uses");
                issues.push(Issue::for_job_with_code(
                    Severity::Warning,
                    &format!(
                        "Job '{}' checks out the pull request's code in a pull_request_target workflow",
                        job.id
                    ),
                    &job.id,
                    line,
                    col,
                    Some(
                        "pull_request_target runs with the base repository's secrets and a token that can write, \
                         so code from the pull request must not be checked out and run there. Build and test pull \
                         request code with the 'pull_request' trigger instead, or leave 'ref:' and 'repository:' \
                         off so the checkout stays on the base branch, and run the pull request's code in a \
                         separate workflow that has no secrets."
                            .to_string(),
                    ),
                    rule_codes::PR_TARGET_INSECURE,
                ));
            }
        }
    }

    // General warning about pull_request_target if no specific checkout issue was flagged
    if !has_pr_head_checkout {
        // Check if there's any checkout at all
        let has_any_checkout = pipeline.jobs.iter().any(|job| {
            job.steps.iter().any(|s| {
                s.uses
                    .as_deref()
                    .is_some_and(|u| u.starts_with("actions/checkout"))
            })
        });
        if !has_any_checkout {
            let (line, col) = pipeline.find_line("pull_request_target");
            issues.push(Issue::with_code(
                Severity::Warning,
                "Workflow uses 'pull_request_target' trigger — ensure secrets are not exposed to untrusted code",
                Some(
                    "pull_request_target runs with the base branch's secrets. \
                     Review all steps to ensure they cannot be manipulated by the PR author."
                        .to_string(),
                ),
                rule_codes::PR_TARGET_INSECURE,
            ));
            let _ = (line, col);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_secret_wrapped_or_encoded_is_found_and_said_to_be() {
        // a made-up token, and the same one in base64
        let token = "Xk93jD02mZq81LpW7vRt5Qa";
        let wrapped = "WGs5M2pEMDJtWnE4MUxwVzd2UnQ1UWE=";
        for value in [
            wrapped.to_string(),
            format!("{{\"token\": \"{wrapped}\"}}"),
            format!("Bearer {wrapped}"),
        ] {
            let e = super::explain_value("DEPLOY_PASSWORD", &value, "env-job", true);
            assert!(e.flagged, "{value}");
            let v = super::hardcoded_secret_verdict("DEPLOY_PASSWORD", &value, "env-job", true);
            assert!(v.is_some(), "{value}");
        }
        // JSON with a space is skipped as written by the exact rules, so only reading inside can find it
        let json = format!("{{\"token\": \"{wrapped}\"}}");
        let e = super::explain_value("DEPLOY_PASSWORD", &json, "env-job", true);
        assert_eq!(e.path, "wrapped");
        let v = super::hardcoded_secret_verdict("DEPLOY_PASSWORD", &json, "env-job", true).unwrap();
        assert!(v.wrapped && super::score_note(&v).contains("found inside"));
        assert_ne!(
            super::judged_value("DEPLOY_PASSWORD", &json, "env-job"),
            json
        );
        // a plain alarm is not called wrapped
        let v = super::hardcoded_secret_verdict("DEPLOY_PASSWORD", token, "env-job", true).unwrap();
        assert!(!v.wrapped);
    }

    #[test]
    fn a_reference_inside_a_wrapper_is_still_a_reference() {
        for value in [
            "Server=db;User=app;Password=${{ secrets.DB }};",
            "https://deploy:${{ secrets.TOKEN }}@git.example.com/app.git",
            "\"${{ secrets.TOKEN }}\"",
        ] {
            assert!(
                super::hardcoded_secret_verdict("DEPLOY_PASSWORD", value, "env-job", true)
                    .is_none(),
                "{value}"
            );
        }
    }

    #[test]
    fn patterns_addresses_urls_and_public_keys_are_not_credentials() {
        for (key, value, code) in [
            ("BUILDMAN", "^vexpress|^qemu", "pattern"),
            (
                "FEE_CLAIMER_ADDRESS",
                "0x3b4d1d41a1f2c5b0a8ba3c0a7a1f0e2d4c6b8a90",
                "public",
            ),
            ("PYTHON_BIN", "C:\\Python39\\python.exe", "public"),
            (
                "JDK_URL",
                "https://example.com/downloads/jdk-17.tar.gz",
                "public",
            ),
            (
                "NEXT_PUBLIC_CLERK_PUBLISHABLE_KEY",
                "pk_test_Y2xlcmsuZXhhbXBsZS5jb20k",
                "descriptive",
            ),
            (
                "JWT_PUBLIC_KEY",
                "RmFrZVB1YmxpY0tleUJhc2U2NA==",
                "descriptive",
            ),
            ("PROJECT_UUID", "pr-1b2c3d4e5f6071829", "descriptive"),
        ] {
            assert_eq!(exact_skip_reason(key, value), Some(code), "{key}");
        }
        // the same shapes with something secret in them are still judged by the model
        for (key, value) in [
            ("DEPLOY_PASSWORD", "^Qw8!Lm3Zx7#Kp2"),
            (
                "ETH_PRIVATE_KEY",
                "0x4c0883a69102937d6231471b5dbb6204fe5129617082792ae468d01a3f362318",
            ),
            (
                "REGISTRY_URL",
                "https://admin:S3cretPass99@registry.example.com/v2/",
            ),
            (
                "DOWNLOAD_URL",
                "https://example.com/get?token=Qw8Lm3Zx7Kp2Vr9TnB4cHj6Y",
            ),
            ("PUBLIC_API_TOKEN", "Qw8Lm3Zx7Kp2Vr9TnB4cHj6Y"),
            (
                "SLACK_WEBHOOK_URL",
                "https://example.com/hook/Qw8Lm3Zx7Kp2Vr9TnB4cHj6Y",
            ),
            (
                "NOTIFY_URL",
                "https://example.com/hook/Qw8Lm3Zx7Kp2Vr9TnB4cHj6Y",
            ),
            (
                "JWT_PRIVATE_KEY",
                "RmFrZVByaXZhdGVLZXlCYXNlNjRSbUZyWlZCeWFYWmhkR1ZMWlhs",
            ),
        ] {
            assert!(
                exact_skip_reason(key, value).is_none(),
                "{key}: {:?}",
                exact_skip_reason(key, value)
            );
        }
    }

    #[test]
    fn a_bare_uuid_or_hex_value_is_a_secret_only_under_a_credential_named_key() {
        let uuid = "3f9a1c2e-7b4d-4e8a-9c1f-5d2b6a7e8f90";
        let upper = uuid.to_uppercase();
        let braced = format!("{{{upper}}}");
        let hex32 = "4c1e9a7b3d5f8026a1c3e5b7d9f02468";
        let hex60 = "4c1e9a7b3d5f8026a1c3e5b7d9f0246813579bdf0a2c4e6f8b1d3f5a7c9e";
        for (key, value) in [
            ("CODECOV_TOKEN", uuid),
            ("codecov-token", upper.as_str()),
            ("DB_PASSWORD", braced.as_str()),
            ("COMPOSER_PACKAGIST_TOKEN", hex60),
            ("HEROKU_API_KEY", uuid),
            ("APP_CLIENT_SECRET", hex32),
            ("BOT_APP_PRIVATE_KEY", hex32),
        ] {
            assert!(is_keyed_secret(key, value), "{key}");
            assert!(explain_value(key, value, "env-step", true).flagged, "{key}");
            assert!(
                hardcoded_secret_verdict(key, value, "env-step", true).is_some(),
                "{key}"
            );
        }
        for (key, value) in [
            ("TENANT_ID", uuid),
            ("CC_TEST_REPORTER_ID", hex60),
            ("CACHE_KEY", hex32),
            ("shared-key", hex32),
            ("ORCA_DIAGNOSTICS_TOKEN_URL", uuid),
            ("PR_AUTHOR", uuid),
            ("GH_AW_SECRET_NAMES", hex32),
            ("APP_STORE_CONNECT_API_KEY_ID", uuid),
            // not only a UUID or only hex
            ("CODECOV_TOKEN", "3f9a1c2e-7b4d-4e8a-9c1f"),
            ("CODECOV_TOKEN", "4c1e9a7b3d5f8026a1c3e5b7d9f0246"),
            (
                "CODECOV_TOKEN",
                "token-3f9a1c2e-7b4d-4e8a-9c1f-5d2b6a7e8f90",
            ),
            ("CODECOV_TOKEN", "${{ secrets.CODECOV_TOKEN }}"),
        ] {
            assert!(!is_keyed_secret(key, value), "{key}: {value}");
        }
        // a hash under a key that names a hash is still skipped before the rule is asked
        assert!(!explain_value("TOKEN_SHA256", hex60, "env-step", true).flagged);
    }

    #[test]
    fn an_alarm_from_the_key_rule_alone_says_so_in_its_message() {
        // Whatever the models score, the verdict and the explanation must agree on which alarms the key rule raised.
        let mut by_rule = 0;
        for n in 0..40u32 {
            let uuid = format!(
                "{:08x}-4c1d-4e2f-9a3b-{:012x}",
                n.wrapping_mul(2_654_435_761),
                u64::from(n) * 97 + 5
            );
            let v =
                hardcoded_secret_verdict("CODECOV_TOKEN", &uuid, "env-job", true).expect("flagged");
            let path = explain_value("CODECOV_TOKEN", &uuid, "env-job", true).path;
            assert_eq!(v.keyed, path == "keyed", "{uuid}: {path}");
            by_rule += usize::from(v.keyed);
        }
        assert!(
            by_rule > 0,
            "the models flag every one of these on their own, so this test checks nothing"
        );
        let note = score_note(&Verdict {
            ml_score: Some(0.03),
            wrapped: false,
            keyed: true,
        });
        assert_eq!(
            note,
            " (the name says it is a credential and the value is a bare ID or hex string; learned detector score 0.03)"
        );
        let plain = score_note(&Verdict {
            ml_score: Some(0.91),
            wrapped: false,
            keyed: false,
        });
        assert_eq!(plain, " (learned detector score 0.91)");
    }

    #[test]
    fn the_key_rule_judges_only_the_value_as_written() {
        let id = "3f9a1c7e-5b2d-4e8f-9a6c-0d1e2f3a4b5c";
        // an ID inside JSON or a URL is not the credential the outer name speaks of
        let json = format!(
            r#"{{"clientId":"{id}","tenantId":"{id}","clientSecret":"${{{{ secrets.AZURE_CLIENT_SECRET }}}}"}}"#
        );
        for (key, value) in [
            ("AZURE_CREDENTIALS", json),
            (
                "AUTH_SERVER",
                format!("https://login.example.com/authorize?client_id={id}"),
            ),
        ] {
            let v = hardcoded_secret_verdict(key, &value, "env-job", true);
            assert!(v.as_ref().is_none_or(|v| !v.keyed), "{key}");
            assert_ne!(
                explain_value(key, &value, "env-job", true).path,
                "keyed",
                "{key}"
            );
        }
        // spaces and line ends around the value do not hide it (a YAML block scalar ends with a line end)
        assert!(is_keyed_secret("CODECOV_TOKEN", &format!("{id}\n")));
        assert!(is_keyed_secret("CODECOV_TOKEN", &format!("  {id}")));
    }

    #[test]
    fn a_placeholder_is_not_a_keyed_secret() {
        for value in [
            "00000000-0000-0000-0000-000000000000",
            "ffffffffffffffffffffffffffffffff",
            "0000000000000000000000000000000000000001",
        ] {
            assert!(!is_keyed_secret("CODECOV_TOKEN", value), "{value}");
        }
        assert!(is_keyed_secret(
            "CODECOV_TOKEN",
            "0123456789abcdef0123456789abcdef"
        ));
    }

    #[test]
    fn an_alarm_from_the_key_rule_alone_carries_no_score_for_ranking() {
        let keyed = Verdict {
            ml_score: Some(0.06),
            wrapped: false,
            keyed: true,
        };
        assert_eq!(keyed.deciding_score(), None);
        let scored = Verdict {
            ml_score: Some(0.91),
            wrapped: false,
            keyed: false,
        };
        assert_eq!(scored.deciding_score(), Some(0.91));
    }

    #[test]
    fn a_key_that_only_starts_like_sha_does_not_name_a_hash() {
        let hex = "9f2c4e6a8b0d1f3a5c7e9b1d3f5a7c9e0b2d4f6a8c0e1a3b5d7f9c1e3a5b7d9f";
        for key in ["SHARED_SECRET", "SHARD_KEY", "SHADOW_KEY"] {
            assert_ne!(exact_skip_reason(key, hex), Some("fingerprint"), "{key}");
        }
        for key in [
            "SHA",
            "GITLEAKS_SHA256",
            "sha512",
            "SHASUM",
            "SHAS",
            "COMMIT_SHA1",
        ] {
            assert_eq!(exact_skip_reason(key, hex), Some("fingerprint"), "{key}");
        }
    }

    #[test]
    fn credential_named_keys_match_the_training_generator() {
        // Expected answers come from `SECRETISH` and `NONCRED_KEY` in ml/secrets/gen_data.py, on real key names.
        let uuid = "3f9a1c2e-7b4d-4e8a-9c1f-5d2b6a7e8f90";
        for key in [
            "ISSUE_DUPLICATE_SEARCH_API_KEY",
            "OPENCLAW_LIVE_R2_SECRET_ACCESS_KEY",
            "SECRET_COPILOT_PAT_5",
            "FEISHU_APP_SECRET",
            "APPLE_API_KEY_P8",
            "github_pr_approver_token",
            "OD_EXACT_ED25519_PRIVATE_KEY_NEXT",
            "claude_code_oauth_token",
            "exclude-visual-studio-code-credential",
            "PROXY_PASSWORD",
            "HAS_CN_API_KEY",
            "GITHUB_PAT",
            "apikey",
        ] {
            assert!(is_keyed_secret(key, uuid), "{key}");
        }
        for key in [
            "APP_STORE_CONNECT_API_KEY_ID",
            "NEXTAUTH_URL",
            "GIT_AUTHOR_EMAIL",
            "GH_AW_ENGINE_SECRET_FAILURE_MESSAGE",
            "REVIEWDOG_GITHUB_API_TOKEN",
            "CLAWHUB_AUTHORIZATION_OUTCOME",
            "SECRET_ASPNETCORE_DOCS_BOT_CLIENT_ID",
            "comment-author",
            "POSTHOG_CLI_PROJECT_ID",
            "DIGEST_DIR",
            "PYTHONIOENCODING",
            "ALLURE_LAUNCH_TAGS",
            "REGISTRY_URL",
            "LINEAR_LABEL_ID",
            "PATH",
            "UPDATE_PATCH",
        ] {
            assert!(!is_keyed_secret(key, uuid), "{key}");
        }
    }

    #[test]
    fn a_long_token_after_a_version_prefix_is_not_a_version() {
        // The layout of a Cloudflare Origin CA key: `v1.0-`, 24 hex characters, `-`, 146 hex characters.
        let key_shaped = format!("v1.0-{}-{}", "ab12".repeat(6), "9f".repeat(73));
        assert_eq!(
            exact_skip_reason("CLOUDFLARE_TOKEN", &key_shaped),
            None,
            "a 176-character key must reach the scorer"
        );
        assert_eq!(
            exact_skip_reason("TOKEN", &format!("1.0+{}", "c3d4".repeat(6))),
            None
        );
        for version in [
            "1.2.3-rc1",
            "v2.0.0-beta.1+build5",
            "20.11-rc1",
            "v1.2.3-14-g2414721",
            "v0.0.0-20191109021931-daa7c04131f5",
        ] {
            assert_eq!(
                exact_skip_reason("TOOL_VERSION", version),
                Some("version"),
                "{version}"
            );
        }
    }

    #[test]
    fn a_database_address_with_a_variable_password_holds_no_credential() {
        for (key, value) in [
            ("DATABASE_URL", "mysql://app:$DB_PASSWORD@db:3306/app"),
            (
                "TESTS_DATABASE_URL",
                "mysql://$DB_USER:$DB_PASSWORD@mysql/app?server_version=8.0",
            ),
            (
                "DATABASE_URL",
                "postgresql+psycopg2://app:${DB_PASSWORD}@db/app",
            ),
            (
                "SPRING_DATASOURCE_URL",
                "jdbc:postgresql://app:${db_password}@db:5432/app",
            ),
            ("REDIS_URL", "redis://:$REDIS_PASSWORD@redis:6379/0"),
        ] {
            assert_eq!(exact_skip_reason(key, value), Some("variable"), "{value}");
            // nothing inside it raises the alarm either
            let seen = explain_value(key, value, "env", true);
            assert!(!seen.flagged, "{value}: {}", seen.path);
        }
        // anything literal is judged as before
        for value in [
            "mysql://app:Qw8Lm3Zx7Kp2Vr9T@db/app",
            "mysql://app:$ecretPass99@db/app",
            "mysql://app:${DB_PASSWORD:-Qw8Lm3Zx7Kp2}@db/app",
            "mysql://app:$DB_PASSWORD-Qw8Lm3Zx7@db/app",
            "mysql://app:$DB_PASSWORD@db/app?password=Qw8Lm3Zx7Kp2Vr9T",
            "https://app:$TOKEN@example.com/hook/Qw8Lm3Zx7Kp2Vr9TnB4cHj6Y",
            "jdbc:sqlserver://app:$DB_PASSWORD@db;password=Qw8Lm3Zx7Kp2Vr9T",
            "mysql://app:$DB_PASSWORD@db,mysql://app:Qw8Lm3Zx7Kp2Vr9T@replica/app",
            "mysql://app:$9QW8LM3ZX7KP2@db/app",
            "redis://Qw8Lm3Zx7Kp2Vr9TnB4cHj6YzA1:$REDIS_PASSWORD@cache:6379/0",
        ] {
            assert_ne!(
                exact_skip_reason("DATABASE_URL", value),
                Some("variable"),
                "{value}"
            );
        }
    }

    #[test]
    fn descriptive_keys_hold_names_not_credentials() {
        for (key, value) in [
            ("MOODLE_BRANCH", "MOODLE_405_STABLE"),
            ("GITHUB_REPOSITORY", "adorsys/XS2A-Sandbox"),
            ("LICENSE_FILE", "BSD-3-Clause"),
            ("X_AMZ_ALGORITHM", "AWS4-HMAC-SHA256"),
            ("target_platform", "linux-amd64-musl"),
        ] {
            assert_eq!(exact_skip_reason(key, value), Some("descriptive"), "{key}");
        }
        // a provider token is still judged by the model, whatever the key is called
        for (key, value) in [
            ("REPOSITORY", "ghp_aB3dE9xYz1aB3dE9xYz1aB3dE9xYz1aB3dE9"),
            (
                "GITHUB_REPOSITORY",
                "AIzaSyD4Lm2Kp7vR4tYw8NcB3hJfQ8dL5RsT9xA",
            ),
        ] {
            assert_ne!(exact_skip_reason(key, value), Some("descriptive"), "{key}");
        }
        // a key that also names a secret is judged by the model as before
        for key in [
            "LICENSE_KEY",
            "BRANCH_TOKEN",
            "REPOSITORY_PASSWORD",
            "PLATFORM_API_KEY",
            "DEPLOY_PASSWORD",
        ] {
            assert_ne!(
                exact_skip_reason(key, "Qw8Lm3Zx7Kp2Vr9TnB4cHj6Y"),
                Some("descriptive"),
                "{key}"
            );
        }
    }

    use super::*;
    use crate::models::Provider;

    #[test]
    fn test_secret_reference_is_not_secret() {
        // Secret references are the correct way, not hardcoded
        assert!(!is_potential_secret("API_KEY", "${{ secrets.API_KEY }}"));
        assert!(!is_potential_secret("token", "${{secrets.TOKEN}}"));
    }

    #[test]
    fn test_keyword_patterns_detected() {
        assert!(is_potential_secret("API_KEY", "abc123"));
        assert!(is_potential_secret("some_var", "password=hunter2"));
    }

    #[test]
    fn test_keyword_case_insensitive() {
        assert!(is_potential_secret("api_key", "abc"));
        assert!(is_potential_secret("Password", "123"));
    }

    #[test]
    fn test_long_alphanumeric_detected_as_secret() {
        assert!(is_potential_secret("var", "aB3dEf6hIjKlMnOpQrStUvWx"));
    }

    #[test]
    fn test_short_alphanumeric_not_secret() {
        assert!(!is_potential_secret("var", "hello"));
    }

    #[test]
    fn test_base64_like_detected() {
        assert!(is_potential_secret(
            "var",
            "abcDEF123+/xyzABC456===GHJklmno789pqrSTUV"
        ));
    }

    #[test]
    fn test_normal_values_not_flagged() {
        assert!(!is_potential_secret("image", "node:18-alpine"));
        assert!(!is_potential_secret("run", "echo hello world"));
    }

    #[test]
    fn test_values_with_special_chars_not_long_enough() {
        // Contains spaces, so not all alphanumeric
        assert!(!is_potential_secret(
            "run",
            "hello world this is a test string"
        ));
    }

    #[test]
    fn test_empty_string_not_secret() {
        assert!(!is_potential_secret("var", ""));
    }

    // --- pull_request_target tests ---

    /// The PC023 findings for a `pull_request_target` workflow whose only step is `actions/checkout` with the given
    /// `with:` inputs (written as YAML, or `None` for a bare checkout).
    fn pr_target_checkout(with: Option<&str>) -> Vec<crate::models::Issue> {
        let mut source =
            "name: CI\non:\n  pull_request_target:\njobs:\n  build:\n    runs-on: ubuntu\n    steps:\n      - uses: actions/checkout@v4\n"
                .to_string();
        if let Some(with) = with {
            source.push_str("        with:\n");
            for line in with.lines() {
                source.push_str(&format!("          {line}\n"));
            }
        }
        let pipeline = Pipeline {
            provider: Provider::GitHubActions,
            jobs: vec![crate::models::Job {
                reusable_workflow: None,
                id: "build".to_string(),
                name: None,
                depends_on: vec![],
                steps: vec![crate::models::Step {
                    uses: Some("actions/checkout@v4".to_string()),
                    with_inputs: with.map(|with| serde_yaml::from_str(with).unwrap()),
                    ..Default::default()
                }],
                env: vec![],
                container_image: None,
                service_images: vec![],
                timeout_minutes: None,
                rules: vec![],
            }],
            env: vec![],
            source,
            is_reusable: false,
            workflow_call_inputs: vec![],
            workflow_call_secrets: vec![],
            workflow_rules: vec![],
        };
        audit(&pipeline)
            .unwrap()
            .into_iter()
            .filter(|i| i.rule_code == Some(rule_codes::PR_TARGET_INSECURE))
            .collect()
    }

    // In a pull_request_target workflow the token can write and the secrets are readable, and a plain checkout gets
    // the base branch. The dangerous step is the one that fetches the pull request's own code.

    #[test]
    fn test_pr_target_checking_out_the_pr_head_commit_warns() {
        let found = pr_target_checkout(Some("ref: ${{ github.event.pull_request.head.sha }}"));
        assert_eq!(found.len(), 1);
        assert!(
            found[0].message.contains("pull request's code"),
            "{}",
            found[0].message
        );
    }

    #[test]
    fn test_pr_target_checking_out_the_pr_head_branch_warns() {
        assert_eq!(
            pr_target_checkout(Some("ref: ${{ github.event.pull_request.head.ref }}")).len(),
            1
        );
        assert_eq!(
            pr_target_checkout(Some("ref: ${{ github.head_ref }}")).len(),
            1
        );
    }

    #[test]
    fn test_pr_target_checking_out_the_merge_commit_warns() {
        assert_eq!(
            pr_target_checkout(Some("ref: refs/pull/${{ github.event.number }}/merge")).len(),
            1
        );
        assert_eq!(
            pr_target_checkout(Some(
                "ref: ${{ github.event.pull_request.merge_commit_sha }}"
            ))
            .len(),
            1
        );
    }

    #[test]
    fn test_pr_target_checking_out_the_fork_repository_warns() {
        let with = "repository: ${{ github.event.pull_request.head.repo.full_name }}\nref: ${{ github.event.pull_request.head.ref }}";
        assert_eq!(pr_target_checkout(Some(with)).len(), 1);
    }

    #[test]
    fn test_pr_target_checkout_of_the_base_branch_is_ok() {
        // no `ref:` gets the base branch, which is trusted code
        assert!(pr_target_checkout(None).is_empty());
        assert!(pr_target_checkout(Some("fetch-depth: 0")).is_empty());
    }

    #[test]
    fn test_pr_target_checkout_of_a_fixed_ref_is_ok() {
        assert!(pr_target_checkout(Some("ref: main")).is_empty());
        assert!(
            pr_target_checkout(Some("ref: ${{ github.event.repository.default_branch }}"))
                .is_empty()
        );
    }

    #[test]
    fn test_pr_target_advice_does_not_recommend_the_pr_head() {
        let found = pr_target_checkout(Some("ref: ${{ github.event.pull_request.head.sha }}"));
        let advice = found[0].suggestion.as_deref().unwrap_or_default();
        assert!(!advice.contains("Add 'ref:"), "{advice}");
        assert!(advice.contains("pull_request"), "{advice}");
    }

    #[test]
    fn test_pr_target_without_checkout_warns() {
        let source = "name: CI\non:\n  pull_request_target:\njobs:\n  build:\n    runs-on: ubuntu\n    steps:\n      - run: echo hi\n";
        let pipeline = Pipeline {
            provider: Provider::GitHubActions,
            jobs: vec![crate::models::Job {
                reusable_workflow: None,
                id: "build".to_string(),
                name: None,
                depends_on: vec![],
                steps: vec![crate::models::Step {
                    run: Some("echo hi".to_string()),
                    ..Default::default()
                }],
                env: vec![],
                container_image: None,
                service_images: vec![],
                timeout_minutes: None,
                rules: vec![],
            }],
            env: vec![],
            source: source.to_string(),
            is_reusable: false,
            workflow_call_inputs: vec![],
            workflow_call_secrets: vec![],
            workflow_rules: vec![],
        };
        let issues = audit(&pipeline).unwrap();
        assert!(issues
            .iter()
            .any(|i| i.rule_code == Some(rule_codes::PR_TARGET_INSECURE)));
    }

    #[test]
    fn test_no_pr_target_no_issue() {
        let source = "name: CI\non: push:\njobs:\n  build:\n    runs-on: ubuntu\n    steps:\n      - uses: actions/checkout@v4\n";
        let pipeline = Pipeline {
            provider: Provider::GitHubActions,
            jobs: vec![crate::models::Job {
                reusable_workflow: None,
                id: "build".to_string(),
                name: None,
                depends_on: vec![],
                steps: vec![crate::models::Step {
                    uses: Some("actions/checkout@v4".to_string()),
                    ..Default::default()
                }],
                env: vec![],
                container_image: None,
                service_images: vec![],
                timeout_minutes: None,
                rules: vec![],
            }],
            env: vec![],
            source: source.to_string(),
            is_reusable: false,
            workflow_call_inputs: vec![],
            workflow_call_secrets: vec![],
            workflow_rules: vec![],
        };
        let issues = audit(&pipeline).unwrap();
        assert!(!issues
            .iter()
            .any(|i| i.rule_code == Some(rule_codes::PR_TARGET_INSECURE)));
    }
}
