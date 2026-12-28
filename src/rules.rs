//! The one list of rules.
//!
//! Every code a finding can carry is listed here once, with its short name and whether the command line leaves it
//! out until the config gives it a level. The other lists are built from this table: [`rule_codes::ALL`] (the codes
//! the config accepts), [`crate::config::OFF_BY_DEFAULT`] and the "known codes" text in the config error. `--explain` has
//! the long text of each rule (see [`crate::explain`]), and a test keeps its heading the same as the title here.
//!
//! To add a rule: give it a constant in [`rule_codes`], a row in [`RULES`] (in code order) and an entry in
//! `explain.rs`. The tests in `tests/rule_table_test.rs` fail until all three agree.

use crate::models::rule_codes;

/// One rule.
#[derive(Debug, Clone, Copy)]
pub struct RuleInfo {
    /// The code a finding carries, such as `PC011`.
    pub code: &'static str,
    /// The rule's short name, as `--explain` shows it.
    pub title: &'static str,
    /// Left out of the results until the config gives the code a level.
    pub off_by_default: bool,
}

/// Every rule a finding can carry, in code order. PC024 is retired and absent.
pub const RULES: &[RuleInfo] = &[
    RuleInfo {
        code: rule_codes::EMPTY_PIPELINE,
        title: "Pipeline has no jobs defined",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::DUPLICATE_JOB_ID,
        title: "Duplicate job ID",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::EMPTY_JOB_STEPS,
        title: "Job has no steps",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::MISSING_DEPENDENCY,
        title: "Job depends on non-existent job",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::CIRCULAR_DEPENDENCY,
        title: "Circular dependency detected",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::HARDCODED_SECRET,
        title: "Hardcoded secret in env var",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::SECRET_REFERENCE,
        title: "Secret reference in run block",
        off_by_default: true,
    },
    RuleInfo {
        code: rule_codes::UNDECLARED_ENV_VAR,
        title: "Undeclared environment variable referenced",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::UNPINNED_ACTION,
        title: "Unpinned GitHub Action",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::DOCKER_LATEST_TAG,
        title: "Docker image uses :latest tag",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::MISSING_TIMEOUT,
        title: "Job has no timeout",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::MISSING_TRIGGER,
        title: "Workflow missing 'on' trigger",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::MISSING_RUNS_ON,
        title: "Job missing 'runs-on'",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::MISSING_PERMISSIONS,
        title: "Missing permissions declaration",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::INVALID_YAML,
        title: "Invalid YAML syntax",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::CONCURRENCY_CANCEL_MISSING,
        title: "Concurrency group missing 'cancel-in-progress'",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::CACHE_STATIC_KEY,
        title: "Cache action uses static key without 'hashFiles'",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::ARTIFACT_NO_RETENTION,
        title: "Upload-artifact missing 'retention-days'",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::DEPRECATED_ACTION,
        title: "Deprecated GitHub Actions feature",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::EXCESSIVE_TIMEOUT,
        title: "Excessive job timeout",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::MISSING_CONCURRENCY,
        title: "Missing concurrency group",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::LARGE_MATRIX_NO_FAILFAST,
        title: "Large matrix without fail-fast",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::PR_TARGET_INSECURE,
        title: "Insecure pull_request_target usage",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::TIMEOUT_TOO_LOOSE,
        title: "Timeout far longer than observed run times",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::UNKNOWN_KEY,
        title: "Unknown top-level key",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::MISSING_KEY,
        title: "A key this CI system expects is missing",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::GITLAB_INCLUDE,
        title: "GitLab include needs a look",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::SCRIPT_INJECTION,
        title: "Script injection",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::CHECKOUT_CREDENTIALS,
        title: "Checkout keeps credentials",
        off_by_default: true,
    },
    RuleInfo {
        code: rule_codes::MOVING_ACTION_REF,
        title: "Action follows a branch",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::ACTION_NOT_SHA,
        title: "Action pinned to a tag, not a commit",
        off_by_default: true,
    },
];

/// The code of every rule, in the order of [`RULES`]: what [`rule_codes::ALL`] is.
pub(crate) const CODES: [&str; RULES.len()] = codes();

/// The codes of the rules that are off by default, in the order of [`RULES`]: what [`crate::config::OFF_BY_DEFAULT`] is.
pub(crate) const OFF_CODES: [&str; OFF_COUNT] = off_codes();

const OFF_COUNT: usize = off_count();

const fn codes() -> [&'static str; RULES.len()] {
    let mut out = [""; RULES.len()];
    let mut i = 0;
    while i < RULES.len() {
        out[i] = RULES[i].code;
        i += 1;
    }
    out
}

const fn off_count() -> usize {
    let (mut count, mut i) = (0, 0);
    while i < RULES.len() {
        if RULES[i].off_by_default {
            count += 1;
        }
        i += 1;
    }
    count
}

const fn off_codes() -> [&'static str; OFF_COUNT] {
    let mut out = [""; OFF_COUNT];
    let (mut n, mut i) = (0, 0);
    while i < RULES.len() {
        if RULES[i].off_by_default {
            out[n] = RULES[i].code;
            n += 1;
        }
        i += 1;
    }
    out
}

/// The rule with this code, written in capitals as in a finding (`PC011`), or `None` for a code that does not exist.
pub fn rule(code: &str) -> Option<&'static RuleInfo> {
    RULES.iter().find(|r| r.code == code)
}

/// The range of codes, for error messages: `PC001 to PC032, without PC024`. Built from [`RULES`], so it
/// follows when a rule is added.
pub fn known_codes_text() -> String {
    fn number(code: &str) -> u32 {
        code[2..].parse().unwrap_or(0)
    }
    let (first, last) = (RULES[0].code, RULES[RULES.len() - 1].code);
    let missing: Vec<String> = (number(first)..=number(last))
        .filter(|n| !RULES.iter().any(|r| number(r.code) == *n))
        .map(|n| format!("PC{n:03}"))
        .collect();
    if missing.is_empty() {
        format!("{first} to {last}")
    } else {
        format!("{first} to {last}, without {}", missing.join(", "))
    }
}
