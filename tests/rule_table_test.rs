//! The tables that list the rules and the checks: one place each, and everything else is built from them.

use pipechecker::auditors::CHECKS;
use pipechecker::config::{self, OFF_BY_DEFAULT};
use pipechecker::models::Provider;
use pipechecker::rules::{known_codes_short, known_codes_text, rule, RULES};
use pipechecker::{audit_file, explain, rule_codes, AuditOptions, Rules};
use std::fs;
use std::path::{Path, PathBuf};

fn fixture_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            fixture_files(&path, found);
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("yml" | "yaml")
        ) {
            found.push(path);
        }
    }
}

#[test]
fn the_rules_are_unique_sorted_and_well_formed() {
    assert!(!RULES.is_empty());
    for pair in RULES.windows(2) {
        assert!(
            pair[0].code < pair[1].code,
            "{} must come before {}: the table is in code order, with no code twice",
            pair[0].code,
            pair[1].code
        );
    }
    for r in RULES {
        assert!(
            r.code.len() == 5
                && r.code.starts_with("PC")
                && r.code[2..].bytes().all(|b| b.is_ascii_digit()),
            "{} is not PC and three digits",
            r.code
        );
        assert!(!r.title.is_empty(), "{} has no title", r.code);
    }
    assert!(!RULES.iter().any(|r| r.code == "PC024"), "PC024 is retired");
    assert!(rule("PC024").is_none());
    assert!(rule("PC999").is_none());
    assert_eq!(rule("PC011").map(|r| r.code), Some("PC011"));
}

#[test]
fn the_code_lists_are_built_from_the_table() {
    let all: Vec<&str> = RULES.iter().map(|r| r.code).collect();
    assert_eq!(rule_codes::ALL, all.as_slice());

    let off: Vec<&str> = RULES
        .iter()
        .filter(|r| r.off_by_default)
        .map(|r| r.code)
        .collect();
    assert_eq!(OFF_BY_DEFAULT, off.as_slice());
    assert_eq!(OFF_BY_DEFAULT, ["PC007", "PC030", "PC032"]);
}

#[test]
fn the_known_codes_text_is_built_from_the_table() {
    assert_eq!(known_codes_text(), "PC001 to PC034, without PC024");
}

#[test]
fn every_rule_has_an_explain_entry_and_its_title_is_the_heading() {
    for r in RULES {
        let e =
            explain::rule(r.code).unwrap_or_else(|| panic!("{} has no --explain entry", r.code));
        assert_eq!(e.code, r.code);
        assert_eq!(
            e.title, r.title,
            "{}: the title differs from --explain",
            r.code
        );
    }
}

#[test]
fn every_finding_on_a_fixture_carries_a_listed_rule() {
    let mut files = Vec::new();
    fixture_files(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"),
        &mut files,
    );
    files.sort();
    assert!(files.len() >= 10, "found only {} fixtures", files.len());

    let mut with_code = 0;
    let mut not_audited = Vec::new();
    for file in &files {
        let result = match audit_file(file.to_str().unwrap(), AuditOptions::default()) {
            Ok(result) => result,
            Err(e) => {
                not_audited.push(format!("{}: {e}", file.display()));
                continue;
            }
        };
        for issue in result.issues {
            if let Some(code) = issue.rule_code {
                with_code += 1;
                assert!(
                    rule(code).is_some(),
                    "{}: {code} is not in RULES",
                    file.display()
                );
            }
        }
    }
    // every fixture is a file the program reads today; one that stops being audited must not just drop out of this check
    assert!(
        not_audited.is_empty(),
        "fixtures that no longer audit: {not_audited:#?}"
    );
    assert!(
        with_code > 10,
        "the fixtures gave only {with_code} coded findings"
    );
}

#[test]
fn the_checks_are_listed_in_order() {
    let names: Vec<&str> = CHECKS.iter().map(|c| c.name).collect();
    assert_eq!(
        names,
        [
            "syntax",
            "dag",
            "secrets",
            "timeout",
            "permissions",
            "include",
            "schema",
            "concurrency",
            "artifacts",
            "injection",
            "expressions",
            "credentials",
            "matrix",
            "pinning",
            "deprecated",
            "cost",
        ]
    );
}

#[test]
fn only_five_checks_are_tied_to_a_provider() {
    let tied: Vec<(&str, &[Provider])> = CHECKS
        .iter()
        .filter(|c| !c.providers.is_empty())
        .map(|c| (c.name, c.providers))
        .collect();
    assert_eq!(
        tied,
        [
            ("include", &[Provider::GitLabCI][..]),
            ("injection", &[Provider::GitHubActions][..]),
            ("expressions", &[Provider::GitHubActions][..]),
            ("credentials", &[Provider::GitHubActions][..]),
            ("matrix", &[Provider::GitHubActions][..]),
        ]
    );
}

fn enabled_names(options: &AuditOptions) -> Vec<&'static str> {
    CHECKS
        .iter()
        .filter(|c| (c.enabled)(options))
        .map(|c| c.name)
        .collect()
}

fn all_names_but(left_out: &[&str]) -> Vec<&'static str> {
    CHECKS
        .iter()
        .map(|c| c.name)
        .filter(|n| !left_out.contains(n))
        .collect()
}

#[test]
fn every_check_is_on_without_a_config() {
    assert_eq!(enabled_names(&AuditOptions::default()), all_names_but(&[]));
    let with_defaults = AuditOptions {
        rules: Some(Rules::default()),
        ..AuditOptions::default()
    };
    assert_eq!(enabled_names(&with_defaults), all_names_but(&[]));
}

#[test]
fn the_pinning_check_follows_the_docker_switch_of_the_options() {
    for rules in [None, Some(Rules::default())] {
        let options = AuditOptions {
            check_docker_images: false,
            rules,
            ..AuditOptions::default()
        };
        assert_eq!(enabled_names(&options), all_names_but(&["pinning"]));
    }
}

#[test]
fn each_toggle_of_the_config_switches_off_its_own_check_only() {
    type Flip = fn(&mut Rules);
    let toggles: [(&str, Flip, &[&str]); 11] = [
        (
            "circular_dependencies",
            |r| r.circular_dependencies = false,
            &["dag"],
        ),
        (
            "missing_secrets",
            |r| r.missing_secrets = false,
            &["secrets"],
        ),
        (
            "docker_latest_tag",
            |r| r.docker_latest_tag = false,
            &["pinning"],
        ),
        (
            "timeout_validation",
            |r| r.timeout_validation = false,
            &["timeout"],
        ),
        (
            "permissions_check",
            |r| r.permissions_check = false,
            &["permissions"],
        ),
        (
            "schema_validation",
            |r| r.schema_validation = false,
            &["schema"],
        ),
        (
            "concurrency_validation",
            |r| r.concurrency_validation = false,
            &["concurrency"],
        ),
        (
            "artifacts_check",
            |r| r.artifacts_check = false,
            &["artifacts"],
        ),
        (
            "deprecated_feature_check",
            |r| r.deprecated_feature_check = false,
            &["deprecated"],
        ),
        (
            "cost_efficiency_check",
            |r| r.cost_efficiency_check = false,
            &["cost"],
        ),
        // only changes how the secrets check runs, not whether it runs
        (
            "ml_secret_detection",
            |r| r.ml_secret_detection = false,
            &[],
        ),
    ];
    for (name, flip, off) in toggles {
        let mut rules = Rules::default();
        flip(&mut rules);
        let options = AuditOptions {
            rules: Some(rules),
            ..AuditOptions::default()
        };
        assert_eq!(enabled_names(&options), all_names_but(off), "{name}");
    }
}

#[test]
fn a_config_with_an_unknown_code_is_refused_and_names_the_known_ones() {
    let dir = std::env::temp_dir().join(format!("pc_rule_table_{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    for code in ["PC999", "PC024"] {
        let path = dir.join(format!("{code}.yml"));
        fs::write(&path, format!("rules:\n  {code}: off\n")).unwrap();
        let err = config::try_load_from(path.to_str().unwrap())
            .expect_err("an unknown rule code must be refused");
        assert!(
            err.contains(&format!("unknown rule code `{code}`")),
            "{err}"
        );
        assert!(err.contains(&known_codes_text()), "{err}");
    }
    fs::remove_dir_all(&dir).unwrap();
}

/// The codes between the first and the last of `RULES` that have no row: worked out here, apart from `rules.rs`.
fn retired_codes() -> Vec<String> {
    let number = |code: &str| code[2..].parse::<u32>().unwrap();
    (number(RULES[0].code)..=number(RULES[RULES.len() - 1].code))
        .filter(|n| !RULES.iter().any(|r| number(r.code) == *n))
        .map(|n| format!("PC{n:03}"))
        .collect()
}

#[test]
fn the_short_range_text_is_pinned_and_follows_the_table() {
    // the exact text `--explain` has always printed for a code that does not exist
    assert_eq!(known_codes_short(), "PC001-PC034 (PC024 is retired)");

    // and it is built from the table: every code the table skips is named, no other code is
    let retired = retired_codes();
    assert!(!retired.is_empty());
    let (first, last) = (RULES[0].code, RULES[RULES.len() - 1].code);
    let text = known_codes_short();
    assert!(text.starts_with(&format!("{first}-{last} (")), "{text}");
    for code in &retired {
        assert!(text.contains(code.as_str()), "{text} leaves out {code}");
        assert!(known_codes_text().contains(code.as_str()));
    }
    assert_eq!(
        text.matches("PC").count(),
        2 + retired.len(),
        "{text} names a code that is not retired"
    );
}

#[test]
fn the_explain_error_prints_the_short_range_from_the_table() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_pipechecker"))
        .args(["--explain", "PC999"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        format!(
            "Unknown rule code: 'PC999'\nKnown codes: {}\n",
            known_codes_short()
        )
    );
}

/// The codes that the constants of the `rule_codes` module in `text` (the source of `models.rs`) give, read from
/// lines like `pub const NAME: &str = "PC123";`.
fn codes_of_the_constants_in(text: &str) -> Vec<String> {
    let module = &text[text.find("pub mod rule_codes").expect("rule_codes")..];
    // the module ends at the first line that is only a closing brace, whatever the line ending
    let lines: Vec<&str> = module.lines().collect();
    let end = lines.iter().position(|line| line.trim() == "}");
    lines[1..end.expect("end of rule_codes")]
        .iter()
        .filter_map(|line| {
            let rest = line.trim().strip_prefix("pub const ")?;
            let value = rest.split_once(": &str = \"")?.1;
            Some(value.strip_suffix("\";")?.to_string())
        })
        .collect()
}

fn codes_of_the_constants() -> Vec<String> {
    codes_of_the_constants_in(include_str!("../src/models.rs"))
}

#[test]
fn the_constants_are_read_the_same_from_a_file_with_windows_line_endings() {
    // a checkout on Windows may turn every line ending into \r\n
    let source = include_str!("../src/models.rs");
    let as_on_windows = source.replace("\r\n", "\n").replace('\n', "\r\n");
    assert!(as_on_windows.contains("\r\n"));
    let codes = codes_of_the_constants_in(source);
    assert!(codes.len() > 20, "read only {} codes", codes.len());
    assert_eq!(codes_of_the_constants_in(&as_on_windows), codes);
}

#[test]
fn every_rule_code_constant_has_a_row_and_every_row_a_constant() {
    let mut constants = codes_of_the_constants();
    constants.sort();
    let rows: Vec<&str> = RULES.iter().map(|r| r.code).collect();
    assert_eq!(constants, rows, "rule_codes in models.rs against RULES");
}
