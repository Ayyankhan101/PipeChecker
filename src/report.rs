//! Everything the command line prints about a check: text, JSON, SARIF and GitHub annotations.
//!
//! One rule for all of them: a machine format (JSON, SARIF, GitHub) puts exactly its document on
//! stdout and nothing else; notes and banners go to stderr.

use pipechecker::rules::RULES;
use pipechecker::{explain, AuditResult, Issue, Severity};
use serde::{Serialize, Serializer};
use std::borrow::Cow;
use std::io::{self, BufWriter, Write};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Text,
    Json,
    JsonV2,
    Sarif,
    Github,
}

impl Format {
    pub fn parse(s: &str) -> Result<Format, String> {
        match s.to_ascii_lowercase().as_str() {
            "text" => Ok(Format::Text),
            "json" => Ok(Format::Json),
            "json-v2" => Ok(Format::JsonV2),
            "sarif" => Ok(Format::Sarif),
            "github" => Ok(Format::Github),
            other => Err(format!(
                "unknown output format `{other}` (use text, json, json-v2, sarif or github)"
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

/// A file that could not be checked.
pub struct FailedFile {
    pub file: String,
    /// One word for programs, such as `invalid_yaml`.
    pub kind: &'static str,
    pub message: String,
}

/// What a run looked at and what came out of it.
#[derive(Default)]
pub struct Scan {
    pub reports: Vec<FileReport>,
    pub failed: Vec<FailedFile>,
    /// Files found or named, the ignored ones included.
    pub discovered: usize,
    /// Files that `ignore:` in the settings leaves out.
    pub ignored: usize,
    /// Why there was nothing to check, when there was nothing.
    pub reason: Option<String>,
}

impl Scan {
    fn selected(&self) -> usize {
        self.discovered - self.ignored
    }

    /// The sentence that says the result does not cover every file, or `None` when it does.
    fn partial_note(&self) -> Option<String> {
        (!self.failed.is_empty()).then(|| {
            format!(
                "{} of {} files could not be checked. This result is partial.",
                self.failed.len(),
                self.selected()
            )
        })
    }
}

pub struct Style {
    pub format: Format,
    /// Whether a warning fails the run.
    pub strict: bool,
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

/// Print the result. `multi` is true for a folder, `--all` or `--diff`, where the answer is a list of files.
///
/// An error means that the report is incomplete, for example because the program reading it has stopped.
pub fn emit(scan: &Scan, multi: bool, style: &Style, elapsed: Duration) -> io::Result<()> {
    let reports = &scan.reports;
    let mut out = BufWriter::new(io::stdout().lock());
    match style.format {
        Format::Json => write_json(&mut out, reports, multi)?,
        Format::JsonV2 => write_json_v2(&mut out, scan, style.strict)?,
        Format::Sarif => write_sarif(&mut out, scan)?,
        Format::Github => github(&mut out, scan, style)?,
        Format::Text if multi => text_many(&mut out, scan, style, elapsed)?,
        Format::Text => {
            if let Some(r) = reports.first() {
                text_one(&mut out, r, style)?
            }
        }
    }
    out.flush()
}

// ---------------------------------------------------------------------------
// text
// ---------------------------------------------------------------------------

fn text_one(out: &mut impl Write, r: &FileReport, style: &Style) -> io::Result<()> {
    writeln!(out, "Provider: {:?}", r.result.provider)?;
    writeln!(out, "\n{}", r.result.summary)?;
    writeln!(out)?;
    for issue in &r.result.issues {
        write_issue(out, issue, style.quiet)?;
    }
    if r.baselined > 0 {
        writeln!(
            out,
            "({} existing finding(s) hidden by the baseline)",
            r.baselined
        )?;
    }
    if !style.quiet {
        writeln!(out, "⏱️  Checked in {:.1}ms", r.result.elapsed.as_millis())?;
    }
    Ok(())
}

fn text_many(
    out: &mut impl Write,
    scan: &Scan,
    style: &Style,
    elapsed: Duration,
) -> io::Result<()> {
    let reports = &scan.reports;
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
                writeln!(out, "❌ {} (in {})", issue.message, r.file)?;
            }
            continue;
        }
        writeln!(out, "📄 {}", r.file)?;
        writeln!(out, "   Provider: {:?}", r.result.provider)?;
        if e > 0 || w > 0 {
            writeln!(out, "   {} errors, {} warnings\n", e, w)?;
        } else {
            writeln!(out, "   ✅ No issues found\n")?;
        }
        for issue in r
            .result
            .issues
            .iter()
            .filter(|i| style.verbose || i.severity != Severity::Info)
        {
            write_issue(out, issue, false)?;
        }
    }
    if hidden > 0 {
        writeln!(out, "({hidden} existing finding(s) hidden by the baseline)")?;
    }
    writeln!(out, "━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━")?;
    writeln!(
        out,
        "Total: {} errors, {} warnings across {} files",
        errors,
        warnings,
        reports.len()
    )?;
    if let Some(note) = scan.partial_note() {
        writeln!(out, "\u{26a0}\u{fe0f}  {note}")?;
    }
    if let Some(note) = hidden_info_note(reports, style) {
        writeln!(out, "\u{2139}\u{fe0f}  {note}")?;
    }
    writeln!(out, "⏱️  Checked in {:.1}ms", elapsed.as_millis())?;
    Ok(())
}

/// Write a single issue in text format.
fn write_issue(out: &mut impl Write, issue: &Issue, quiet: bool) -> io::Result<()> {
    if quiet && issue.severity != Severity::Error {
        return Ok(());
    }
    let prefix = match issue.severity {
        Severity::Error => "\u{274c} ERROR",
        Severity::Warning => "\u{26a0}\u{fe0f}  WARNING",
        Severity::Info => "\u{2139}\u{fe0f}  INFO",
    };
    write!(out, "{}: {}", prefix, issue.message)?;
    if let Some(loc) = &issue.location {
        if let Some(job) = &loc.job {
            if !job.is_empty() {
                write!(out, " (job: {})", job)?;
            }
        }
        if loc.line > 0 {
            write!(out, " [line {}]", loc.line)?;
        }
    }
    if let Some(code) = issue.rule_code {
        write!(out, " [{}]", code)?;
    }
    writeln!(out)?;
    if let Some(suggestion) = &issue.suggestion {
        writeln!(out, "   \u{1f4a1} {}", suggestion)?;
    }
    writeln!(out)?;
    Ok(())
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
pub fn write_json(out: &mut impl Write, reports: &[FileReport], multi: bool) -> io::Result<()> {
    if multi || reports.len() != 1 {
        let all = Each(|| reports.iter().map(file_json));
        serde_json::to_writer_pretty(&mut *out, &all)?;
    } else {
        serde_json::to_writer_pretty(&mut *out, &file_json(&reports[0]))?;
    }
    writeln!(out)
}

/// One object for one file or many, which also says what was checked. `--format json` cannot say it: a file that could
/// not be read is simply missing there.
fn write_json_v2(out: &mut impl Write, scan: &Scan, strict: bool) -> io::Result<()> {
    #[derive(Serialize)]
    struct FailedJson<'a> {
        path: &'a str,
        kind: &'a str,
        message: &'a str,
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ScanJson<'a, E, F> {
        schema: u8,
        tool: &'a str,
        status: &'a str,
        policy_result: &'a str,
        discovered: usize,
        ignored: usize,
        selected: usize,
        audited: usize,
        failed: usize,
        findings: usize,
        reason: Option<&'a str>,
        errors: E,
        files: F,
    }
    let status = if scan.failed.is_empty() {
        "complete"
    } else if scan.reports.is_empty() {
        "failed"
    } else {
        "partial"
    };
    let policy_result = if failed(&scan.reports, strict) {
        "fail"
    } else if status == "complete" {
        "pass"
    } else {
        "unknown"
    };
    let document = ScanJson {
        schema: 2,
        tool: env!("CARGO_PKG_VERSION"),
        status,
        policy_result,
        discovered: scan.discovered,
        ignored: scan.ignored,
        selected: scan.selected(),
        audited: scan.reports.len(),
        failed: scan.failed.len(),
        findings: scan.reports.iter().map(|r| r.result.issues.len()).sum(),
        reason: scan.reason.as_deref(),
        errors: Each(|| {
            scan.failed.iter().map(|f| FailedJson {
                path: &f.file,
                kind: f.kind,
                message: &f.message,
            })
        }),
        files: Each(|| scan.reports.iter().map(file_json)),
    };
    serde_json::to_writer_pretty(&mut *out, &document)?;
    writeln!(out)
}

/// A list that is made while it is written, one item at a time. A big repository has tens of thousands of findings,
/// and holding a second copy of each in memory costs several times the scan itself.
struct Each<F>(F);

impl<F, I> Serialize for Each<F>
where
    F: Fn() -> I,
    I: Iterator,
    I::Item: Serialize,
{
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq((self.0)())
    }
}

// ---------------------------------------------------------------------------
// SARIF 2.1.0
// ---------------------------------------------------------------------------

const SARIF_SCHEMA: &str =
    "https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json";

#[derive(Serialize)]
struct Text<'a> {
    text: Cow<'a, str>,
}

fn text<'a>(text: impl Into<Cow<'a, str>>) -> Text<'a> {
    Text { text: text.into() }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifRule {
    id: &'static str,
    short_description: Text<'static>,
    #[serde(skip_serializing_if = "Option::is_none")]
    help: Option<Text<'static>>,
    default_configuration: SarifConfiguration,
}

#[derive(Serialize)]
struct SarifConfiguration {
    enabled: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifResult<'a> {
    rule_id: &'static str,
    level: &'static str,
    message: Text<'a>,
    locations: [SarifLocation; 1],
    /// The learned detector's score: `rank` is SARIF's own 0 to 100 priority, `mlScore` keeps the raw value.
    #[serde(skip_serializing_if = "Option::is_none")]
    rank: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    properties: Option<SarifProperties>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifProperties {
    ml_score: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifLocation {
    physical_location: SarifPlace,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifPlace {
    artifact_location: SarifFile,
    #[serde(skip_serializing_if = "Option::is_none")]
    region: Option<SarifRegion>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifFile {
    uri: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    uri_base_id: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SarifRegion {
    start_line: usize,
    #[serde(skip_serializing_if = "is_zero")]
    start_column: usize,
}

/// `file` as SARIF wants it: a path in the project is relative to its root, an absolute one is a `file:` address.
fn sarif_file(file: &str) -> SarifFile {
    // `C:/x`: the drive's colon stays as it is
    let drive = match file.as_bytes() {
        [letter, b':', b'/', ..] if letter.is_ascii_alphabetic() => 2,
        _ => 0,
    };
    let mut uri = String::with_capacity(file.len() + 8);
    if drive > 0 {
        uri.push_str("file:///");
    } else if file.starts_with('/') {
        uri.push_str("file://");
    }
    let absolute = !uri.is_empty();
    uri.push_str(&file[..drive]);
    for &byte in &file.as_bytes()[drive..] {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                uri.push(byte.into())
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    SarifFile {
        uri,
        uri_base_id: (!absolute).then_some("%SRCROOT%"),
    }
}

fn sarif_location(file: &str, region: Option<SarifRegion>) -> SarifLocation {
    SarifLocation {
        physical_location: SarifPlace {
            artifact_location: sarif_file(file),
            region,
        },
    }
}

fn sarif_result<'a>(file: &str, issue: &'a Issue) -> SarifResult<'a> {
    let score = issue
        .ml_score
        .map(|score| (f64::from(score) * 10_000.0).round() / 10_000.0);
    let place = issue.location.as_ref().filter(|loc| loc.line > 0);
    let region = place.map(|loc| SarifRegion {
        start_line: loc.line,
        start_column: loc.column,
    });
    SarifResult {
        rule_id: issue.rule_code.unwrap_or("PC000"),
        level: match issue.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "note",
        },
        message: text(message_with_fix(issue)),
        locations: [sarif_location(file, region)],
        rank: score.map(|score| score * 100.0),
        properties: score.map(|ml_score| SarifProperties { ml_score }),
    }
}

/// All files in one SARIF run.
///
/// A suggestion is part of the message: SARIF's own `fixes` must hold the changed text, which a finding does not have.
pub fn write_sarif(out: &mut impl Write, scan: &Scan) -> io::Result<()> {
    #[derive(Serialize)]
    struct Log<R> {
        #[serde(rename = "$schema")]
        schema: &'static str,
        version: &'static str,
        runs: [R; 1],
    }
    #[derive(Serialize)]
    struct Run<D, N, R> {
        tool: Tool<D>,
        invocations: [Invocation<N>; 1],
        results: R,
    }
    #[derive(Serialize)]
    struct Tool<D> {
        driver: D,
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Invocation<N> {
        execution_successful: bool,
        tool_execution_notifications: N,
    }
    #[derive(Serialize)]
    struct Notification<'a> {
        level: &'static str,
        message: Text<'a>,
        locations: [SarifLocation; 1],
    }
    #[derive(Serialize)]
    struct Driver<R> {
        name: &'static str,
        version: &'static str,
        rules: R,
    }
    let rules = Each(|| {
        RULES.iter().map(|rule| SarifRule {
            id: rule.code,
            short_description: text(rule.title),
            help: explain::rule(rule.code).map(|e| text(e.detail)),
            default_configuration: SarifConfiguration {
                enabled: !rule.off_by_default,
            },
        })
    });
    let results = Each(|| {
        scan.reports.iter().flat_map(|r| {
            let issues = r.result.issues.iter();
            issues.map(|issue| sarif_result(&r.file, issue))
        })
    });
    let notifications = Each(|| {
        scan.failed.iter().map(|f| Notification {
            level: "error",
            message: text(f.message.as_str()),
            locations: [sarif_location(&f.file, None)],
        })
    });
    let log = Log {
        schema: SARIF_SCHEMA,
        version: "2.1.0",
        runs: [Run {
            tool: Tool {
                driver: Driver {
                    name: "pipechecker",
                    version: env!("CARGO_PKG_VERSION"),
                    rules,
                },
            },
            invocations: [Invocation {
                execution_successful: scan.failed.is_empty(),
                tool_execution_notifications: notifications,
            }],
            results,
        }],
    };
    serde_json::to_writer_pretty(&mut *out, &log)?;
    writeln!(out)
}

// ---------------------------------------------------------------------------
// GitHub Actions annotations
// ---------------------------------------------------------------------------

/// The message, with the suggestion on a line of its own.
fn message_with_fix(issue: &Issue) -> Cow<'_, str> {
    match &issue.suggestion {
        Some(fix) => format!("{}\nFix: {fix}", issue.message).into(),
        None => issue.message.as_str().into(),
    }
}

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
pub fn github_annotations(scan: &Scan, verbose: bool, quiet: bool) -> Vec<String> {
    let mut lines: Vec<(u8, String)> = Vec::new();
    for f in &scan.failed {
        let (file, message) = (escape_property(&f.file), escape_message(&f.message));
        lines.push((
            0,
            format!("::error file={file},title=Not checked::{message}"),
        ));
    }
    for r in &scan.reports {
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
            let message = escape_message(&message_with_fix(issue));
            lines.push((rank, format!("::{level} {props}::{message}")));
        }
    }
    lines.sort_by_key(|(rank, _)| *rank);
    lines.into_iter().map(|(_, l)| l).collect()
}

fn github(out: &mut impl Write, scan: &Scan, style: &Style) -> io::Result<()> {
    let reports = &scan.reports;
    for line in github_annotations(scan, style.verbose, style.quiet) {
        writeln!(out, "{line}")?;
    }
    // the summary on stderr comes after them
    out.flush()?;
    let errors: usize = reports.iter().map(|r| r.count(Severity::Error)).sum();
    let warnings: usize = reports.iter().map(|r| r.count(Severity::Warning)).sum();
    eprintln!(
        "pipechecker: {errors} errors, {warnings} warnings across {} files",
        reports.len()
    );
    if let Some(note) = scan.partial_note() {
        eprintln!("pipechecker: {note}");
    }
    if let Some(note) = hidden_info_note(reports, style) {
        eprintln!("pipechecker: {note}");
    }
    Ok(())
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

    fn scan(reports: Vec<FileReport>) -> Scan {
        Scan {
            discovered: reports.len(),
            reports,
            ..Scan::default()
        }
    }

    fn sarif(reports: Vec<FileReport>) -> serde_json::Value {
        let mut out = Vec::new();
        write_sarif(&mut out, &scan(reports)).unwrap();
        serde_json::from_slice(&out).unwrap()
    }

    fn json(reports: &[FileReport], multi: bool) -> serde_json::Value {
        let mut out = Vec::new();
        write_json(&mut out, reports, multi).unwrap();
        serde_json::from_slice(&out).unwrap()
    }

    #[test]
    fn sarif_empty() {
        let v = sarif(vec![report("ci.yml", vec![])]);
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
        let v = sarif(vec![report("ci.yml", vec![issue])]);
        let r = &v["runs"][0]["results"][0];
        assert_eq!(r["ruleId"], "PC001");
        assert_eq!(r["level"], "error");
        assert_eq!(r["message"]["text"], "test error\nFix: fix it");
        assert_eq!(
            r["locations"][0]["physicalLocation"]["region"]["startLine"],
            10
        );
        assert_eq!(
            r["locations"][0]["physicalLocation"]["region"]["startColumn"],
            3
        );
        // SARIF wants the changed text in `fixes`, and a suggestion is only words
        assert!(r.get("fixes").is_none(), "{r}");
    }

    #[test]
    fn sarif_lists_every_rule() {
        let v = sarif(vec![]);
        let rules = v["runs"][0]["tool"]["driver"]["rules"].as_array().unwrap();
        assert_eq!(rules.len(), pipechecker::rules::RULES.len());
        for (listed, rule) in rules.iter().zip(pipechecker::rules::RULES) {
            assert_eq!(listed["id"], rule.code);
            assert_eq!(listed["shortDescription"]["text"], rule.title);
            let help = pipechecker::explain::rule(rule.code).unwrap().detail;
            assert_eq!(listed["help"]["text"], help);
            assert_eq!(
                listed["defaultConfiguration"],
                serde_json::json!({ "enabled": !rule.off_by_default })
            );
        }
        assert_eq!(
            v["$schema"],
            "https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json"
        );
    }

    #[test]
    fn sarif_file_names_are_valid_uris() {
        let place = |file: &str| {
            let issue = Issue::with_code(Severity::Error, "x", None, "PC001");
            let v = sarif(vec![report(file, vec![issue])]);
            v["runs"][0]["results"][0]["locations"][0]["physicalLocation"]["artifactLocation"]
                .clone()
        };
        for (file, uri) in [
            ("a b/é.yml", "a%20b/%C3%A9.yml"),
            ("a:b.yml", "a%3Ab.yml"),
            ("x-1_2.~/100%#?.yml", "x-1_2.~/100%25%23%3F.yml"),
        ] {
            let relative = serde_json::json!({ "uri": uri, "uriBaseId": "%SRCROOT%" });
            assert_eq!(place(file), relative, "{file}");
        }
        for (file, uri) in [
            ("/srv/a b/ci.yml", "file:///srv/a%20b/ci.yml"),
            ("C:/x", "file:///C:/x"),
        ] {
            assert_eq!(place(file), serde_json::json!({ "uri": uri }), "{file}");
        }
    }

    #[test]
    fn sarif_leaves_out_a_column_it_does_not_know() {
        let issue = Issue::for_job_with_code(Severity::Error, "x", "j", 4, 0, None, "PC001");
        let v = sarif(vec![report("a.yml", vec![issue])]);
        assert_eq!(
            v["runs"][0]["results"][0]["locations"][0]["physicalLocation"]["region"],
            serde_json::json!({ "startLine": 4 })
        );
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

        let json = json(&reports, false);
        assert_eq!(
            json["issues"][0]["ml_score"]
                .as_f64()
                .map(|v| (v * 1e4).round()),
            Some(9146.0)
        );
        assert!(json["issues"][1].get("ml_score").is_none(), "{json}");

        let v = sarif(reports.into());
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
        let v = sarif(vec![report(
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
        let v = sarif(vec![a, b]);
        assert_eq!(v["runs"].as_array().unwrap().len(), 1);
        assert_eq!(v["runs"][0]["results"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn json_is_an_object_for_one_file_and_an_array_for_many() {
        let a = report("a.yml", vec![]);
        let one = json(&[a], false);
        assert!(one.is_object());
        assert_eq!(one["file"], "a.yml");
        let many = json(&[report("a.yml", vec![])], true);
        assert!(many.is_array());
        let none = json(&[], true);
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
            &scan(vec![report("dir,x/a:b.yml", vec![issue_w, issue_e])]),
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
        let one = scan(vec![report(
            "a.yml",
            vec![
                Issue::with_code(Severity::Info, "i", None, "PC007"),
                Issue::with_code(Severity::Warning, "w", None, "PC011"),
            ],
        )]);
        assert_eq!(github_annotations(&one, false, false).len(), 1);
        assert_eq!(github_annotations(&one, true, false).len(), 2);
        assert_eq!(github_annotations(&one, true, true).len(), 0);
    }

    fn style(verbose: bool, quiet: bool) -> Style {
        Style {
            format: Format::Text,
            strict: false,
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
    fn quiet_text_shows_errors_only() {
        let mut out = Vec::new();
        for (issue, quiet) in [
            (Issue::new(Severity::Info, "i", None), false),
            (Issue::new(Severity::Warning, "w", None), true),
            (
                Issue::for_job_with_code(Severity::Error, "e", "", 0, 0, Some("s".into()), "PC001"),
                true,
            ),
        ] {
            write_issue(&mut out, &issue, quiet).unwrap();
        }
        assert_eq!(
            String::from_utf8(out).unwrap(),
            "\u{2139}\u{fe0f}  INFO: i\n\n\u{274c} ERROR: e [PC001]\n   \u{1f4a1} s\n\n"
        );
    }
}
