//! Everything the command line prints about a check: text, JSON, SARIF and GitHub annotations.
//!
//! One rule for all of them: a machine format (JSON, SARIF, GitHub) puts exactly its document on
//! stdout and nothing else; notes and banners go to stderr.

use pipechecker::{AuditResult, Issue, Severity};
use serde::Serialize;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Text,
    Json,
    Sarif,
    Github,
}

impl Format {
    pub fn parse(s: &str) -> Result<Format, String> {
        match s.to_ascii_lowercase().as_str() {
            "text" => Ok(Format::Text),
            "json" => Ok(Format::Json),
            "sarif" => Ok(Format::Sarif),
            "github" => Ok(Format::Github),
            other => Err(format!(
                "unknown output format `{other}` (use text, json, sarif or github)"
            )),
        }
    }
}

/// The findings for one file, after config levels, inline comments and the baseline were applied.
pub struct FileReport {
    /// The path as a person would type it: `/` separators, no leading `./`.
    pub file: String,
    pub result: AuditResult,
    /// How many findings the baseline hid.
    pub baselined: usize,
}

impl FileReport {
    fn count(&self, severity: Severity) -> usize {
        self.result
            .issues
            .iter()
            .filter(|i| i.severity == severity)
            .count()
    }
}

pub struct Style {
    pub format: Format,
    pub quiet: bool,
    pub verbose: bool,
}

/// True when the run must fail: any error, or, with `strict`, any warning. Info never fails a run.
pub fn failed(reports: &[FileReport], strict: bool) -> bool {
    reports.iter().any(|r| {
        r.result.issues.iter().any(|i| match i.severity {
            Severity::Error => true,
            Severity::Warning => strict,
            Severity::Info => false,
        })
    })
}

/// The sentence that says how many Info findings the report leaves out, or `None` when it leaves none out.
///
/// Info is held back from the text report of several files and from the GitHub annotations unless `--verbose` is given,
/// and `--quiet` shows errors only, so there is nothing to say with either flag.
fn hidden_info_note(reports: &[FileReport], style: &Style) -> Option<String> {
    if style.verbose || style.quiet {
        return None;
    }
    let hidden: usize = reports.iter().map(|r| r.count(Severity::Info)).sum();
    let notes = if hidden == 1 { "note" } else { "notes" };
    (hidden > 0).then(|| format!("{hidden} info {notes} not shown. Add --verbose to see them."))
}

/// Print the reports. `multi` is true for a folder, `--all` or `--diff`, where the answer is a list of files.
pub fn emit(reports: &[FileReport], multi: bool, style: &Style, elapsed: Duration) {
    match style.format {
        Format::Json => println!("{}", format_json(reports, multi)),
        Format::Sarif => println!("{}", format_sarif(reports)),
        Format::Github => github(reports, style),
        Format::Text if multi => text_many(reports, style, elapsed),
        Format::Text => {
            if let Some(r) = reports.first() {
                text_one(r, style)
            }
        }
    }
}

// ---------------------------------------------------------------------------
// text
// ---------------------------------------------------------------------------

fn text_one(r: &FileReport, style: &Style) {
    println!("Provider: {:?}", r.result.provider);
    println!("\n{}", r.result.summary);
    println!();
    for issue in &r.result.issues {
        print_issue(issue, style.quiet);
    }
    if r.baselined > 0 {
        println!(
            "({} existing finding(s) hidden by the baseline)",
            r.baselined
        );
    }
    if !style.quiet {
        println!("⏱️  Checked in {:.1}ms", r.result.elapsed.as_millis());
    }
}

fn text_many(reports: &[FileReport], style: &Style, elapsed: Duration) {
    let (mut errors, mut warnings, mut hidden) = (0, 0, 0);
    for r in reports {
        let (e, w) = (r.count(Severity::Error), r.count(Severity::Warning));
        errors += e;
        warnings += w;
        hidden += r.baselined;
        if style.quiet {
            for issue in r
                .result
                .issues
                .iter()
                .filter(|i| i.severity == Severity::Error)
            {
                println!("❌ {} (in {})", issue.message, r.file);
            }
            continue;
        }
        println!("📄 {}", r.file);
        println!("   Provider: {:?}", r.result.provider);
        if e > 0 || w > 0 {
            println!("   {} errors, {} warnings\n", e, w);
        } else {
            println!("   ✅ No issues found\n");
        }
        for issue in r
            .result
            .issues
            .iter()
            .filter(|i| style.verbose || i.severity != Severity::Info)
        {
            print_issue(issue, false);
        }
    }
    if hidden > 0 {
        println!("({hidden} existing finding(s) hidden by the baseline)");
    }
    println!("━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━");
    println!(
        "Total: {} errors, {} warnings across {} files",
        errors,
        warnings,
        reports.len()
    );
    if let Some(note) = hidden_info_note(reports, style) {
        println!("\u{2139}\u{fe0f}  {note}");
    }
    println!("⏱️  Checked in {:.1}ms", elapsed.as_millis());
}

/// Print a single issue in text format.
pub fn print_issue(issue: &Issue, quiet: bool) {
    if quiet && issue.severity != Severity::Error {
        return;
    }
    let prefix = match issue.severity {
        Severity::Error => "\u{274c} ERROR",
        Severity::Warning => "\u{26a0}\u{fe0f}  WARNING",
        Severity::Info => "\u{2139}\u{fe0f}  INFO",
    };
    print!("{}: {}", prefix, issue.message);
    if let Some(loc) = &issue.location {
        if let Some(job) = &loc.job {
            if !job.is_empty() {
                print!(" (job: {})", job);
            }
        }
        if loc.line > 0 {
            print!(" [line {}]", loc.line);
        }
    }
    if let Some(code) = issue.rule_code {
        print!(" [{}]", code);
    }
    println!();
    if let Some(suggestion) = &issue.suggestion {
        println!("   \u{1f4a1} {}", suggestion);
    }
    println!();
}

// ---------------------------------------------------------------------------
// json
// ---------------------------------------------------------------------------

#[derive(Serialize)]
struct FileJson<'a> {
    file: &'a str,
    provider: pipechecker::models::Provider,
    issues: &'a [Issue],
    summary: &'a str,
    #[serde(skip_serializing_if = "is_zero")]
    baselined: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

fn file_json(r: &FileReport) -> FileJson<'_> {
    FileJson {
        file: &r.file,
        provider: r.result.provider,
        issues: &r.result.issues,
        summary: &r.result.summary,
        baselined: r.baselined,
    }
}

/// One file gives one object; a folder, `--all` or `--diff` gives an array of those objects.
pub fn format_json(reports: &[FileReport], multi: bool) -> String {
    let text = if multi || reports.len() != 1 {
        serde_json::to_string_pretty(&reports.iter().map(file_json).collect::<Vec<_>>())
    } else {
        serde_json::to_string_pretty(&file_json(&reports[0]))
    };
    text.expect("findings always serialize")
}

// ---------------------------------------------------------------------------
// SARIF 2.1.0
// ---------------------------------------------------------------------------

/// All files in one SARIF run.
pub fn format_sarif(reports: &[FileReport]) -> String {
    let mut results: Vec<serde_json::Value> = Vec::new();
    for r in reports {
        for issue in &r.result.issues {
            let level = match issue.severity {
                Severity::Error => "error",
                Severity::Warning => "warning",
                Severity::Info => "note",
            };

            let mut location_obj = serde_json::json!({
                "physicalLocation": {
                    "artifactLocation": {
                        "uri": r.file,
                        "uriBaseId": "%SRCROOT%"
                    }
                }
            });

            if let Some(loc) = &issue.location {
                if loc.line > 0 {
                    location_obj["physicalLocation"]["region"] = serde_json::json!({
                        "startLine": loc.line,
                        "startColumn": loc.column,
                    });
                }
            }

            let mut result_obj = serde_json::json!({
                "ruleId": issue.rule_code.unwrap_or("PC000"),
                "level": level,
                "message": { "text": issue.message },
                "locations": [location_obj],
            });

            if let Some(suggestion) = &issue.suggestion {
                result_obj["fixes"] = serde_json::json!([{
                    "description": { "text": suggestion },
                }]);
            }

            // The learned detector's score: `rank` is SARIF's own 0 to 100 priority, `mlScore` keeps the raw value.
            if let Some(score) = issue.ml_score {
                let score = (f64::from(score) * 10_000.0).round() / 10_000.0;
                result_obj["rank"] = serde_json::json!(score * 100.0);
                result_obj["properties"] = serde_json::json!({ "mlScore": score });
            }

            results.push(result_obj);
        }
    }

    let sarif = serde_json::json!({
        "$schema": "https://raw.githubusercontent.com/oasis-tcs/sarif-spec/master/Schemata/sarif-schema-2.1.0.json",
        "version": "2.1.0",
        "runs": [{
            "tool": {
                "driver": {
                    "name": "pipechecker",
                    "version": env!("CARGO_PKG_VERSION"),
                    "rules": []
                }
            },
            "results": results
        }]
    });

    serde_json::to_string_pretty(&sarif).expect("sarif serializes")
}

// ---------------------------------------------------------------------------
// GitHub Actions annotations
// ---------------------------------------------------------------------------

fn escape_message(s: &str) -> String {
    s.replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

fn escape_property(s: &str) -> String {
    escape_message(s).replace(':', "%3A").replace(',', "%2C")
}

/// `::error file=…,line=…,col=…,title=PC011::message` lines, errors first so that GitHub's cap on
/// annotations per step never hides an error behind warnings. Info is only annotated with `--verbose`.
pub fn github_annotations(reports: &[FileReport], verbose: bool, quiet: bool) -> Vec<String> {
    let mut lines: Vec<(u8, String)> = Vec::new();
    for r in reports {
        for issue in &r.result.issues {
            let (rank, level) = match issue.severity {
                Severity::Error => (0, "error"),
                Severity::Warning if !quiet => (1, "warning"),
                Severity::Info if verbose && !quiet => (2, "notice"),
                _ => continue,
            };
            let mut props = format!("file={}", escape_property(&r.file));
            if let Some(loc) = &issue.location {
                if loc.line > 0 {
                    props += &format!(",line={}", loc.line);
                    if loc.column > 0 {
                        props += &format!(",col={}", loc.column);
                    }
                }
            }
            if let Some(code) = issue.rule_code {
                props += &format!(",title={}", escape_property(code));
            }
            let mut message = issue.message.clone();
            if let Some(fix) = &issue.suggestion {
                message += &format!("\nFix: {fix}");
            }
            lines.push((
                rank,
                format!("::{level} {props}::{}", escape_message(&message)),
            ));
        }
    }
    lines.sort_by_key(|(rank, _)| *rank);
    lines.into_iter().map(|(_, l)| l).collect()
}

fn github(reports: &[FileReport], style: &Style) {
    for line in github_annotations(reports, style.verbose, style.quiet) {
        println!("{line}");
    }
    let errors: usize = reports.iter().map(|r| r.count(Severity::Error)).sum();
    let warnings: usize = reports.iter().map(|r| r.count(Severity::Warning)).sum();
    eprintln!(
        "pipechecker: {errors} errors, {warnings} warnings across {} files",
        reports.len()
    );
    if let Some(note) = hidden_info_note(reports, style) {
        eprintln!("pipechecker: {note}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pipechecker::models::Provider;

    fn report(file: &str, issues: Vec<Issue>) -> FileReport {
        let mut result = AuditResult {
            provider: Provider::GitHubActions,
            issues,
            summary: String::new(),
            elapsed: Duration::from_millis(0),
        };
        result.refresh_summary();
        FileReport {
            file: file.to_string(),
            result,
            baselined: 0,
        }
    }

    fn sarif(reports: &[FileReport]) -> serde_json::Value {
        serde_json::from_str(&format_sarif(reports)).unwrap()
    }

    #[test]
    fn sarif_empty() {
        let v = sarif(&[report("ci.yml", vec![])]);
        assert_eq!(v["version"], "2.1.0");
        assert_eq!(v["runs"][0]["results"], serde_json::json!([]));
    }

    #[test]
    fn sarif_error_with_location_and_fix() {
        let issue = Issue::for_job_with_code(
            Severity::Error,
            "test error",
            "build",
            10,
            3,
            Some("fix it".to_string()),
            "PC001",
        );
        let v = sarif(&[report("ci.yml", vec![issue])]);
        let r = &v["runs"][0]["results"][0];
        assert_eq!(r["ruleId"], "PC001");
        assert_eq!(r["level"], "error");
        assert_eq!(r["message"]["text"], "test error");
        assert_eq!(
            r["locations"][0]["physicalLocation"]["region"]["startLine"],
            10
        );
        assert_eq!(
            r["locations"][0]["physicalLocation"]["region"]["startColumn"],
            3
        );
        assert_eq!(r["fixes"][0]["description"]["text"], "fix it");
    }

    #[test]
    fn the_learned_score_reaches_json_and_sarif_and_only_there_when_a_model_decided() {
        let scored = Issue::for_job_with_code(
            Severity::Warning,
            "env 'X' may contain a hardcoded secret (learned detector score 0.91)",
            "build",
            4,
            1,
            None,
            "PC006",
        )
        .with_ml_score(Some(0.9146));
        let exact = Issue::with_code(Severity::Info, "no concurrency", None, "PC021");
        let reports = [report("ci.yml", vec![scored, exact])];

        let json: serde_json::Value = serde_json::from_str(&format_json(&reports, false)).unwrap();
        assert_eq!(
            json["issues"][0]["ml_score"]
                .as_f64()
                .map(|v| (v * 1e4).round()),
            Some(9146.0)
        );
        assert!(json["issues"][1].get("ml_score").is_none(), "{json}");

        let v = sarif(&reports);
        let results = &v["runs"][0]["results"];
        let rank = results[0]["rank"].as_f64().unwrap();
        assert!(
            (0.0..=100.0).contains(&rank) && (rank - 91.46).abs() < 1e-9,
            "{rank}"
        );
        assert_eq!(results[0]["properties"]["mlScore"], 0.9146);
        assert!(results[1].get("rank").is_none() && results[1].get("properties").is_none());
    }

    #[test]
    fn sarif_levels_and_missing_pieces() {
        let v = sarif(&[report(
            "a.yml",
            vec![
                Issue::for_job_with_code(Severity::Warning, "w", "j", 5, 1, None, "PC009"),
                Issue::new(Severity::Info, "i", None),
                Issue::with_code(Severity::Error, "no location", None, "PC001"),
            ],
        )]);
        let results = v["runs"][0]["results"].as_array().unwrap();
        assert_eq!(results[0]["level"], "warning");
        assert_eq!(results[1]["level"], "note");
        assert_eq!(results[1]["ruleId"], "PC000");
        let loc = &results[2]["locations"][0]["physicalLocation"];
        assert_eq!(loc["artifactLocation"]["uri"], "a.yml");
        assert!(
            loc.get("region").is_none(),
            "no region when the line is unknown"
        );
    }

    #[test]
    fn sarif_holds_every_file_in_one_run() {
        let a = report(
            "a.yml",
            vec![Issue::with_code(Severity::Error, "x", None, "PC001")],
        );
        let b = report(
            "b.yml",
            vec![Issue::with_code(Severity::Error, "y", None, "PC001")],
        );
        let v = sarif(&[a, b]);
        assert_eq!(v["runs"].as_array().unwrap().len(), 1);
        assert_eq!(v["runs"][0]["results"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn json_is_an_object_for_one_file_and_an_array_for_many() {
        let a = report("a.yml", vec![]);
        let one: serde_json::Value = serde_json::from_str(&format_json(&[a], false)).unwrap();
        assert!(one.is_object());
        assert_eq!(one["file"], "a.yml");
        let many: serde_json::Value =
            serde_json::from_str(&format_json(&[report("a.yml", vec![])], true)).unwrap();
        assert!(many.is_array());
        let none: serde_json::Value = serde_json::from_str(&format_json(&[], true)).unwrap();
        assert_eq!(none, serde_json::json!([]));
    }

    #[test]
    fn failing_means_error_or_strict_warning_never_info() {
        let w = report(
            "a.yml",
            vec![Issue::with_code(Severity::Warning, "w", None, "PC011")],
        );
        let i = report(
            "a.yml",
            vec![Issue::with_code(Severity::Info, "i", None, "PC007")],
        );
        let e = report(
            "a.yml",
            vec![Issue::with_code(Severity::Error, "e", None, "PC004")],
        );
        assert!(!failed(std::slice::from_ref(&w), false));
        assert!(failed(std::slice::from_ref(&w), true));
        assert!(!failed(std::slice::from_ref(&i), true));
        assert!(failed(std::slice::from_ref(&e), false));
        assert!(!failed(&[], true));
    }

    #[test]
    fn annotations_escape_and_order_errors_first() {
        let issue_w = Issue::for_job_with_code(
            Severity::Warning,
            "50% done\nsecond line, with: punctuation",
            "b",
            3,
            2,
            Some("do it".into()),
            "PC011",
        );
        let issue_e = Issue::for_job_with_code(Severity::Error, "boom", "b", 9, 1, None, "PC004");
        let lines = github_annotations(
            &[report("dir,x/a:b.yml", vec![issue_w, issue_e])],
            false,
            false,
        );
        assert_eq!(lines.len(), 2);
        assert!(
            lines[0].starts_with("::error file=dir%2Cx/a%3Ab.yml,line=9,col=1,title=PC004::boom")
        );
        assert_eq!(
            lines[1],
            "::warning file=dir%2Cx/a%3Ab.yml,line=3,col=2,title=PC011::50%25 done%0Asecond line, with: punctuation%0AFix: do it"
        );
    }

    #[test]
    fn annotations_skip_info_unless_verbose_and_warnings_when_quiet() {
        let r = report(
            "a.yml",
            vec![
                Issue::with_code(Severity::Info, "i", None, "PC007"),
                Issue::with_code(Severity::Warning, "w", None, "PC011"),
            ],
        );
        assert_eq!(
            github_annotations(std::slice::from_ref(&r), false, false).len(),
            1
        );
        assert_eq!(
            github_annotations(std::slice::from_ref(&r), true, false).len(),
            2
        );
        assert_eq!(
            github_annotations(std::slice::from_ref(&r), true, true).len(),
            0
        );
    }

    fn style(verbose: bool, quiet: bool) -> Style {
        Style {
            format: Format::Text,
            quiet,
            verbose,
        }
    }

    fn info(code: &'static str) -> Issue {
        Issue::with_code(Severity::Info, "i", None, code)
    }

    #[test]
    fn the_note_counts_every_info_in_every_file_in_the_singular_or_the_plural() {
        let one = [report("a.yml", vec![info("PC011")])];
        assert_eq!(
            hidden_info_note(&one, &style(false, false)).as_deref(),
            Some("1 info note not shown. Add --verbose to see them.")
        );
        let three = [
            report(
                "a.yml",
                vec![
                    info("PC011"),
                    Issue::with_code(Severity::Warning, "w", None, "PC014"),
                    info("PC021"),
                ],
            ),
            report("b.yml", vec![info("PC031")]),
        ];
        assert_eq!(
            hidden_info_note(&three, &style(false, false)).as_deref(),
            Some("3 info notes not shown. Add --verbose to see them.")
        );
    }

    #[test]
    fn there_is_no_note_when_nothing_is_left_out() {
        let none = [report(
            "a.yml",
            vec![Issue::with_code(Severity::Error, "e", None, "PC004")],
        )];
        assert_eq!(hidden_info_note(&none, &style(false, false)), None);
        assert_eq!(hidden_info_note(&[], &style(false, false)), None);
        // with --verbose they are shown; with --quiet only errors are
        let some = [report("a.yml", vec![info("PC011")])];
        assert_eq!(hidden_info_note(&some, &style(true, false)), None);
        assert_eq!(hidden_info_note(&some, &style(false, true)), None);
        assert_eq!(hidden_info_note(&some, &style(true, true)), None);
    }

    #[test]
    fn unknown_formats_are_rejected_with_the_choices() {
        assert_eq!(Format::parse("SARIF"), Ok(Format::Sarif));
        let e = Format::parse("xml").unwrap_err();
        assert!(e.contains("xml") && e.contains("github"));
    }

    #[test]
    fn print_issue_never_panics() {
        print_issue(&Issue::new(Severity::Info, "i", None), false);
        print_issue(&Issue::new(Severity::Warning, "w", None), true);
        print_issue(
            &Issue::for_job_with_code(Severity::Error, "e", "", 0, 0, Some("s".into()), "PC001"),
            true,
        );
    }
}
