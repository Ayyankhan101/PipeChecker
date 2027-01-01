//! The one list of rules.
//!
//! Every code a finding can carry is listed here once, with its short name and whether the command line leaves it
//! out until the config gives it a level. The other lists are built from this table: [`rule_codes::ALL`] (the codes
//! the config accepts), [`crate::config::OFF_BY_DEFAULT`] and the "known codes" texts in the errors for an unknown
//! code in the config and for `--explain` with an unknown code. `--explain` has the long text of each rule (see
//! [`crate::explain`]), and a test keeps its heading the same as the title here.
//!
//! To add a rule: give it a constant in [`rule_codes`], a row in [`RULES`] (in code order) and an entry in
//! `explain.rs`. A test fails until all three agree: `tests/rule_table_test.rs` catches a constant without a row,
//! a row without a constant and a row without an `--explain` entry; the unit test in `src/explain.rs` catches an
//! `--explain` entry without a row (it counts the entries against [`rule_codes::ALL`]).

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
        title: "Concurrency group does not set 'cancel-in-progress'",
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
        title: "Unknown key",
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
        title: "Action not pinned to a full commit",
        off_by_default: true,
    },
    RuleInfo {
        code: rule_codes::UNKNOWN_NAME,
        title: "Expression reads a name that does not exist",
        off_by_default: false,
    },
    RuleInfo {
        code: rule_codes::ALWAYS_TRUE_CONDITION,
        title: "Condition is always true",
        off_by_default: false,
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

/// The range of codes, for error messages: `PC001 to PC034, without PC024`. Built from [`RULES`], so it
/// follows when a rule is added.
pub fn known_codes_text() -> String {
    let (first, last, missing) = code_range(&CODES);
    if missing.is_empty() {
        format!("{first} to {last}")
    } else {
        format!("{first} to {last}, without {}", missing.join(", "))
    }
}

/// The same range in the short form that `--explain` prints for a code that does not exist:
/// `PC001-PC034 (PC024 is retired)`. Built from [`RULES`], so a newly retired code shows up in it. With more than
/// one gap it reads `PC024 and PC030 are retired`; with none, just `PC001-PC034`.
pub fn known_codes_short() -> String {
    short_range(&CODES)
}

/// The first code, the last code and every code in between that the list leaves out, for codes of the form
/// `PC` and three digits, in order.
fn code_range(codes: &[&str]) -> (String, String, Vec<String>) {
    fn number(code: &str) -> u32 {
        code[2..].parse().unwrap_or(0)
    }
    let (first, last) = (codes[0], codes[codes.len() - 1]);
    let missing = (number(first)..=number(last))
        .filter(|n| !codes.iter().any(|c| number(c) == *n))
        .map(|n| format!("PC{n:03}"))
        .collect();
    (first.to_string(), last.to_string(), missing)
}

fn short_range(codes: &[&str]) -> String {
    let (first, last, mut missing) = code_range(codes);
    let Some(last_gap) = missing.pop() else {
        return format!("{first}-{last}");
    };
    if missing.is_empty() {
        format!("{first}-{last} ({last_gap} is retired)")
    } else {
        format!(
            "{first}-{last} ({} and {last_gap} are retired)",
            missing.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_short_range_names_every_gap_in_plain_words() {
        assert_eq!(
            short_range(&["PC001", "PC002", "PC003"]),
            "PC001-PC003",
            "no gap, nothing retired"
        );
        assert_eq!(
            short_range(&["PC001", "PC002", "PC004"]),
            "PC001-PC004 (PC003 is retired)"
        );
        assert_eq!(
            short_range(&["PC001", "PC003", "PC005"]),
            "PC001-PC005 (PC002 and PC004 are retired)"
        );
        assert_eq!(
            short_range(&["PC001", "PC003", "PC005", "PC007"]),
            "PC001-PC007 (PC002, PC004 and PC006 are retired)"
        );
    }
}
