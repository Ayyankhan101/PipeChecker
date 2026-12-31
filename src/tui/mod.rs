//! `pipechecker tui`: browse findings in the terminal.
//!
//! The model in this file has no terminal in it: it audits files with the same options the command line uses,
//! holds the selection and the filters, and answers `key` presses. `ui` draws it, so every screen can be tested
//! with a fake terminal. `r` audits everything again, and the run loop does the same when a listed file changes on
//! disk, keeping the cursor on the same finding. These keys change something on disk, and each shows exactly what it
//! will do first; only `y` goes ahead, and `n`, Esc or `q` cancel: `f` fixes the file, `s` and `S` add the comment
//! that silences one finding or every finding of its rule in the file, `b` and `B` record them in the baseline file
//! (`b` on a baselined finding takes it out again), `u` puts an earlier copy of the file back, and `v` keeps a verdict
//! on a secret finding (`y` real secret, `h` harmless; `n` still cancels). `f`, `s`, `S` and `u` copy the old workflow
//! file into `.pipechecker-backups/` first. `x` explains a finding and `H` lists the hidden ones; neither writes.

mod ui;

use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};

use crate::baseline::Baseline;
use crate::fix::{fix_content, fixed_text};
use crate::suppress;
use crate::{
    audit_file_with_suppressed, files_in_folder, gui_ops, AuditOptions, Config, Issue, Severity,
};

/// Where `b` keeps the baseline when none was named; the same name the README uses.
pub const DEFAULT_BASELINE: &str = ".pipechecker-baseline.json";

/// One workflow file, audited.
pub struct FileEntry {
    pub path: String,
    pub source: String,
    /// Sorted: errors first, then warnings, then info, each by line.
    pub issues: Vec<Issue>,
    /// Set when the file could not be read or parsed; `issues` is empty then.
    pub error: Option<String>,
    /// When the file was last modified as of the audit; `changed` compares it with the disk.
    pub modified: Option<SystemTime>,
    /// How many findings the baseline file hid from this file.
    pub baselined: usize,
    /// What a comment, the baseline or a rule set to `off` took out of `issues`, sorted like `issues`; `H` shows it.
    pub hidden: Vec<Hidden>,
}

/// Why a finding is not in the file's list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// A `# pipechecker: ignore` comment in the file.
    Comment,
    /// A recording in the baseline file.
    Baseline,
    /// The rule is `off` in `.pipecheckerrc.yml` (or off by default).
    RuleOff,
}

impl Why {
    pub fn label(self) -> &'static str {
        match self {
            Why::Comment => "comment",
            Why::Baseline => "baseline",
            Why::RuleOff => "rule off",
        }
    }
}

/// A finding that the command line would not print, and why.
pub struct Hidden {
    pub why: Why,
    pub issue: Issue,
}

/// A program to run with the terminal handed over: the person's editor, opened at the finding's line.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct EditorJob {
    pub program: String,
    pub args: Vec<String>,
}

/// How to open `path` at `line` in `editor` (the text of `$VISUAL` or `$EDITOR`, which may carry flags such as
/// `code -w`). `None` for an empty editor.
pub fn editor_job(editor: &str, path: &str, line: usize) -> Option<EditorJob> {
    let mut words = editor.split_whitespace().map(str::to_string);
    let program = words.next()?;
    let mut args: Vec<String> = words.collect();
    let name = Path::new(&program)
        .file_stem()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let line = line.max(1);
    match name.as_str() {
        "code" | "codium" | "cursor" | "windsurf" => {
            args.push("--goto".into());
            args.push(format!("{path}:{line}"));
        }
        "subl" | "sublime_text" | "zed" | "hx" | "helix" => args.push(format!("{path}:{line}")),
        // vi, vim, nvim, nano, emacs, micro, kak and most others take +LINE before the file
        _ => {
            args.push(format!("+{line}"));
            args.push(path.to_string());
        }
    }
    Some(EditorJob { program, args })
}

/// One line a change would add (`old` empty) or replace.
pub struct Edit {
    pub line: usize,
    pub old: String,
    pub new: String,
}

impl Edit {
    /// Whether the preview shows the old text (a `-` row).
    pub fn shows_old(&self) -> bool {
        !self.old.is_empty()
    }

    /// Whether the preview shows the new text (a `+` row). A line that is only removed has none.
    pub fn shows_new(&self) -> bool {
        !self.new.is_empty() || self.old.is_empty()
    }

    fn rows(&self) -> usize {
        usize::from(self.shows_old()) + usize::from(self.shows_new())
    }
}

/// The lines that differ between `old` and `new`: a removed line (`new` empty) or an added one (`old` empty), each
/// with its line number in the file it belongs to. Only the stretch between the shared start and the shared end is
/// compared line by line.
fn line_diff(old: &str, new: &str) -> Vec<Edit> {
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    let pre = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let suf = a[pre..]
        .iter()
        .rev()
        .zip(b[pre..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let (a, b) = (&a[pre..a.len() - suf], &b[pre..b.len() - suf]);
    let removed = |i: usize| Edit {
        line: pre + i + 1,
        old: a[i].to_string(),
        new: String::new(),
    };
    let added = |j: usize| Edit {
        line: pre + j + 1,
        old: String::new(),
        new: b[j].to_string(),
    };
    let mut out = Vec::new();
    if a.len().saturating_mul(b.len()) > 4_000_000 {
        out.extend((0..a.len()).map(removed));
        out.extend((0..b.len()).map(added));
        return out;
    }
    // longest common subsequence of the two middles, from the end
    let w = b.len() + 1;
    let mut lcs = vec![0u32; (a.len() + 1) * w];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            lcs[i * w + j] = if a[i] == b[j] {
                lcs[(i + 1) * w + j + 1] + 1
            } else {
                lcs[(i + 1) * w + j].max(lcs[i * w + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            i += 1;
            j += 1;
        } else if j == b.len() || (i < a.len() && lcs[(i + 1) * w + j] >= lcs[i * w + j + 1]) {
            out.push(removed(i));
            i += 1;
        } else {
            out.push(added(j));
            j += 1;
        }
    }
    out
}

/// "3 minutes ago", for a copy taken at Unix second `taken`.
fn ago(taken: u64) -> String {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let s = now.saturating_sub(taken);
    let (n, unit) = match s {
        0..=59 => return "just now".into(),
        60..=3599 => (s / 60, "minute"),
        3600..=86399 => (s / 3600, "hour"),
        _ => (s / 86400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Fix,
    Suppress,
    Baseline,
    /// A verdict on a PC006 value: `y` real secret, `h` harmless; `n` cancels like everywhere. Nothing in the workflow changes.
    Label,
    /// Put an earlier copy from `.pipechecker-backups/` back; `[` and `]` choose which copy.
    Restore,
    /// Take one finding out of the baseline file again (`b` on a finding the baseline hides).
    Unbaseline,
}

/// A change waiting for `y` or `n`. Nothing has been written while this exists.
pub struct Preview {
    pub kind: Kind,
    /// The workflow file the change is about.
    pub path: String,
    /// How many fixes (for `Kind::Fix`); 1 otherwise.
    pub count: usize,
    pub edits: Vec<Edit>,
    /// A heading and lines under the diff: what the fix leaves alone, or how far a suppression reaches.
    pub notes_title: &'static str,
    pub notes: Vec<String>,
    pub scroll: usize,
    /// The file as the preview was built from it; `y` refuses to write if the file no longer matches.
    original: String,
    /// What the file becomes (`Fix` and `Suppress`).
    updated: String,
    /// The finding to record, and the baseline file to record it in (`Baseline`).
    issue: Option<Issue>,
    store: String,
    /// The value to give a verdict on (`Label`).
    target: Option<gui_ops::LabelTarget>,
    /// The earlier copies of the file, newest first, and the one shown (`Restore`).
    choices: Vec<gui_ops::BackupCopy>,
    pick: usize,
    /// Every finding to record (`B`); empty for a single one, which is in `issue`.
    batch: Vec<Issue>,
}

impl Preview {
    /// How many lines the diff body takes, for scrolling.
    pub fn body_len(&self) -> usize {
        let notes = if self.notes.is_empty() {
            0
        } else {
            self.notes.len() + 1
        };
        let diff: usize = self.edits.iter().map(Edit::rows).sum();
        diff + notes
    }
}

/// A read-only explanation of the selected finding. Any key closes it, so no key in it can write anything.
pub struct Explain {
    pub title: String,
    pub lines: Vec<String>,
    pub scroll: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Files,
    Findings,
}

pub struct App {
    pub files: Vec<FileEntry>,
    pub file_sel: usize,
    /// Position inside `visible()`, not inside the file's issue list.
    pub finding_sel: usize,
    pub pane: Pane,
    pub severity: Option<Severity>,
    pub query: String,
    pub searching: bool,
    /// One line for the footer, cleared by the next key press.
    pub notice: Option<String>,
    /// The change being previewed, if any. While it is open, keys answer it and nothing else.
    pub preview: Option<Preview>,
    /// The baseline file in use: named on the command line, found in the current folder, or created by `b`.
    baseline: Option<String>,
    /// Where `l` keeps verdicts; `~/.pipechecker/feedback.jsonl` unless set.
    feedback: Option<PathBuf>,
    /// `$VISUAL`, else `$EDITOR`, read once when the browser opens.
    editor: Option<String>,
    /// Set by `e`; the run loop opens it with the terminal handed over, then rescans.
    edit: Option<EditorJob>,
    /// The key list is showing; the next key closes it.
    pub help: bool,
    /// The explanation of the selected finding, while `x` has it open.
    pub explain: Option<Explain>,
    /// `H`: list the findings that comments, the baseline and `off` rules hide, after the others.
    pub show_hidden: bool,
    target: Option<String>,
}

fn rank(severity: &Severity) -> u8 {
    match severity {
        Severity::Error => 0,
        Severity::Warning => 1,
        Severity::Info => 2,
    }
}

fn line_of(issue: &Issue) -> usize {
    issue.location.as_ref().map_or(0, |l| l.line)
}

/// Audit one file the way `pipechecker FILE` does: the file's own comments, then the config file's rule levels.
fn load_entry(
    path: &str,
    options: AuditOptions,
    config: &Config,
    baseline: &mut Option<Baseline>,
) -> FileEntry {
    // Read the time first, so an edit made during the audit is noticed as a change afterwards.
    let modified = modified_at(path);
    let source = std::fs::read_to_string(path).unwrap_or_default();
    match audit_file_with_suppressed(path, options) {
        Ok((mut result, silenced)) => {
            let off = config.split_levels(&mut result.issues);
            let known = baseline
                .as_mut()
                .map_or(Vec::new(), |b| b.split(path, &mut result.issues));
            let order = |i: &Issue| (rank(&i.severity), line_of(i), i.rule_code);
            result.issues.sort_by_key(order);
            let mut hidden: Vec<Hidden> = [
                (Why::Comment, silenced),
                (Why::RuleOff, off),
                (Why::Baseline, known.clone()),
            ]
            .into_iter()
            .flat_map(|(why, issues)| issues.into_iter().map(move |issue| Hidden { why, issue }))
            .collect();
            hidden.sort_by_key(|h| order(&h.issue));
            FileEntry {
                path: path.to_string(),
                source,
                issues: result.issues,
                error: None,
                modified,
                baselined: known.len(),
                hidden,
            }
        }
        Err(e) => FileEntry {
            path: path.to_string(),
            source,
            issues: Vec::new(),
            error: Some(e.to_string()),
            modified,
            baselined: 0,
            hidden: Vec::new(),
        },
    }
}

fn modified_at(path: &str) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Where `.pipechecker-backups/` goes: the folder the program was started in when the file is inside it, else the
/// file's own folder.
fn backup_base(file: &Path) -> (PathBuf, bool) {
    if let Ok(cwd) = std::env::current_dir().and_then(|d| d.canonicalize()) {
        if file.starts_with(&cwd) {
            return (cwd, true);
        }
    }
    (
        file.parent().map(Path::to_path_buf).unwrap_or_default(),
        false,
    )
}

/// Fill a restore preview from the copy it points at: the lines that differ and what will happen.
fn fill_restore(p: &mut Preview) -> Result<(), String> {
    let copy = &p.choices[p.pick];
    let text = std::fs::read_to_string(&copy.path)
        .map_err(|e| format!("cannot read the earlier copy: {e}"))?;
    p.edits = line_diff(&p.original, &text);
    p.notes = vec![
        format!(
            "copy {} of {}, taken {}",
            p.pick + 1,
            p.choices.len(),
            ago(copy.taken)
        ),
        if p.edits.is_empty() {
            "it is the same as the file now: nothing would change".into()
        } else {
            "the file as it is now is kept as a copy first, so u can undo this too".into()
        },
    ];
    p.updated = text;
    Ok(())
}

const EXPLAIN_WIDTH: usize = 76;

/// Break `text` at spaces so no line is longer than `width` characters (a longer word stays whole).
fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

/// What identifies a finding across a rescan: its line moves when the file is edited, the rest rarely does.
fn fingerprint(issue: &Issue) -> (Option<&'static str>, Option<String>, String) {
    (
        issue.rule_code,
        issue.location.as_ref().and_then(|l| l.job.clone()),
        issue.message.clone(),
    )
}

/// The audit options a scan uses: the project's configured rules.
fn audit_options() -> Result<AuditOptions, String> {
    Ok(AuditOptions {
        check_docker_images: true,
        strict_mode: false,
        rules: Some(crate::config::try_load()?.rules),
    })
}

/// Audit every file `target` names: one workflow file, a folder to search, or (None) the current folder.
fn scan(target: Option<&str>, baseline: Option<&str>) -> Result<Vec<FileEntry>, String> {
    let config = crate::config::try_load()?;
    // Read fresh on every scan, like the command line reads it on every run. A file that is not there yet is an
    // empty baseline: `b` creates it.
    let mut baseline = baseline
        .map(|p| {
            if Path::new(p).exists() {
                Baseline::read(p)
            } else {
                Ok(Baseline::default())
            }
        })
        .transpose()?;
    let options = AuditOptions {
        check_docker_images: true,
        strict_mode: false,
        rules: Some(config.rules),
    };
    let paths: Vec<String> = match target {
        Some(t) if Path::new(t).is_file() => vec![t.to_string()],
        Some(t) if Path::new(t).is_dir() => files_in_folder(Path::new(t)),
        Some(t) => return Err(format!("{t}: no such file or folder")),
        None => files_in_folder(Path::new(".")),
    };
    let multi = paths.len() > 1;
    Ok(paths
        .iter()
        .filter(|p| !(multi && config.should_ignore(p)))
        .map(|p| load_entry(p, options, &config, &mut baseline))
        .collect())
}

impl App {
    /// Build the browser for `target`: one workflow file, a folder to search, or (None) the current folder.
    pub fn open(target: Option<&str>) -> Result<App, String> {
        App::open_with(target, None)
    }

    /// Like `open`, hiding the findings the baseline file at `baseline` already records, the way
    /// `pipechecker --baseline FILE` does. An unreadable baseline is an error, as on the command line; one that does
    /// not exist yet is empty, and `b` creates it.
    pub fn open_with(target: Option<&str>, baseline: Option<&str>) -> Result<App, String> {
        let mut app = App::from_files(scan(target, baseline)?);
        app.target = target.map(str::to_string);
        app.baseline = baseline.map(str::to_string);
        app.editor = std::env::var("VISUAL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| {
                std::env::var("EDITOR")
                    .ok()
                    .filter(|v| !v.trim().is_empty())
            });
        Ok(app)
    }

    pub fn from_files(files: Vec<FileEntry>) -> App {
        App {
            files,
            file_sel: 0,
            finding_sel: 0,
            pane: Pane::Files,
            severity: None,
            query: String::new(),
            searching: false,
            notice: None,
            preview: None,
            baseline: None,
            feedback: None,
            editor: None,
            edit: None,
            help: false,
            explain: None,
            show_hidden: false,
            target: None,
        }
    }

    /// True when a listed file was edited, replaced or removed since it was audited. Files that appear later are
    /// not noticed here; `r` finds them.
    pub fn changed(&self) -> bool {
        self.files
            .iter()
            .any(|f| modified_at(&f.path) != f.modified)
    }

    /// Audit everything again. The cursor stays on the same file and, when it is still reported, the same finding;
    /// the pane, the severity filter and the search are kept. On failure the old results stay on screen.
    pub fn rescan(&mut self) -> Result<(), String> {
        let files = scan(self.target.as_deref(), self.baseline.as_deref())?;
        let path = self.current_file().map(|f| f.path.clone());
        let finding = self.selected_issue().map(fingerprint);
        let old_sel = self.finding_sel;
        self.files = files;
        self.file_sel = path
            .and_then(|p| self.files.iter().position(|f| f.path == p))
            .unwrap_or(self.file_sel)
            .min(self.files.len().saturating_sub(1));
        let shown = self.visible();
        let same = finding.and_then(|want| {
            let file = self.current_file()?;
            shown
                .iter()
                .enumerate()
                .filter(|(_, n)| fingerprint(self.row(file, **n).0) == want)
                .map(|(pos, _)| pos)
                .min_by_key(|pos| pos.abs_diff(old_sel))
        });
        self.finding_sel = same.unwrap_or(old_sel).min(shown.len().saturating_sub(1));
        Ok(())
    }

    /// Read the selected file from disk, not from the audit, so a preview shows what `y` would change.
    fn selected_source(&mut self) -> Option<(String, String)> {
        let Some(file) = self.current_file() else {
            self.notice = Some("no file selected".into());
            return None;
        };
        let path = file.path.clone();
        match std::fs::read_to_string(&path) {
            Ok(text) => Some((path, text)),
            Err(e) => {
                self.notice = Some(format!("cannot read {path}: {e}"));
                None
            }
        }
    }

    /// Build the fix for the selected file and open the preview.
    pub fn preview_fix(&mut self) {
        let Some((path, original)) = self.selected_source() else {
            return;
        };
        let result = fix_content(&original);
        let warnings = result.warnings.clone();
        if result.fixed == 0 {
            self.notice = Some(if warnings.is_empty() {
                format!("nothing to fix in {path}: it pins known actions and :latest images only")
            } else {
                format!("nothing to fix in {path}: {}", warnings.join("; "))
            });
            return;
        }
        let updated = fixed_text(&original, &result);
        let edits = original
            .lines()
            .zip(updated.lines())
            .enumerate()
            .filter(|(_, (old, new))| old != new)
            .map(|(n, (old, new))| Edit {
                line: n + 1,
                old: old.to_string(),
                new: new.to_string(),
            })
            .collect();
        self.preview = Some(Preview {
            kind: Kind::Fix,
            path,
            count: result.fixed,
            edits,
            notes_title: "left alone:",
            notes: warnings,
            scroll: 0,
            original,
            updated,
            issue: None,
            store: String::new(),
            target: None,
            choices: Vec::new(),
            pick: 0,
            batch: Vec::new(),
        });
    }

    /// `u`: open the preview of putting an earlier copy of the selected file back.
    pub fn preview_restore(&mut self) {
        let Some((path, original)) = self.selected_source() else {
            return;
        };
        let file = Path::new(&path)
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from(&path));
        let (base, _) = backup_base(&file);
        let choices = gui_ops::backups_of(&base, &file);
        if choices.is_empty() {
            self.notice = Some(format!(
                "no earlier copy of {path}: f and s keep one when they write"
            ));
            return;
        }
        let mut preview = Preview {
            kind: Kind::Restore,
            path,
            count: 1,
            edits: Vec::new(),
            notes_title: "restoring:",
            notes: Vec::new(),
            scroll: 0,
            original,
            updated: String::new(),
            issue: None,
            store: String::new(),
            target: None,
            choices,
            pick: 0,
            batch: Vec::new(),
        };
        if let Err(e) = fill_restore(&mut preview) {
            self.notice = Some(e);
            return;
        }
        self.preview = Some(preview);
    }

    /// `[` (older) and `]` (newer) while a restore is open.
    fn step_restore(&mut self, step: isize) {
        let Some(p) = &mut self.preview else {
            return;
        };
        let next = p.pick as isize + step;
        if next < 0 || next as usize >= p.choices.len() {
            self.notice = Some(if step > 0 {
                "that is the oldest copy".into()
            } else {
                "that is the newest copy".into()
            });
            return;
        }
        p.pick = next as usize;
        p.scroll = 0;
        if let Err(e) = fill_restore(p) {
            self.preview = None;
            self.notice = Some(e);
        }
    }

    /// Open the preview of the comment that silences the selected finding.
    pub fn preview_suppress(&mut self) {
        let Some(issue) = self.selected_issue().cloned() else {
            self.notice = Some("no finding selected".into());
            return;
        };
        if self.refuse_hidden("s adds a comment") {
            return;
        }
        let Some((path, original)) = self.selected_source() else {
            return;
        };
        match suppress::add_comment(&original, &issue) {
            Ok(s) => {
                self.preview = Some(Preview {
                    kind: Kind::Suppress,
                    path,
                    count: 1,
                    edits: vec![Edit {
                        line: s.line,
                        old: String::new(),
                        new: s.comment,
                    }],
                    notes_title: "silences:",
                    notes: vec![s.scope],
                    scroll: 0,
                    original,
                    updated: s.text,
                    issue: None,
                    store: String::new(),
                    target: None,
                    choices: Vec::new(),
                    pick: 0,
                    batch: Vec::new(),
                });
            }
            Err(e) => self.notice = Some(format!("cannot suppress: {e}")),
        }
    }

    /// The selected finding's rule code and every listed (not hidden) finding of that rule in the current file.
    fn same_rule(&mut self, key: &str) -> Option<(&'static str, Vec<Issue>)> {
        let Some(issue) = self.selected_issue().cloned() else {
            self.notice = Some("no finding selected".into());
            return None;
        };
        if self.refuse_hidden(&format!("{key} acts")) {
            return None;
        }
        let code = issue.rule_code.or_else(|| {
            self.notice = Some("this finding has no rule code".into());
            None
        })?;
        let file = self.current_file()?;
        let all: Vec<Issue> = file
            .issues
            .iter()
            .filter(|i| i.rule_code == Some(code))
            .cloned()
            .collect();
        Some((code, all))
    }

    /// `S`: one preview of the comments that silence every finding of the selected rule in this file.
    pub fn preview_suppress_all(&mut self) {
        let Some((code, issues)) = self.same_rule("S") else {
            return;
        };
        let Some((path, original)) = self.selected_source() else {
            return;
        };
        let batch = match suppress::add_comments(&original, &issues) {
            Ok(b) => b,
            Err(e) => {
                self.notice = Some(format!("cannot suppress: {e}"));
                return;
            }
        };
        // The comments are only offered when auditing the new text shows exactly that rule's findings gone.
        let check = audit_options().and_then(|options| {
            let before = crate::audit_content_at(&original, Path::new(&path), options)
                .map_err(|e| e.to_string())?;
            let after = crate::audit_content_at(&batch.text, Path::new(&path), options)
                .map_err(|e| e.to_string())?;
            Ok((before.issues, after.issues))
        });
        let (before, after) = match check {
            Ok(pair) => pair,
            Err(e) => {
                self.notice = Some(format!("cannot suppress: {e}"));
                return;
            }
        };
        // Every other rule's findings must be untouched, and each selected finding must be gone. Other findings of
        // this rule may go too (a file-wide comment) or stay (a baselined one in another job), so they are not compared.
        let rest = |issues: &[Issue]| {
            let mut v: Vec<_> = issues
                .iter()
                .filter(|i| i.rule_code != Some(code))
                .map(fingerprint)
                .collect();
            v.sort();
            v
        };
        let mut left: std::collections::HashMap<_, isize> = std::collections::HashMap::new();
        for i in before.iter().filter(|i| i.rule_code == Some(code)) {
            *left.entry(fingerprint(i)).or_default() += 1;
        }
        for i in &issues {
            *left.entry(fingerprint(i)).or_default() -= 1;
        }
        for i in after.iter().filter(|i| i.rule_code == Some(code)) {
            *left.entry(fingerprint(i)).or_default() -= 1;
        }
        // `left` is what the audit before had, minus what was selected, minus what the new text still reports: it
        // is negative when a selected finding is still reported.
        if rest(&before) != rest(&after) || left.values().any(|n| *n < 0) {
            self.notice = Some(format!(
                "cannot suppress: the comments would not silence exactly the {code} findings, so nothing is offered"
            ));
            return;
        }
        let silenced = issues.len();
        let mut notes = batch.scopes.clone();
        notes.push(format!(
            "checked by auditing the new text: {silenced} {code} finding(s) go, nothing else changes"
        ));
        self.preview = Some(Preview {
            kind: Kind::Suppress,
            path,
            count: batch.comments.len(),
            edits: batch
                .comments
                .iter()
                .map(|(line, comment)| Edit {
                    line: *line,
                    old: String::new(),
                    new: comment.clone(),
                })
                .collect(),
            notes_title: "silences:",
            notes,
            scroll: 0,
            original,
            updated: batch.text,
            issue: None,
            store: String::new(),
            target: None,
            choices: Vec::new(),
            pick: 0,
            batch: Vec::new(),
        });
    }

    /// `B`: one preview of recording every finding of the selected rule in this file in the baseline file.
    pub fn preview_baseline_all(&mut self) {
        let Some((code, issues)) = self.same_rule("B") else {
            return;
        };
        let Some(path) = self.current_file().map(|f| f.path.clone()) else {
            return;
        };
        let store = self
            .baseline
            .clone()
            .unwrap_or_else(|| DEFAULT_BASELINE.to_string());
        let mut groups: Vec<(String, usize)> = Vec::new();
        for i in &issues {
            let job = i
                .location
                .as_ref()
                .and_then(|l| l.job.as_deref())
                .unwrap_or("-");
            let text = format!("{code}  job {job}  {}", i.message);
            match groups.iter_mut().find(|(t, _)| *t == text) {
                Some((_, n)) => *n += 1,
                None => groups.push((text, 1)),
            }
        }
        self.preview = Some(Preview {
            kind: Kind::Baseline,
            count: issues.len(),
            edits: groups
                .into_iter()
                .map(|(text, n)| Edit {
                    line: 0,
                    old: String::new(),
                    new: if n > 1 {
                        format!("{text}  (x{n})")
                    } else {
                        text
                    },
                })
                .collect(),
            notes_title: "then:",
            notes: vec![
                format!(
                    "{} finding(s) of {code} in {path} stop being reported",
                    issues.len()
                ),
                format!(
                    "pipechecker --baseline {store} hides them too; without that flag they stay"
                ),
            ],
            scroll: 0,
            original: String::new(),
            updated: String::new(),
            issue: issues.first().cloned(),
            store,
            path,
            target: None,
            choices: Vec::new(),
            pick: 0,
            batch: issues,
        });
    }

    /// Use `editor` (as `$EDITOR` would hold it) for `e`, whatever the environment says.
    pub fn with_editor(mut self, editor: &str) -> App {
        self.editor = Some(editor.to_string());
        self
    }

    /// The editor `e` asked for, once; the run loop calls this after every key.
    pub fn take_edit(&mut self) -> Option<EditorJob> {
        self.edit.take()
    }

    /// Ask to open the selected file at the selected finding's line.
    fn request_edit(&mut self) {
        let Some(file) = self.current_file() else {
            self.notice = Some("no file selected".into());
            return;
        };
        let path = file.path.clone();
        let line = self.selected_issue().map_or(1, line_of);
        let Some(editor) = self.editor.clone() else {
            self.notice = Some("e opens your editor: set $EDITOR (or $VISUAL) first".into());
            return;
        };
        self.edit = editor_job(&editor, &path, line);
    }

    /// Keep verdicts in `file` instead of `~/.pipechecker/feedback.jsonl`.
    pub fn with_feedback(mut self, file: PathBuf) -> App {
        self.feedback = Some(file);
        self
    }

    /// The one value in `source` that the PC006 finding `issue` is about. Says why in the footer when there is not
    /// exactly one; `what` finishes "so ... cannot tell them apart here".
    fn secret_target(
        &mut self,
        issue: &Issue,
        source: &str,
        path: &str,
        what: &str,
    ) -> Option<gui_ops::LabelTarget> {
        let use_ml = crate::config::try_load().map_or(true, |c| c.rules.ml_secret_detection);
        let targets = match gui_ops::label_targets(source, use_ml) {
            Ok(t) => t,
            Err(e) => {
                self.notice = Some(format!("cannot read the values of {path}: {e}"));
                return None;
            }
        };
        let job = issue.location.as_ref().and_then(|l| l.job.clone());
        let same_job = |t: &gui_ops::LabelTarget| {
            t.job.as_deref().filter(|j| !j.is_empty()) == job.as_deref().filter(|j| !j.is_empty())
        };
        let mut hits: Vec<gui_ops::LabelTarget> = targets
            .into_iter()
            .filter(|t| t.flagged && same_job(t) && t.is_reported_as(&issue.message))
            .collect();
        if hits.len() > 1 {
            self.notice = Some(format!(
                "{} values share this name in this job, so {what} cannot tell them apart here: use the dashboard",
                hits.len()
            ));
            return None;
        }
        let target = hits.pop();
        if target.is_none() {
            self.notice = Some("this value is not in the file any more: press r to rescan".into());
        }
        target
    }

    /// `x`: say what the selected finding means and, for a hardcoded secret, what each part of the detector made of it.
    pub fn open_explain(&mut self) {
        let Some(issue) = self.selected_issue().cloned() else {
            self.notice = Some("no finding selected".into());
            return;
        };
        let Some(code) = issue.rule_code else {
            self.notice = Some("this finding has no rule code to explain".into());
            return;
        };
        let Some(rule) = crate::explain::rule(code) else {
            self.notice = Some(format!("no explanation for {code}"));
            return;
        };
        let mut lines = wrap_text(rule.detail, EXPLAIN_WIDTH);
        lines.push(String::new());
        lines.extend(wrap_text(
            &format!("This finding: {}", issue.message),
            EXPLAIN_WIDTH,
        ));
        if let Some(l) = &issue.location {
            let job = l
                .job
                .as_deref()
                .map_or(String::new(), |j| format!(", job {j}"));
            lines.push(format!("  line {}{job}", l.line));
        }
        if let Some(why) = self.selected_why() {
            lines.push(format!(
                "  hidden: {}",
                match why {
                    Why::Comment => "a # pipechecker: ignore comment in the file silences it",
                    Why::Baseline => "the baseline file already records it",
                    Why::RuleOff => "its rule is off in .pipecheckerrc.yml (or off by default)",
                }
            ));
        }
        if code == "PC006" {
            lines.push(String::new());
            lines.extend(self.detector_lines(&issue));
        }
        self.explain = Some(Explain {
            title: format!("{code}: {}", rule.title),
            lines,
            scroll: 0,
        });
    }

    /// The learned detector's parts for a PC006 finding, from the same trace the dashboard shows.
    fn detector_lines(&mut self, issue: &Issue) -> Vec<String> {
        use crate::auditors::secret_model;
        let Some(score) = issue.ml_score else {
            return vec![
                "The learned detector did not decide this one: the rule-based check flagged it"
                    .into(),
                "(or the detector is switched off with ml_secret_detection: false).".into(),
            ];
        };
        let Some((path, source)) = self.selected_source() else {
            return Vec::new();
        };
        let Some(target) = self.secret_target(issue, &source, &path, "the detector's parts") else {
            return vec![format!(
                "Detector score {score:.2}; the parts are not shown (see the footer after you close this)."
            )];
        };
        let Some(trace) = gui_ops::trace_of(&source, &target) else {
            return vec![format!(
                "Detector score {score:.2}; the value changed since the scan: press r."
            )];
        };
        let pct = |z: f32| format!("{:>3.0}%", 100.0 / (1.0 + (-z).exp()));
        let mut out = vec![
            format!(
                "The detector on {} = {} ({} chars): two models vote.",
                target.key, target.preview, target.length
            ),
            format!("  network   {}   64 hidden units", pct(trace.z)),
            format!("  forest    {}   200 trees", pct(trace.forest_z)),
        ];
        if trace.wrapped {
            out.insert(
                0,
                "Found inside the value (decoded or unwrapped); what follows is about that part."
                    .into(),
            );
        }
        if trace.user_shift != 0.0 {
            out.push(format!(
                "  team head shifts the combined logit by {:+.2} (ml_user_weights)",
                trace.user_shift
            ));
        }
        out.push(format!("  together  {:>3.0}%", 100.0 * trace.score));
        out.push(format!(
            "A value the rule-based check also suspects is flagged from {:.0}%; any value from {:.0}%.",
            100.0 * secret_model::confirm_threshold(),
            100.0 * secret_model::sure_threshold()
        ));
        let (low, high) = secret_model::unsure_band();
        out.push(format!(
            "Unsure band {:.0}% to {:.0}% (95% coverage on data like the training data): this one is {}.",
            100.0 * low,
            100.0 * high,
            if trace.unsure {
                "inside it, so press v and give your verdict"
            } else {
                "outside it"
            }
        ));
        out.push("The forest looked mostly at (+ toward secret, - toward not):".into());
        for r in &trace.forest_top {
            out.push(format!("  {:+.2}  {}", r.push, r.input));
        }
        if let Some(heat) = gui_ops::heat_of(&source, &target) {
            out.push(
                "Where in the value: one mark per character, taller pushes toward secret.".into(),
            );
            out.extend(
                heat_marks(&heat)
                    .chunks(60)
                    .map(|row| format!("  {}", row.iter().collect::<String>())),
            );
        }
        out
    }

    /// Open the question "is this PC006 value a real secret?" for the selected finding.
    pub fn preview_label(&mut self) {
        let Some(issue) = self.selected_issue().cloned() else {
            self.notice = Some("no finding selected".into());
            return;
        };
        if issue.rule_code != Some("PC006") {
            self.notice =
                Some("v gives a verdict on hardcoded-secret findings (PC006) only".into());
            return;
        }
        if self.refuse_hidden("v gives a verdict") {
            return;
        }
        let Some((path, source)) = self.selected_source() else {
            return;
        };
        let Some(target) = self.secret_target(&issue, &source, &path, "a verdict") else {
            return;
        };
        let store = self
            .feedback
            .clone()
            .or_else(gui_ops::feedback_path)
            .map_or_else(
                || "(no home folder)".to_string(),
                |p| p.display().to_string(),
            );
        let score = target
            .score
            .map_or(String::new(), |s| format!(", detector score {s:.2}"));
        self.preview = Some(Preview {
            kind: Kind::Label,
            count: 1,
            edits: Vec::new(),
            notes_title: "value:",
            notes: vec![
                format!(
                    "{} = {} ({} chars{score})",
                    target.key, target.preview, target.length
                ),
                "The verdict is kept as the model's input features, never as the value:".into(),
                format!("  {store}"),
            ],
            scroll: 0,
            original: String::new(),
            updated: String::new(),
            issue: Some(issue),
            store: String::new(),
            path,
            target: Some(target),
            choices: Vec::new(),
            pick: 0,
            batch: Vec::new(),
        });
    }

    /// Keep the verdict through the same function the dashboard uses.
    fn record_label(&mut self, preview: &Preview, label: &str) -> Option<String> {
        let target = preview.target.as_ref()?;
        let file = Path::new(&preview.path)
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from(&preview.path));
        let (base, _) = backup_base(&file);
        let rel = file.strip_prefix(&base).unwrap_or(&file);
        let Some(store) = self.feedback.clone().or_else(gui_ops::feedback_path) else {
            return Some("verdict not saved: no home folder to keep it in".into());
        };
        let body = serde_json::json!({
            "path": rel.to_string_lossy().replace('\\', "/"),
            "job": target.job,
            "key": target.key,
            "place": target.place,
            "occurrence": target.occurrence,
            "length": target.length,
            "preview": target.preview,
            "label": label,
        });
        Some(match gui_ops::save_label(&store, &base, &body) {
            Ok(summary) => format!(
                "saved: {} is {}. {} verdict(s) so far in {}",
                target.key,
                if label == "secret" {
                    "a real secret"
                } else {
                    "not a secret"
                },
                summary["labelled"],
                store.display()
            ),
            Err(e) => format!("verdict not saved: {e}"),
        })
    }

    /// Open the preview of recording the selected finding in the baseline file.
    pub fn preview_baseline(&mut self) {
        let Some(issue) = self.selected_issue().cloned() else {
            self.notice = Some("no finding selected".into());
            return;
        };
        let Some(path) = self.current_file().map(|f| f.path.clone()) else {
            return;
        };
        let why = self.selected_why();
        if matches!(why, Some(Why::Comment | Why::RuleOff)) {
            self.refuse_hidden("b records a finding");
            return;
        }
        let store = self
            .baseline
            .clone()
            .unwrap_or_else(|| DEFAULT_BASELINE.to_string());
        let job = issue
            .location
            .as_ref()
            .and_then(|l| l.job.as_deref())
            .unwrap_or("-");
        let entry = format!(
            "{}  job {job}  {}",
            issue.rule_code.unwrap_or("-"),
            issue.message
        );
        let forget = why == Some(Why::Baseline);
        self.preview = Some(Preview {
            kind: if forget {
                Kind::Unbaseline
            } else {
                Kind::Baseline
            },
            count: 1,
            edits: vec![if forget {
                Edit {
                    line: 0,
                    old: entry,
                    new: String::new(),
                }
            } else {
                Edit {
                    line: 0,
                    old: String::new(),
                    new: entry,
                }
            }],
            notes_title: "then:",
            notes: if forget {
                vec![
                    format!("one recording of this finding in {path} is taken out of {store}"),
                    "the finding is reported again, here and with --baseline".to_string(),
                ]
            } else {
                vec![
                    format!("this finding in {path} stops being reported"),
                    format!(
                        "pipechecker --baseline {store} hides it too; without that flag it stays"
                    ),
                ]
            },
            scroll: 0,
            original: String::new(),
            updated: String::new(),
            issue: Some(issue),
            store,
            path,
            target: None,
            choices: Vec::new(),
            pick: 0,
            batch: Vec::new(),
        });
    }

    /// Carry out the open preview. Writes nothing when the file changed since the preview or the backup failed.
    fn apply_preview(&mut self) {
        let Some(preview) = self.preview.take() else {
            return;
        };
        let said = match preview.kind {
            Kind::Baseline => self.record_in_baseline(&preview),
            Kind::Unbaseline => self.forget_in_baseline(&preview),
            Kind::Label => None,
            Kind::Fix | Kind::Suppress | Kind::Restore => self.write_workflow(&preview),
        };
        if let Some(said) = said {
            self.notice = Some(said);
        }
    }

    /// Back up the workflow file and write the new text. `None` when it already said why it did not (a rescan notice).
    fn write_workflow(&mut self, preview: &Preview) -> Option<String> {
        let name = &preview.path;
        if preview.kind == Kind::Restore && preview.updated == preview.original {
            return Some(format!(
                "{name} is already the same as that copy: nothing written"
            ));
        }
        if std::fs::read_to_string(name).ok().as_deref() != Some(preview.original.as_str()) {
            let _ = self.rescan();
            return Some(format!(
                "{name} changed since the preview: nothing written, rescanned"
            ));
        }
        let file = Path::new(name)
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from(name));
        let (base, in_cwd) = backup_base(&file);
        let Some(kept) = gui_ops::backup(&base, &file) else {
            return Some(format!("could not back up {name}: nothing written"));
        };
        if let Err(e) = crate::fix::replace_file(&file, &preview.updated) {
            return Some(format!("could not write {name}: {e}"));
        }
        // Short when it sits under the current folder; otherwise say which folder holds it.
        let kept = if in_cwd {
            kept
        } else {
            format!("{} in {}", kept, base.display())
        };
        let what = match preview.kind {
            Kind::Fix => format!("fixed {} in {name}", preview.count),
            Kind::Restore => {
                let when = preview
                    .choices
                    .get(preview.pick)
                    .map_or(String::new(), |c| format!(" taken {}", ago(c.taken)));
                format!("restored {name} to the copy{when}")
            }
            _ if preview.count > 1 => format!("added {} comments to {name}", preview.count),
            _ => format!("added a comment to {name}"),
        };
        Some(match self.rescan() {
            Ok(()) => format!("{what}, backup {kept}"),
            Err(e) => format!("{what}, but the rescan failed: {e}"),
        })
    }

    /// Add the previewed finding to the baseline file (created if it is not there) and rescan.
    fn record_in_baseline(&mut self, preview: &Preview) -> Option<String> {
        let issue = preview.issue.as_ref()?;
        let store = &preview.store;
        let mut baseline = if Path::new(store).exists() {
            match Baseline::read(store) {
                Ok(b) => b,
                Err(e) => return Some(format!("{e}: nothing written")),
            }
        } else {
            Baseline::default()
        };
        let all = if preview.batch.is_empty() {
            std::slice::from_ref(issue)
        } else {
            &preview.batch
        };
        for one in all {
            baseline.add(&preview.path, one);
        }
        if let Err(e) = baseline.write(store) {
            return Some(format!("{e}: nothing written"));
        }
        self.baseline = Some(store.clone());
        Some(match self.rescan() {
            Ok(()) if all.len() > 1 => format!(
                "baselined {} {} findings in {}: recorded in {store}",
                all.len(),
                issue.rule_code.unwrap_or(""),
                preview.path
            ),
            Ok(()) => format!(
                "baselined {} in {}: recorded in {store}",
                issue.rule_code.unwrap_or("finding"),
                preview.path
            ),
            Err(e) => format!("recorded in {store}, but the rescan failed: {e}"),
        })
    }

    /// Take the finding of `preview` out of the baseline file again.
    fn forget_in_baseline(&mut self, preview: &Preview) -> Option<String> {
        let issue = preview.issue.as_ref()?;
        let store = &preview.store;
        let mut baseline = match Baseline::read(store) {
            Ok(b) => b,
            Err(e) => return Some(format!("{e}: nothing written")),
        };
        if !baseline.remove(&preview.path, issue) {
            let _ = self.rescan();
            return Some(format!(
                "{store} has no recording of this finding any more: nothing written, rescanned"
            ));
        }
        if let Err(e) = baseline.write(store) {
            return Some(format!("{e}: nothing written"));
        }
        Some(match self.rescan() {
            Ok(()) => format!(
                "{} in {} is reported again: taken out of {store}",
                issue.rule_code.unwrap_or("finding"),
                preview.path
            ),
            Err(e) => format!("taken out of {store}, but the rescan failed: {e}"),
        })
    }

    /// `H`: show or hide the findings that comments, the baseline and `off` rules keep out of the list.
    pub fn toggle_hidden(&mut self) {
        let total: usize = self.files.iter().map(|f| f.hidden.len()).sum();
        if total == 0 && !self.show_hidden {
            self.notice =
                Some("nothing is hidden: no comments, baseline or off rules apply".into());
            return;
        }
        let kept = self.selected_issue().map(fingerprint);
        self.show_hidden = !self.show_hidden;
        let shown = self.visible();
        let same = kept.and_then(|want| {
            let file = self.current_file()?;
            shown
                .iter()
                .position(|n| fingerprint(self.row(file, *n).0) == want)
        });
        self.finding_sel = same
            .unwrap_or(self.finding_sel)
            .min(shown.len().saturating_sub(1));
        self.notice = Some(if self.show_hidden {
            "hidden findings shown after the others, tagged with why".into()
        } else {
            "hidden findings are out of the list again".into()
        });
    }

    /// Say that a write is not offered for a hidden finding. `true` when the selected finding is hidden.
    fn refuse_hidden(&mut self, what: &str) -> bool {
        let Some(why) = self.selected_why() else {
            return false;
        };
        self.notice = Some(format!(
            "this finding is hidden ({}): {what} only for findings in the list; H hides these again",
            why.label()
        ));
        true
    }

    fn preview_key(&mut self, code: KeyCode) {
        // The question of a verdict has two answers. `n` means "cancel" in every other preview, so it must not
        // answer here: the harmless verdict has its own key.
        if self.preview.as_ref().is_some_and(|p| p.kind == Kind::Label) {
            if let KeyCode::Char(c @ ('y' | 'h')) = code {
                if let Some(preview) = self.preview.take() {
                    let label = if c == 'y' { "secret" } else { "not_secret" };
                    self.notice = self.record_label(&preview, label);
                }
                return;
            }
        }
        if self
            .preview
            .as_ref()
            .is_some_and(|p| p.kind == Kind::Restore)
        {
            let step = match code {
                KeyCode::Char('[') => Some(1isize),
                KeyCode::Char(']') => Some(-1),
                _ => None,
            };
            if let Some(step) = step {
                self.step_restore(step);
                return;
            }
        }
        match code {
            // Only `y` goes ahead. Enter means "switch pane" everywhere else, so it must not write here.
            KeyCode::Char('y') => self.apply_preview(),
            KeyCode::Char('n') | KeyCode::Esc | KeyCode::Char('q') => {
                self.preview = None;
                self.notice = Some("cancelled: nothing written".into());
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if let Some(p) = &mut self.preview {
                    p.scroll = (p.scroll + 1).min(p.body_len().saturating_sub(1));
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if let Some(p) = &mut self.preview {
                    p.scroll = p.scroll.saturating_sub(1);
                }
            }
            _ => {}
        }
    }

    /// Rescan and say why in the footer.
    pub fn reload(&mut self, why: &str) {
        self.notice = Some(match self.rescan() {
            Ok(()) => format!("{why}: {} file(s)", self.files.len()),
            Err(e) => {
                // Without this the next check would find the same change and fail again, every second. Wait for
                // the next real change, or for `r`.
                for file in &mut self.files {
                    file.modified = modified_at(&file.path);
                }
                format!("rescan failed: {e}")
            }
        });
    }

    pub fn current_file(&self) -> Option<&FileEntry> {
        self.files.get(self.file_sel)
    }

    /// The findings of `file` the browser lists: its own, and with `H` the hidden ones after them, each with the
    /// reason it is hidden (`None` for a finding the command line prints too).
    pub fn rows<'a>(&self, file: &'a FileEntry) -> Vec<(&'a Issue, Option<Why>)> {
        let own = file.issues.iter().map(|i| (i, None));
        if self.show_hidden {
            own.chain(file.hidden.iter().map(|h| (&h.issue, Some(h.why))))
                .collect()
        } else {
            own.collect()
        }
    }

    fn row<'a>(&self, file: &'a FileEntry, n: usize) -> (&'a Issue, Option<Why>) {
        self.rows(file)[n]
    }

    /// Indices into [`App::rows`] that pass the severity filter and the search text.
    pub fn visible(&self) -> Vec<usize> {
        let Some(file) = self.current_file() else {
            return Vec::new();
        };
        let needle = self.query.to_lowercase();
        self.rows(file)
            .into_iter()
            .map(|(i, _)| i)
            .enumerate()
            .filter(|(_, i)| self.severity.is_none() || self.severity.as_ref() == Some(&i.severity))
            .filter(|(_, i)| {
                needle.is_empty() || {
                    let job = i.location.as_ref().and_then(|l| l.job.as_deref());
                    [Some(i.message.as_str()), i.rule_code, job]
                        .into_iter()
                        .flatten()
                        .any(|text| text.to_lowercase().contains(&needle))
                }
            })
            .map(|(n, _)| n)
            .collect()
    }

    pub fn selected_issue(&self) -> Option<&Issue> {
        let file = self.current_file()?;
        let n = *self.visible().get(self.finding_sel)?;
        self.rows(file).get(n).map(|(i, _)| *i)
    }

    /// Why the selected finding is hidden, or `None` for one the command line prints too.
    pub fn selected_why(&self) -> Option<Why> {
        let file = self.current_file()?;
        let n = *self.visible().get(self.finding_sel)?;
        self.rows(file).get(n).and_then(|(_, w)| *w)
    }

    /// Source lines around the selected finding as (line number, text, is the finding's own line).
    pub fn context(&self, radius: usize) -> Vec<(usize, &str, bool)> {
        let (Some(file), Some(issue)) = (self.current_file(), self.selected_issue()) else {
            return Vec::new();
        };
        let line = line_of(issue);
        if line == 0 {
            return Vec::new();
        }
        let first = line.saturating_sub(radius).max(1);
        file.source
            .lines()
            .enumerate()
            .map(|(n, text)| (n + 1, text))
            .filter(|(n, _)| (first..=line + radius).contains(n))
            .map(|(n, text)| (n, text, n == line))
            .collect()
    }

    fn move_by(&mut self, delta: isize) {
        match self.pane {
            Pane::Files => {
                let last = self.files.len().saturating_sub(1);
                let next = self.file_sel.saturating_add_signed(delta).min(last);
                if next != self.file_sel {
                    self.file_sel = next;
                    self.finding_sel = 0;
                }
            }
            Pane::Findings => {
                let last = self.visible().len().saturating_sub(1);
                self.finding_sel = self.finding_sel.saturating_add_signed(delta).min(last);
            }
        }
    }

    fn set_severity(&mut self, wanted: Option<Severity>) {
        self.severity = if self.severity == wanted {
            None
        } else {
            wanted
        };
        self.finding_sel = 0;
    }

    /// Handle a key; returns false to quit.
    pub fn key(&mut self, code: KeyCode) -> bool {
        self.notice = None;
        // The key list answers to any key, so `q` here closes it instead of quitting.
        if self.help {
            self.help = false;
            return true;
        }
        if self.preview.is_some() {
            self.preview_key(code);
            return true;
        }
        if let Some(e) = &mut self.explain {
            match code {
                KeyCode::Down | KeyCode::Char('j') => {
                    e.scroll = (e.scroll + 1).min(e.lines.len().saturating_sub(1));
                }
                KeyCode::Up | KeyCode::Char('k') => e.scroll = e.scroll.saturating_sub(1),
                _ => self.explain = None,
            }
            return true;
        }
        if self.searching {
            match code {
                KeyCode::Enter => self.searching = false,
                KeyCode::Esc => {
                    self.searching = false;
                    self.query.clear();
                }
                KeyCode::Backspace => {
                    self.query.pop();
                }
                KeyCode::Char(c) => self.query.push(c),
                _ => {}
            }
            self.finding_sel = 0;
            return true;
        }
        match code {
            KeyCode::Char('q') => return false,
            KeyCode::Esc => match self.pane {
                Pane::Findings => self.pane = Pane::Files,
                Pane::Files => return false,
            },
            KeyCode::Down | KeyCode::Char('j') => self.move_by(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_by(-1),
            KeyCode::PageDown => self.move_by(10),
            KeyCode::PageUp => self.move_by(-10),
            KeyCode::Char('g') | KeyCode::Home => self.move_by(isize::MIN / 2),
            KeyCode::Char('G') | KeyCode::End => self.move_by(isize::MAX / 2),
            KeyCode::Enter | KeyCode::Right | KeyCode::Char('l') => self.pane = Pane::Findings,
            KeyCode::Left | KeyCode::Char('h') => self.pane = Pane::Files,
            KeyCode::Tab | KeyCode::BackTab => {
                self.pane = match self.pane {
                    Pane::Files => Pane::Findings,
                    Pane::Findings => Pane::Files,
                }
            }
            KeyCode::Char('1') => self.set_severity(Some(Severity::Error)),
            KeyCode::Char('2') => self.set_severity(Some(Severity::Warning)),
            KeyCode::Char('3') => self.set_severity(Some(Severity::Info)),
            KeyCode::Char('0') => self.set_severity(None),
            KeyCode::Char('/') => self.searching = true,
            KeyCode::Char('r') => self.reload("rescanned"),
            KeyCode::Char('?') => self.help = true,
            KeyCode::Char('e') => self.request_edit(),
            KeyCode::Char('x') => self.open_explain(),
            KeyCode::Char('H') => self.toggle_hidden(),
            KeyCode::Char('S') => self.preview_suppress_all(),
            KeyCode::Char('B') => self.preview_baseline_all(),
            KeyCode::Char('u') => self.preview_restore(),
            KeyCode::Char('f') => self.preview_fix(),
            KeyCode::Char('s') => self.preview_suppress(),
            KeyCode::Char('b') => self.preview_baseline(),
            KeyCode::Char('v') => self.preview_label(),
            _ => {}
        }
        true
    }
}

/// Give the terminal back to the shell: cooked mode, main screen. Safe to call twice.
fn restore_terminal() {
    let _ = disable_raw_mode();
    let _ = execute!(io::stdout(), LeaveAlternateScreen);
}

/// While alive, a panic gives the terminal back before its message prints (on the alternate screen the message
/// would vanish with the screen).
struct HookGuard;

impl HookGuard {
    fn install() -> HookGuard {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            previous(info);
        }));
        HookGuard
    }
}

impl Drop for HookGuard {
    fn drop(&mut self) {
        // take_hook panics when called while panicking, and a panic inside a destructor during unwinding aborts
        if !std::thread::panicking() {
            let _ = std::panic::take_hook();
        }
    }
}

/// Restores the terminal when dropped, so an error or a panic never leaves it in raw mode.
struct RawGuard {
    _hook: HookGuard,
}

impl RawGuard {
    fn enter() -> io::Result<RawGuard> {
        enable_raw_mode()?;
        execute!(io::stdout(), EnterAlternateScreen)?;
        Ok(RawGuard {
            _hook: HookGuard::install(),
        })
    }
}

impl Drop for RawGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

/// Run `job` with the terminal handed over, then take it back.
fn run_editor(job: &EditorJob) -> Result<(), String> {
    restore_terminal();
    let status = std::process::Command::new(&job.program)
        .args(&job.args)
        .status();
    let back = enable_raw_mode()
        .and_then(|()| execute!(io::stdout(), EnterAlternateScreen))
        .map_err(|e| format!("could not return to the browser: {e}"));
    match status {
        Ok(_) => back,
        Err(e) => {
            back?;
            Err(format!("could not run {}: {e}", job.program))
        }
    }
}

/// Run the interactive browser until the user quits.
pub fn run(target: Option<&str>, baseline: Option<&str>) -> io::Result<()> {
    if !io::stdout().is_terminal() {
        eprintln!("pipechecker tui needs an interactive terminal");
        std::process::exit(2);
    }
    // Named on the command line, else the conventional file when it is there; `b` creates it otherwise.
    let found = Path::new(DEFAULT_BASELINE)
        .exists()
        .then_some(DEFAULT_BASELINE);
    let app = App::open_with(target, baseline.or(found)).unwrap_or_else(|e| {
        eprintln!("pipechecker: {e}");
        std::process::exit(2);
    });
    if app.files.is_empty() {
        eprintln!("pipechecker: no workflow files found (pass a file or folder)");
        std::process::exit(2);
    }
    let mut app = app;
    let _guard = RawGuard::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let mut last_check = Instant::now();
    loop {
        if last_check.elapsed() >= Duration::from_secs(1) {
            last_check = Instant::now();
            if app.changed() {
                app.reload("files changed on disk, rescanned");
            }
        }
        terminal.draw(|f| ui::draw(f, &app))?;
        if event::poll(Duration::from_millis(250))? {
            if let Event::Key(k) = event::read()? {
                if k.kind == KeyEventKind::Press && !app.key(k.code) {
                    return Ok(());
                }
                if let Some(job) = app.take_edit() {
                    let outcome = run_editor(&job);
                    terminal.clear()?;
                    match outcome {
                        Ok(()) => app.reload("edited"),
                        Err(e) => app.notice = Some(e),
                    }
                    last_check = Instant::now();
                }
            }
        }
    }
}

/// Heat as bar characters: position by position, never the value itself.
fn heat_marks(heat: &[f32]) -> Vec<char> {
    const BARS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let max = heat.iter().fold(1e-6_f32, |m, &d| m.max(d));
    heat.iter()
        .map(|&d| {
            if d < 0.005 {
                '·'
            } else {
                BARS[(d / max * 7.0).round() as usize]
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui_ops;
    use crate::models::Location;
    use ratatui::backend::TestBackend;

    fn issue(sev: Severity, code: &'static str, line: usize, msg: &str) -> Issue {
        Issue {
            severity: sev,
            message: msg.to_string(),
            location: Some(Location {
                line,
                column: 1,
                job: Some("build".into()),
            }),
            suggestion: None,
            rule_code: Some(code),
            ml_score: None,
        }
    }

    fn entry(name: &str, issues: Vec<Issue>) -> FileEntry {
        FileEntry {
            path: name.into(),
            source: (1..=30).map(|n| format!("line {n}\n")).collect(),
            issues,
            error: None,
            modified: None,
            baselined: 0,
            hidden: Vec::new(),
        }
    }

    fn sample() -> App {
        App::from_files(vec![
            entry(
                "a.yml",
                vec![
                    issue(Severity::Error, "PC006", 5, "hardcoded token"),
                    issue(Severity::Warning, "PC009", 9, "unpinned action"),
                    issue(Severity::Info, "PC011", 12, "no timeout"),
                ],
            ),
            entry(
                "b.yml",
                vec![issue(Severity::Info, "PC011", 3, "no timeout")],
            ),
        ])
    }

    fn frame(app: &App, w: u16, h: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| ui::draw(f, app)).unwrap();
        let buf = term.backend().buffer().clone();
        let mut s = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                s.push_str(buf.get(x, y).symbol());
            }
            s.push('\n');
        }
        s
    }

    #[test]
    fn severity_filter_toggles_and_resets_the_cursor() {
        let mut a = sample();
        a.key(KeyCode::Enter);
        a.key(KeyCode::Down);
        assert_eq!(a.finding_sel, 1);
        a.key(KeyCode::Char('1'));
        assert_eq!(a.visible().len(), 1);
        assert_eq!(a.finding_sel, 0);
        a.key(KeyCode::Char('1'));
        assert_eq!(a.visible().len(), 3);
    }

    #[test]
    fn search_matches_message_rule_and_job() {
        let mut a = sample();
        a.key(KeyCode::Char('/'));
        for c in "pc009".chars() {
            a.key(KeyCode::Char(c));
        }
        assert_eq!(a.visible(), vec![1]);
        a.key(KeyCode::Esc);
        assert!(a.query.is_empty() && !a.searching);
        assert_eq!(a.visible().len(), 3);
    }

    #[test]
    fn typing_q_while_searching_does_not_quit() {
        let mut a = sample();
        a.key(KeyCode::Char('/'));
        assert!(a.key(KeyCode::Char('q')));
        assert_eq!(a.query, "q");
    }

    #[test]
    fn cursor_stays_inside_the_lists() {
        let mut a = sample();
        a.key(KeyCode::Char('G'));
        assert_eq!(a.file_sel, 1);
        a.key(KeyCode::Down);
        assert_eq!(a.file_sel, 1);
        a.key(KeyCode::Char('g'));
        a.key(KeyCode::Enter);
        a.key(KeyCode::Char('G'));
        assert_eq!(a.finding_sel, 2);
        a.key(KeyCode::Down);
        assert_eq!(a.finding_sel, 2);
    }

    #[test]
    fn escape_goes_back_then_quits() {
        let mut a = sample();
        a.key(KeyCode::Enter);
        assert!(a.key(KeyCode::Esc));
        assert_eq!(a.pane, Pane::Files);
        assert!(!a.key(KeyCode::Esc));
        assert!(!sample().key(KeyCode::Char('q')));
    }

    #[test]
    fn context_marks_the_findings_own_line() {
        let mut a = sample();
        a.key(KeyCode::Enter);
        let ctx = a.context(2);
        let lines: Vec<usize> = ctx.iter().map(|c| c.0).collect();
        assert_eq!(lines, vec![3, 4, 5, 6, 7]);
        assert_eq!(ctx.iter().filter(|c| c.2).count(), 1);
        assert!(ctx.iter().any(|c| c.0 == 5 && c.2));
    }

    #[test]
    fn empty_and_failed_files_render_without_panicking() {
        let mut failed = entry("bad.yml", vec![]);
        failed.error = Some("not a pipeline".into());
        let mut a = App::from_files(vec![entry("ok.yml", vec![]), failed]);
        for (w, h) in [(80, 24), (120, 40), (40, 10), (10, 3)] {
            let _ = frame(&a, w, h);
        }
        a.key(KeyCode::Down);
        a.key(KeyCode::Enter);
        assert!(frame(&a, 100, 30).contains("not a pipeline"));
    }

    #[test]
    fn every_pane_and_size_renders() {
        let mut a = sample();
        for (w, h) in [(80, 24), (100, 30), (120, 40), (200, 60)] {
            assert!(frame(&a, w, h).contains("a.yml"));
        }
        a.key(KeyCode::Enter);
        let wide = frame(&a, 120, 40);
        assert!(wide.contains("hardcoded token"));
        assert!(wide.contains("PC006"));
        let narrow = frame(&a, 80, 24);
        assert!(narrow.contains("hardcoded token"));
    }

    /// A folder of real workflow files that is removed when dropped.
    struct Folder(std::path::PathBuf);

    impl Folder {
        fn new(name: &str) -> Folder {
            let dir =
                std::env::temp_dir().join(format!("pipechecker-tui-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }

        fn path(&self, file: &str) -> String {
            self.0.join(file).to_string_lossy().into_owned()
        }

        fn write(&self, file: &str, body: &str) {
            std::fs::write(self.path(file), body).unwrap();
        }

        /// Make the file look edited, whatever the clock's resolution.
        fn touch(&self, file: &str) {
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(self.path(file))
                .unwrap();
            let later = modified_at(&self.path(file)).unwrap() + Duration::from_secs(10);
            f.set_modified(later).unwrap();
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const CLEAN: &str = "on:\n  push: {}\njobs:\n  build:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    steps:\n      - run: echo hi\n";
    const NO_TIMEOUT: &str = "on:\n  push: {}\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n";
    const TWO_JOBS: &str = "on:\n  push: {}\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n  deploy:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo bye\n";

    #[test]
    fn changed_notices_an_edit_and_a_removal_but_not_a_quiet_file() {
        let dir = Folder::new("changed");
        dir.write("a.yml", CLEAN);
        dir.write("b.yml", CLEAN);
        let app = App::open(Some(&dir.path(""))).unwrap();
        assert_eq!(app.files.len(), 2);
        assert!(!app.changed());
        dir.touch("b.yml");
        assert!(app.changed());
        let app = App::open(Some(&dir.path(""))).unwrap();
        assert!(!app.changed());
        std::fs::remove_file(dir.path("a.yml")).unwrap();
        assert!(app.changed());
    }

    #[test]
    fn rescan_picks_up_an_edit_and_keeps_the_cursor_on_the_same_finding() {
        let dir = Folder::new("edit");
        dir.write("a.yml", TWO_JOBS);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Enter);
        let found: Vec<String> = app.files[0]
            .issues
            .iter()
            .map(|i| i.message.clone())
            .collect();
        assert!(found.len() >= 2, "{found:?}");
        // Pick the last finding, then add a job above it: every line moves and a new finding sorts before it.
        app.key(KeyCode::Char('G'));
        let picked = app.selected_issue().unwrap().message.clone();
        let extra = "  aaa:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo new\n";
        dir.write(
            "a.yml",
            &TWO_JOBS.replacen("jobs:\n", &format!("jobs:\n{extra}"), 1),
        );
        dir.touch("a.yml");
        assert!(app.changed());
        app.rescan().unwrap();
        assert!(app.files[0].issues.len() > found.len());
        assert_eq!(app.selected_issue().unwrap().message, picked);
        assert_eq!(app.pane, Pane::Findings);
        assert!(!app.changed());
    }

    #[test]
    fn rescan_shows_the_fix_and_clamps_the_cursor() {
        let dir = Folder::new("fixed");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Enter);
        app.key(KeyCode::Char('G'));
        assert!(app.selected_issue().is_some());
        dir.write("a.yml", CLEAN);
        dir.touch("a.yml");
        app.key(KeyCode::Char('r'));
        assert!(app.notice.as_deref().unwrap().starts_with("rescanned"));
        assert!(app.files[0]
            .issues
            .iter()
            .all(|i| i.rule_code != Some("PC011")));
        assert!(app.finding_sel < app.visible().len().max(1));
        app.key(KeyCode::Down);
        assert!(app.notice.is_none());
    }

    #[test]
    fn rescan_keeps_the_file_filter_and_search_and_finds_new_files() {
        let dir = Folder::new("new");
        dir.write("a.yml", NO_TIMEOUT);
        dir.write("c.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path(""))).unwrap();
        app.key(KeyCode::Char('G'));
        assert_eq!(app.current_file().unwrap().path, dir.path("c.yml"));
        app.key(KeyCode::Char('3'));
        dir.write("b.yml", NO_TIMEOUT);
        app.rescan().unwrap();
        assert_eq!(app.files.len(), 3);
        assert_eq!(app.current_file().unwrap().path, dir.path("c.yml"));
        assert_eq!(app.severity, Some(Severity::Info));
    }

    #[test]
    fn a_failed_rescan_keeps_the_old_results_and_says_so() {
        let dir = Folder::new("gone");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        let before = app.files[0].issues.len();
        std::fs::remove_dir_all(&dir.0).unwrap();
        app.key(KeyCode::Char('r'));
        assert!(app.notice.as_deref().unwrap().starts_with("rescan failed"));
        assert_eq!(app.files[0].issues.len(), before);
        assert!(frame(&app, 100, 20).contains("rescan failed"));
    }

    #[test]
    fn a_failed_reload_is_not_retried_until_something_changes_again() {
        let dir = Folder::new("retry");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        std::fs::remove_file(dir.path("a.yml")).unwrap();
        assert!(app.changed());
        app.reload("files changed on disk, rescanned");
        assert!(app.notice.as_deref().unwrap().starts_with("rescan failed"));
        assert!(!app.changed());
        dir.write("a.yml", NO_TIMEOUT);
        assert!(app.changed());
    }

    #[test]
    fn a_rescan_that_finds_no_files_leaves_an_empty_browser_that_still_works() {
        let dir = Folder::new("empty");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path(""))).unwrap();
        std::fs::remove_file(dir.path("a.yml")).unwrap();
        app.rescan().unwrap();
        assert!(app.files.is_empty());
        for (w, h) in [(120, 40), (80, 24), (40, 10)] {
            let _ = frame(&app, w, h);
        }
        for key in ['j', 'G', 'l', '1', 'r', 'k'] {
            assert!(app.key(KeyCode::Char(key)));
        }
        assert!(app.selected_issue().is_none());
    }

    #[test]
    fn a_notice_does_not_hide_the_search_being_typed() {
        let mut app = sample();
        app.key(KeyCode::Char('/'));
        app.key(KeyCode::Char('p'));
        app.notice = Some("files changed on disk, rescanned: 2 file(s)".into());
        let screen = frame(&app, 120, 20);
        assert!(screen.contains("/p"));
        assert!(!screen.contains("rescanned"));
    }

    const UNPINNED: &str = "on: push\njobs:\n  b:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout\n      - uses: some/unknown\n      - run: echo hi\n";

    #[test]
    fn f_previews_the_fix_and_writes_nothing_until_y() {
        let dir = Folder::new("preview");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        let p = app.preview.as_ref().expect("a preview opens");
        assert_eq!(p.count, 1);
        assert_eq!(p.edits.len(), 1);
        assert_eq!(p.edits[0].line, 6);
        assert!(p.edits[0].old.contains("actions/checkout"));
        assert!(p.edits[0].new.contains("actions/checkout@v7"));
        assert_eq!(p.notes.len(), 1);
        assert_eq!(
            std::fs::read_to_string(dir.path("a.yml")).unwrap(),
            UNPINNED
        );
        let screen = frame(&app, 120, 30);
        assert!(screen.contains("actions/checkout@v7"), "{screen}");
        assert!(screen.contains("some/unknown"));
        assert!(screen.contains("y write it"));
    }

    #[test]
    fn declining_leaves_the_file_byte_identical_and_makes_no_backup() {
        for decline in [KeyCode::Char('n'), KeyCode::Esc, KeyCode::Char('q')] {
            let dir = Folder::new("decline");
            dir.write("a.yml", UNPINNED);
            let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
            app.key(KeyCode::Char('f'));
            assert!(app.key(decline), "declining must not quit the program");
            assert!(app.preview.is_none());
            assert!(app.notice.as_deref().unwrap().contains("nothing written"));
            assert_eq!(
                std::fs::read(dir.path("a.yml")).unwrap(),
                UNPINNED.as_bytes()
            );
            assert!(!dir.0.join(".pipechecker-backups").exists());
        }
    }

    #[test]
    fn y_writes_the_fix_keeps_the_old_file_and_rescans() {
        let dir = Folder::new("apply");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        let before = app.files[0].issues.len();
        app.key(KeyCode::Char('f'));
        app.key(KeyCode::Char('y'));
        assert!(app.preview.is_none());
        let written = std::fs::read_to_string(dir.path("a.yml")).unwrap();
        assert!(written.contains("actions/checkout@v7"));
        assert!(
            written.contains("- uses: some/unknown"),
            "the unknown step must stay:\n{written}"
        );
        let backups: Vec<_> = std::fs::read_dir(dir.0.join(".pipechecker-backups"))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            std::fs::read_to_string(backups[0].path()).unwrap(),
            UNPINNED
        );
        assert!(app.notice.as_deref().unwrap().starts_with("fixed 1"));
        assert!(
            app.files[0].issues.len() < before,
            "the rescan shows the fix"
        );
        // Nothing is left to fix, and the folder of backups is not mistaken for workflows.
        app.key(KeyCode::Char('f'));
        assert!(app.preview.is_none());
        assert!(app.notice.as_deref().unwrap().contains("nothing to fix"));
    }

    #[test]
    fn a_file_edited_after_the_preview_is_not_overwritten() {
        let dir = Folder::new("stale");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        let mine = format!("# edited elsewhere\n{UNPINNED}");
        dir.write("a.yml", &mine);
        app.key(KeyCode::Char('y'));
        assert_eq!(std::fs::read_to_string(dir.path("a.yml")).unwrap(), mine);
        assert!(app
            .notice
            .as_deref()
            .unwrap()
            .contains("changed since the preview"));
        assert!(!dir.0.join(".pipechecker-backups").exists());
        assert!(app.preview.is_none());
    }

    #[test]
    fn the_fix_preview_lists_real_warnings_and_not_file_lines_that_look_like_them() {
        let dir = Folder::new("warn_lookalike");
        dir.write(
            "a.yml",
            "jobs:\n  b:\n    steps:\n      - uses: some/unknown\n      - uses: actions/checkout\n      - run: |\n          ⚠️ file text that is not a warning\n",
        );
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        let preview = app.preview.as_ref().expect("a fix to preview");
        assert_eq!(
            preview.notes,
            ["Unknown action (no auto-fix available): some/unknown"]
        );
        assert!(preview
            .updated
            .contains("⚠️ file text that is not a warning"));
    }

    #[test]
    fn a_clean_file_has_nothing_to_preview() {
        let dir = Folder::new("clean");
        dir.write("a.yml", CLEAN);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        assert!(app.preview.is_none());
        assert!(app.notice.as_deref().unwrap().contains("nothing to fix"));
    }

    #[test]
    fn the_preview_scrolls_inside_its_bounds_and_renders_at_any_size() {
        let dir = Folder::new("scroll");
        let many: String = (0..40)
            .map(|n| format!("      - uses: actions/checkout\n      - run: echo {n}\n"))
            .collect();
        dir.write(
            "a.yml",
            &format!("on: push\njobs:\n  b:\n    runs-on: ubuntu-latest\n    steps:\n{many}"),
        );
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        for _ in 0..500 {
            app.key(KeyCode::Down);
        }
        let p = app.preview.as_ref().unwrap();
        assert_eq!(p.scroll, p.body_len() - 1);
        for _ in 0..500 {
            app.key(KeyCode::Up);
        }
        assert_eq!(app.preview.as_ref().unwrap().scroll, 0);
        for (w, h) in [(120, 40), (80, 24), (40, 10), (30, 8), (10, 3)] {
            let _ = frame(&app, w, h);
        }
        // Other keys do nothing while the question is open.
        app.key(KeyCode::Char('r'));
        app.key(KeyCode::Char('/'));
        assert!(app.preview.is_some() && !app.searching);
    }

    #[test]
    fn f_typed_into_the_search_is_text_not_a_fix() {
        let dir = Folder::new("search");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('/'));
        app.key(KeyCode::Char('f'));
        assert!(app.preview.is_none());
        assert_eq!(app.query, "f");
    }

    #[test]
    fn enter_does_not_write_the_fix() {
        let dir = Folder::new("enter");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        app.key(KeyCode::Enter);
        assert!(app.preview.is_some(), "the question is still open");
        assert_eq!(
            std::fs::read(dir.path("a.yml")).unwrap(),
            UNPINNED.as_bytes()
        );
        assert!(!dir.0.join(".pipechecker-backups").exists());
    }

    #[test]
    fn the_preview_and_the_written_file_agree_for_a_crlf_file() {
        let dir = Folder::new("crlf");
        let crlf = UNPINNED.replace('\n', "\r\n");
        dir.write("a.yml", &crlf);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        assert_eq!(app.preview.as_ref().unwrap().edits.len(), 1);
        app.key(KeyCode::Char('y'));
        assert_eq!(
            std::fs::read_to_string(dir.path("a.yml")).unwrap(),
            crlf.replace("actions/checkout", "actions/checkout@v7")
        );
    }

    /// Move the cursor to the first finding of rule `code` in the findings pane.
    fn select(app: &mut App, code: &str) {
        app.key(KeyCode::Enter);
        for _ in 0..30 {
            if app.selected_issue().and_then(|i| i.rule_code) == Some(code) {
                return;
            }
            app.key(KeyCode::Char('j'));
        }
        panic!(
            "no {code} among {:?}",
            app.files[0]
                .issues
                .iter()
                .map(|i| i.rule_code)
                .collect::<Vec<_>>()
        );
    }

    fn open_with_baseline(dir: &Folder, file: &str) -> App {
        App::open_with(Some(&dir.path(file)), Some(&dir.path("base.json"))).unwrap()
    }

    fn count(app: &App, code: &str) -> usize {
        app.files[0]
            .issues
            .iter()
            .filter(|i| i.rule_code == Some(code))
            .count()
    }

    #[test]
    fn s_previews_the_comment_and_writes_nothing_until_y() {
        let dir = Folder::new("sup-preview");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        select(&mut app, "PC011");
        app.key(KeyCode::Char('s'));
        let p = app.preview.as_ref().expect("a preview opens");
        assert_eq!(p.kind, Kind::Suppress);
        assert_eq!(p.edits.len(), 1);
        assert_eq!(p.edits[0].new.trim(), "# pipechecker: ignore PC011");
        assert!(p.notes[0].contains("job 'build'"));
        assert_eq!(
            std::fs::read_to_string(dir.path("a.yml")).unwrap(),
            NO_TIMEOUT
        );
        assert!(frame(&app, 120, 30).contains("# pipechecker: ignore PC011"));
    }

    #[test]
    fn declining_a_suppression_or_a_baseline_entry_writes_nothing() {
        for key in ['s', 'b'] {
            let dir = Folder::new("sup-decline");
            dir.write("a.yml", NO_TIMEOUT);
            let mut app = open_with_baseline(&dir, "a.yml");
            select(&mut app, "PC011");
            app.key(KeyCode::Char(key));
            assert!(app.preview.is_some());
            assert!(app.key(KeyCode::Char('n')));
            assert!(app.preview.is_none());
            assert_eq!(
                std::fs::read(dir.path("a.yml")).unwrap(),
                NO_TIMEOUT.as_bytes()
            );
            assert!(!dir.0.join(".pipechecker-backups").exists());
            assert!(!dir.0.join("base.json").exists());
        }
    }

    #[test]
    fn y_adds_the_comment_keeps_a_backup_and_the_finding_is_gone() {
        let dir = Folder::new("sup-apply");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        let before = app.files[0].issues.len();
        assert!(count(&app, "PC011") >= 1);
        select(&mut app, "PC011");
        app.key(KeyCode::Char('s'));
        app.key(KeyCode::Char('y'));
        let written = std::fs::read_to_string(dir.path("a.yml")).unwrap();
        assert_eq!(
            written,
            NO_TIMEOUT.replace("  build:", "  # pipechecker: ignore PC011\n  build:")
        );
        assert_eq!(count(&app, "PC011"), 0);
        assert_eq!(app.files[0].issues.len(), before - 1);
        let backups: Vec<_> = std::fs::read_dir(dir.0.join(".pipechecker-backups"))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            std::fs::read_to_string(backups[0].path()).unwrap(),
            NO_TIMEOUT
        );
        assert!(app.notice.as_deref().unwrap().contains("added a comment"));
        // a second `s` on a different finding still works
        assert!(app.selected_issue().is_some());
    }

    #[test]
    fn a_finding_with_no_job_is_silenced_for_the_whole_file() {
        let dir = Folder::new("sup-file");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        select(&mut app, "PC021");
        app.key(KeyCode::Char('s'));
        assert!(app.preview.as_ref().unwrap().notes[0].contains("everywhere in this file"));
        app.key(KeyCode::Char('y'));
        let written = std::fs::read_to_string(dir.path("a.yml")).unwrap();
        assert_eq!(
            written,
            format!("# pipechecker: ignore-file PC021\n{NO_TIMEOUT}")
        );
        assert_eq!(count(&app, "PC021"), 0);
    }

    #[test]
    fn a_file_edited_after_the_suppress_preview_is_not_overwritten() {
        let dir = Folder::new("sup-stale");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        select(&mut app, "PC011");
        app.key(KeyCode::Char('s'));
        let mine = format!("# edited elsewhere\n{NO_TIMEOUT}");
        dir.write("a.yml", &mine);
        app.key(KeyCode::Char('y'));
        assert_eq!(std::fs::read_to_string(dir.path("a.yml")).unwrap(), mine);
        assert!(app
            .notice
            .as_deref()
            .unwrap()
            .contains("changed since the preview"));
        assert!(!dir.0.join(".pipechecker-backups").exists());
    }

    #[test]
    fn s_and_b_with_no_finding_selected_say_so() {
        let dir = Folder::new("sup-none");
        dir.write("a.yml", CLEAN);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        for key in ['s', 'b'] {
            app.files[0].issues.clear();
            app.key(KeyCode::Char(key));
            assert!(app.preview.is_none());
            assert!(app
                .notice
                .as_deref()
                .unwrap()
                .contains("no finding selected"));
        }
    }

    #[test]
    fn b_previews_then_y_records_the_finding_and_hides_it() {
        let dir = Folder::new("base-apply");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = open_with_baseline(&dir, "a.yml");
        let before = app.files[0].issues.len();
        select(&mut app, "PC011");
        let message = app.selected_issue().unwrap().message.clone();
        app.key(KeyCode::Char('b'));
        let p = app.preview.as_ref().unwrap();
        assert_eq!(p.kind, Kind::Baseline);
        assert!(frame(&app, 120, 30).contains(&message[..20]));
        assert!(
            !dir.0.join("base.json").exists(),
            "nothing is written before y"
        );
        app.key(KeyCode::Char('y'));
        let recorded = Baseline::read(&dir.path("base.json")).unwrap();
        assert_eq!(recorded.total(), 1);
        assert_eq!(app.files[0].issues.len(), before - 1);
        assert_eq!(app.files[0].baselined, 1);
        assert!(frame(&app, 120, 30).contains("baseline hides 1"));
        assert!(app.notice.as_deref().unwrap().contains("baselined PC011"));
        // the workflow file is not touched and no backup is made
        assert_eq!(
            std::fs::read(dir.path("a.yml")).unwrap(),
            NO_TIMEOUT.as_bytes()
        );
        assert!(!dir.0.join(".pipechecker-backups").exists());
    }

    #[test]
    fn b_adds_to_an_existing_baseline_and_a_second_equal_finding_needs_its_own_entry() {
        let dir = Folder::new("base-more");
        dir.write("a.yml", TWO_JOBS);
        let mut app = open_with_baseline(&dir, "a.yml");
        let first = count(&app, "PC011");
        assert_eq!(first, 2, "both jobs lack a timeout");
        select(&mut app, "PC011");
        app.key(KeyCode::Char('b'));
        app.key(KeyCode::Char('y'));
        assert_eq!(count(&app, "PC011"), 1);
        select(&mut app, "PC011");
        app.key(KeyCode::Char('b'));
        app.key(KeyCode::Char('y'));
        assert_eq!(count(&app, "PC011"), 0);
        assert_eq!(Baseline::read(&dir.path("base.json")).unwrap().total(), 2);
        assert_eq!(app.files[0].baselined, 2);
    }

    #[test]
    fn the_baseline_file_is_applied_on_open_like_the_command_line_does() {
        let dir = Folder::new("base-open");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = open_with_baseline(&dir, "a.yml");
        let all = app.files[0].issues.len();
        select(&mut app, "PC011");
        app.key(KeyCode::Char('b'));
        app.key(KeyCode::Char('y'));
        let reopened = open_with_baseline(&dir, "a.yml");
        assert_eq!(reopened.files[0].issues.len(), all - 1);
        let plain = App::open(Some(&dir.path("a.yml"))).unwrap();
        assert_eq!(plain.files[0].issues.len(), all);
        std::fs::write(dir.path("base.json"), "not json").unwrap();
        assert!(App::open_with(Some(&dir.path("a.yml")), Some(&dir.path("base.json"))).is_err());
    }

    /// A made-up value that looks like a real credential to the detector, not any provider's format.
    const RAW: &str = "Xk93jD02mZq81LpW7vRt5Qa";
    fn with_secret() -> String {
        format!("on:\n  push: {{}}\njobs:\n  build:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    env:\n      DB_PASSWORD: {RAW}\n    steps:\n      - run: echo hi\n")
    }

    fn feedback_lines(path: &std::path::Path) -> Vec<String> {
        std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn secret_app(dir: &Folder) -> App {
        dir.write("a.yml", &with_secret());
        let app = App::open(Some(&dir.path("a.yml")))
            .unwrap()
            .with_feedback(dir.0.join("feedback.jsonl"));
        assert_eq!(count(&app, "PC006"), 1, "the made-up value must be flagged");
        app
    }

    #[test]
    fn v_on_something_other_than_a_secret_finding_says_so() {
        let dir = Folder::new("label-other");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        select(&mut app, "PC011");
        app.key(KeyCode::Char('v'));
        assert!(app.preview.is_none());
        assert!(app.notice.as_deref().unwrap().contains("PC006"));
    }

    #[test]
    fn the_verdict_question_shows_the_masked_value_only() {
        let dir = Folder::new("label-mask");
        let mut app = secret_app(&dir);
        select(&mut app, "PC006");
        app.key(KeyCode::Char('v'));
        let p = app.preview.as_ref().expect("a question opens");
        assert_eq!(p.kind, Kind::Label);
        let shown = frame(&app, 130, 30);
        assert!(shown.contains("DB_PASSWORD"));
        assert!(shown.contains("Xk93"), "the first characters are shown");
        assert!(!shown.contains(RAW), "the whole value is never shown");
        assert!(!shown.contains(&RAW[..8]));
        assert!(
            !dir.0.join("feedback.jsonl").exists(),
            "nothing is kept before an answer"
        );
    }

    #[test]
    fn y_keeps_one_line_without_the_value_and_the_dashboard_reads_it() {
        let dir = Folder::new("label-yes");
        let mut app = secret_app(&dir);
        select(&mut app, "PC006");
        app.key(KeyCode::Char('v'));
        app.key(KeyCode::Char('y'));
        let store = dir.0.join("feedback.jsonl");
        let lines = feedback_lines(&store);
        assert_eq!(lines.len(), 1);
        assert!(
            !lines[0].contains(RAW),
            "the raw value is in the feedback file"
        );
        assert!(!lines[0].contains(&RAW[..8]));
        let v: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
        assert_eq!(v["label"], "secret");
        assert_eq!(v["key"], "DB_PASSWORD");
        assert_eq!(v["place"], "env-job");
        assert_eq!(v["job"], "build");
        assert!(app.preview.is_none());
        assert!(app.notice.as_deref().unwrap().contains("a real secret"));
        // the workflow is untouched and no backup is made
        assert_eq!(
            std::fs::read_to_string(dir.path("a.yml")).unwrap(),
            with_secret()
        );
        assert!(!dir.0.join(".pipechecker-backups").exists());
        // the dashboard's own reader sees it
        let seen = gui_ops::read_labels(&store);
        assert_eq!(seen["labelled"], 1);
        assert_eq!(seen["secret"], 1);
    }

    #[test]
    fn h_keeps_not_secret_and_a_later_verdict_replaces_it() {
        let dir = Folder::new("label-no");
        let mut app = secret_app(&dir);
        select(&mut app, "PC006");
        app.key(KeyCode::Char('v'));
        app.key(KeyCode::Char('h'));
        assert!(feedback_lines(&dir.0.join("feedback.jsonl"))[0].contains("\"not_secret\""));
        app.key(KeyCode::Char('v'));
        app.key(KeyCode::Char('y'));
        let store = dir.0.join("feedback.jsonl");
        assert_eq!(feedback_lines(&store).len(), 2);
        let seen = gui_ops::read_labels(&store);
        assert_eq!(
            seen["labelled"], 1,
            "the later verdict replaces the earlier one"
        );
        assert_eq!(seen["secret"], 1);
        assert_eq!(seen["not_secret"], 0);
    }

    #[test]
    fn escape_enter_and_other_keys_keep_nothing() {
        let dir = Folder::new("label-esc");
        let mut app = secret_app(&dir);
        select(&mut app, "PC006");
        for key in [KeyCode::Esc, KeyCode::Char('q'), KeyCode::Char('n')] {
            app.key(KeyCode::Char('v'));
            app.key(key);
            assert!(app.preview.is_none());
        }
        app.key(KeyCode::Char('v'));
        app.key(KeyCode::Enter);
        app.key(KeyCode::Char('x'));
        assert!(app.preview.is_some(), "Enter is not an answer");
        assert!(!dir.0.join("feedback.jsonl").exists());
    }

    #[test]
    fn two_values_with_one_name_in_one_job_are_not_guessed_between() {
        let dir = Folder::new("label-twice");
        let src = format!("on:\n  push: {{}}\njobs:\n  build:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    steps:\n      - run: a\n        env:\n          TOKEN_VALUE: {RAW}\n      - run: b\n        env:\n          TOKEN_VALUE: {RAW}\n");
        dir.write("a.yml", &src);
        let mut app = App::open(Some(&dir.path("a.yml")))
            .unwrap()
            .with_feedback(dir.0.join("feedback.jsonl"));
        assert_eq!(count(&app, "PC006"), 2, "both values are flagged");
        select(&mut app, "PC006");
        app.key(KeyCode::Char('v'));
        assert!(app.preview.is_none());
        assert!(app.notice.as_deref().unwrap().contains("dashboard"));
    }

    #[test]
    fn the_editor_opens_at_the_line_in_the_style_the_editor_takes() {
        let job = |e: &str| editor_job(e, "ci.yml", 12).unwrap();
        assert_eq!(job("vim").args, ["+12", "ci.yml"]);
        assert_eq!(job("/usr/bin/nano").program, "/usr/bin/nano");
        assert_eq!(job("nvim -u NONE").args, ["-u", "NONE", "+12", "ci.yml"]);
        assert_eq!(job("code -w").program, "code");
        assert_eq!(job("code -w").args, ["-w", "--goto", "ci.yml:12"]);
        assert_eq!(job("subl").args, ["ci.yml:12"]);
        assert_eq!(job("hx").args, ["ci.yml:12"]);
        // line 0 (a finding about the whole file) opens at the top
        assert_eq!(editor_job("vi", "a.yml", 0).unwrap().args, ["+1", "a.yml"]);
        assert_eq!(editor_job("   ", "a.yml", 1), None);
    }

    #[test]
    fn e_asks_for_the_selected_file_at_the_selected_line() {
        let mut app = sample().with_editor("vim");
        app.key(KeyCode::Enter);
        app.key(KeyCode::Char('j')); // the warning on line 9
        app.key(KeyCode::Char('e'));
        let job = app.take_edit().expect("an editor job");
        assert_eq!(job.program, "vim");
        assert_eq!(job.args, ["+9", "a.yml"]);
        assert!(app.take_edit().is_none(), "asked for once");
        // from the files pane it opens at the file's first finding
        let mut app = sample().with_editor("vim");
        app.key(KeyCode::Char('e'));
        assert_eq!(app.take_edit().unwrap().args, ["+5", "a.yml"]);
    }

    #[test]
    fn e_without_an_editor_says_how_to_set_one() {
        let mut app = sample();
        app.key(KeyCode::Char('e'));
        assert!(app.take_edit().is_none());
        assert!(app.notice.as_deref().unwrap().contains("$EDITOR"));
    }

    #[test]
    fn e_is_ignored_while_a_preview_is_open() {
        let dir = Folder::new("edit-modal");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path("a.yml")))
            .unwrap()
            .with_editor("vim");
        select(&mut app, "PC011");
        app.key(KeyCode::Char('s'));
        app.key(KeyCode::Char('e'));
        assert!(app.take_edit().is_none());
        assert!(app.preview.is_some());
    }

    #[test]
    fn the_key_list_opens_with_a_question_mark_and_any_key_closes_it() {
        let mut app = sample();
        assert!(app.key(KeyCode::Char('?')));
        assert!(app.help);
        let shown = frame(&app, 100, 30);
        for want in [
            "Keys",
            "preview a fix",
            "baseline",
            "$VISUAL",
            "y real secret",
        ] {
            assert!(shown.contains(want), "missing {want:?} in\n{shown}");
        }
        // q closes the list; it does not quit
        assert!(app.key(KeyCode::Char('q')));
        assert!(!app.help);
        assert!(!app.key(KeyCode::Char('q')), "the second q quits");
    }

    #[test]
    fn the_key_list_and_footer_fit_a_small_terminal() {
        let mut app = sample();
        let footer = frame(&app, 80, 24)
            .lines()
            .last()
            .unwrap()
            .trim_end()
            .to_string();
        assert!(footer.chars().count() <= 80);
        assert!(
            footer.contains("? keys") && footer.contains("q quit"),
            "{footer}"
        );
        app.key(KeyCode::Char('?'));
        let shown = frame(&app, 80, 24);
        assert!(shown.contains("Keys") && shown.contains("preview a fix"));
    }

    fn explain_text(app: &App) -> String {
        app.explain
            .as_ref()
            .map(|e| e.lines.join("\n"))
            .unwrap_or_default()
    }

    #[test]
    fn x_explains_the_rule_and_the_finding_and_no_key_in_it_writes() {
        let dir = Folder::new("explain-rule");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        select(&mut app, "PC011");
        app.key(KeyCode::Char('x'));
        let e = app.explain.as_ref().expect("the explanation opens");
        assert!(e.title.starts_with("PC011"), "{}", e.title);
        let text = explain_text(&app);
        assert!(text.contains("timeout"), "{text}");
        assert!(text.contains("This finding:"), "{text}");
        assert!(frame(&app, 120, 30).contains("nothing here changes a file"));
        // y and Enter close it and write nothing
        let before = std::fs::read_to_string(dir.path("a.yml")).unwrap();
        assert!(app.key(KeyCode::Char('y')));
        assert!(app.explain.is_none() && app.preview.is_none());
        assert_eq!(std::fs::read_to_string(dir.path("a.yml")).unwrap(), before);
        assert!(!dir.0.join(".pipechecker-backups").exists());
        // q closes it without quitting
        app.key(KeyCode::Char('x'));
        assert!(app.key(KeyCode::Char('q')));
        assert!(app.explain.is_none());
    }

    #[test]
    fn x_scrolls_inside_its_bounds_and_renders_at_any_size() {
        let mut app = sample();
        app.key(KeyCode::Enter);
        app.key(KeyCode::Char('x'));
        for _ in 0..200 {
            app.key(KeyCode::Down);
        }
        let n = app.explain.as_ref().unwrap().lines.len();
        assert!(app.explain.as_ref().unwrap().scroll < n);
        for _ in 0..200 {
            app.key(KeyCode::Up);
        }
        assert_eq!(app.explain.as_ref().unwrap().scroll, 0);
        for (w, h) in [(20, 6), (60, 12), (80, 24), (200, 60)] {
            frame(&app, w, h);
        }
    }

    #[test]
    fn x_with_no_finding_or_typed_into_the_search_does_nothing_odd() {
        let mut app = App::from_files(vec![entry("a.yml", Vec::new())]);
        app.key(KeyCode::Char('x'));
        assert!(app.explain.is_none());
        assert_eq!(app.notice.as_deref(), Some("no finding selected"));
        let mut app = sample();
        app.key(KeyCode::Enter);
        app.key(KeyCode::Char('/'));
        app.key(KeyCode::Char('x'));
        assert!(app.explain.is_none(), "x while searching is text");
        assert_eq!(app.query, "x");
    }

    #[test]
    fn x_on_a_wrapped_secret_never_shows_what_is_inside() {
        let dir = Folder::new("explain-wrapped");
        // RAW in base64, inside JSON: only reading inside finds it
        let inner = "WGs5M2pEMDJtWnE4MUxwVzd2UnQ1UWE=";
        dir.write(
            "a.yml",
            &with_secret().replace(RAW, &format!("'{{\"k\": \"{inner}\"}}'")),
        );
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        select(&mut app, "PC006");
        app.key(KeyCode::Char('x'));
        let text = explain_text(&app);
        assert!(text.contains("Found inside the value"), "{text}");
        for secret in [RAW, inner] {
            for window in secret.as_bytes().windows(6) {
                let part = std::str::from_utf8(window).unwrap();
                assert!(!text.contains(part), "{part} shown in {text}");
            }
        }
    }

    #[test]
    fn x_on_a_secret_shows_the_same_numbers_as_the_detector_trace() {
        use crate::auditors::secret_model;
        let dir = Folder::new("explain-secret");
        let mut app = secret_app(&dir);
        select(&mut app, "PC006");
        app.key(KeyCode::Char('x'));
        let text = explain_text(&app);
        let t = secret_model::trace("DB_PASSWORD", RAW, "env-job");
        let pct = |z: f32| format!("{:>3.0}%", 100.0 / (1.0 + (-z).exp()));
        assert!(text.contains(&format!("network   {}", pct(t.z))), "{text}");
        assert!(
            text.contains(&format!("forest    {}", pct(t.forest_z))),
            "{text}"
        );
        assert!(
            text.contains(&format!("together  {:>3.0}%", 100.0 * t.score)),
            "{text}"
        );
        assert_eq!(
            text.lines()
                .filter(|l| l.starts_with("  +") || l.starts_with("  -"))
                .count(),
            t.forest_top.len()
        );
        for r in &t.forest_top {
            assert!(
                text.contains(&format!("{:+.2}  {}", r.push, r.input)),
                "{text}"
            );
        }
        // the same score the finding carries
        let score = app.selected_issue().unwrap().ml_score.unwrap();
        assert!((score - t.score).abs() < 1e-6);
        // the value is masked, never whole
        assert!(!text.contains(RAW) && !text.contains(&RAW[..8]), "{text}");
        assert!(text.contains("Xk93"), "{text}");
        // one mark per character of the value, and no character of it
        let marks = text
            .lines()
            .skip_while(|l| !l.starts_with("Where in the value"))
            .nth(1)
            .unwrap();
        assert_eq!(
            marks.trim_start().chars().count(),
            RAW.chars().count(),
            "{marks}"
        );
        assert!(
            marks.trim_start().chars().all(|c| "·▁▂▃▄▅▆▇█".contains(c)),
            "{marks}"
        );
    }

    #[test]
    fn x_on_a_secret_the_model_did_not_score_says_the_rule_flagged_it() {
        let mut app = sample();
        select(&mut app, "PC006");
        app.key(KeyCode::Char('x'));
        let text = explain_text(&app);
        assert!(text.contains("rule-based check flagged it"), "{text}");
    }

    #[test]
    fn x_on_two_values_with_one_name_does_not_guess_which() {
        let dir = Folder::new("explain-two");
        dir.write(
            "a.yml",
            &format!(
                "on:\n  push: {{}}\njobs:\n  build:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    steps:\n      - run: echo 1\n        env:\n          DB_PASSWORD: {RAW}\n      - run: echo 2\n        env:\n          DB_PASSWORD: {RAW}\n"
            ),
        );
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        select(&mut app, "PC006");
        app.key(KeyCode::Char('x'));
        let text = explain_text(&app);
        assert!(text.contains("parts are not shown"), "{text}");
        assert!(app.notice.as_deref().unwrap().contains("use the dashboard"));
    }

    fn backup_texts(dir: &Folder) -> Vec<String> {
        let file = dir.0.join("a.yml");
        gui_ops::backups_of(&dir.0, &file)
            .iter()
            .map(|c| std::fs::read_to_string(&c.path).unwrap())
            .collect()
    }

    #[test]
    fn the_line_diff_names_added_removed_and_changed_lines() {
        assert!(line_diff("a\nb\n", "a\nb\n").is_empty());
        let added = line_diff("a\nc\n", "a\nb\nc\n");
        assert_eq!(added.len(), 1);
        assert_eq!((added[0].line, added[0].new.as_str()), (2, "b"));
        assert!(added[0].old.is_empty() && added[0].shows_new() && !added[0].shows_old());
        let removed = line_diff("a\nb\nc\n", "a\nc\n");
        assert_eq!(removed.len(), 1);
        assert_eq!((removed[0].line, removed[0].old.as_str()), (2, "b"));
        assert!(removed[0].shows_old() && !removed[0].shows_new());
        let changed = line_diff("a\nb\nc\n", "a\nB\nc\n");
        assert_eq!(changed.len(), 2, "one line out, one line in");
        // everything is replaced when nothing is shared, and an empty side works
        assert_eq!(line_diff("x\ny\n", "p\nq\nr\n").len(), 5);
        assert_eq!(line_diff("", "a\n").len(), 1);
        assert_eq!(line_diff("a\n", "").len(), 1);
    }

    #[test]
    fn u_with_no_earlier_copy_says_so() {
        let dir = Folder::new("undo-none");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('u'));
        assert!(app.preview.is_none());
        assert!(app.notice.as_deref().unwrap().contains("no earlier copy"));
    }

    #[test]
    fn u_puts_the_earlier_file_back_and_a_second_u_undoes_that() {
        let dir = Folder::new("undo-roundtrip");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        app.key(KeyCode::Char('y'));
        let fixed = std::fs::read_to_string(dir.path("a.yml")).unwrap();
        assert_ne!(fixed, UNPINNED);
        // u shows what changes and writes nothing yet
        app.key(KeyCode::Char('u'));
        let p = app.preview.as_ref().expect("the restore opens");
        assert_eq!(p.kind, Kind::Restore);
        assert!(p.edits.iter().any(|e| e.old.contains("checkout@v7")));
        assert!(p.edits.iter().any(|e| e.new.ends_with("actions/checkout")));
        let shown = frame(&app, 120, 30);
        assert!(shown.contains("Restore preview"), "{shown}");
        assert!(shown.contains("copy 1 of 1"), "{shown}");
        assert_eq!(std::fs::read_to_string(dir.path("a.yml")).unwrap(), fixed);
        app.key(KeyCode::Char('y'));
        assert_eq!(
            std::fs::read_to_string(dir.path("a.yml")).unwrap(),
            UNPINNED
        );
        assert!(app.notice.as_deref().unwrap().starts_with("restored"));
        // the file as it was before the restore is kept, so the restore can be undone
        assert_eq!(backup_texts(&dir), [fixed.clone(), UNPINNED.to_string()]);
        app.key(KeyCode::Char('u'));
        app.key(KeyCode::Char('y'));
        assert_eq!(std::fs::read_to_string(dir.path("a.yml")).unwrap(), fixed);
    }

    #[test]
    fn declining_a_restore_changes_nothing() {
        let dir = Folder::new("undo-decline");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        app.key(KeyCode::Char('y'));
        let fixed = std::fs::read_to_string(dir.path("a.yml")).unwrap();
        let kept = backup_texts(&dir);
        for key in [KeyCode::Char('n'), KeyCode::Esc, KeyCode::Char('q')] {
            app.key(KeyCode::Char('u'));
            app.key(KeyCode::Enter);
            assert!(app.preview.is_some(), "Enter does not answer it");
            app.key(key);
            assert!(app.preview.is_none());
            assert_eq!(std::fs::read_to_string(dir.path("a.yml")).unwrap(), fixed);
            assert_eq!(backup_texts(&dir), kept);
        }
    }

    #[test]
    fn two_writes_in_a_row_keep_the_original_and_u_can_reach_it() {
        let dir = Folder::new("undo-two-writes");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        app.key(KeyCode::Char('y'));
        let fixed = std::fs::read_to_string(dir.path("a.yml")).unwrap();
        select(&mut app, "PC011");
        app.key(KeyCode::Char('s'));
        app.key(KeyCode::Char('y'));
        // newest first: the file between the two writes, then the original
        assert_eq!(backup_texts(&dir), [fixed.clone(), UNPINNED.to_string()]);
        app.key(KeyCode::Char('u'));
        assert!(frame(&app, 120, 30).contains("copy 1 of 2"));
        app.key(KeyCode::Char(']'));
        assert!(app.notice.as_deref().unwrap().contains("newest"));
        app.key(KeyCode::Char('['));
        assert!(frame(&app, 120, 30).contains("copy 2 of 2"));
        app.key(KeyCode::Char('['));
        assert!(app.notice.as_deref().unwrap().contains("oldest"));
        assert_eq!(app.preview.as_ref().unwrap().pick, 1);
        app.key(KeyCode::Char('y'));
        assert_eq!(
            std::fs::read_to_string(dir.path("a.yml")).unwrap(),
            UNPINNED
        );
    }

    #[test]
    fn a_file_edited_after_the_restore_preview_is_not_overwritten() {
        let dir = Folder::new("undo-stale");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        app.key(KeyCode::Char('y'));
        app.key(KeyCode::Char('u'));
        dir.write("a.yml", "on: push\njobs: {}\n");
        let kept = backup_texts(&dir);
        app.key(KeyCode::Char('y'));
        assert_eq!(
            std::fs::read_to_string(dir.path("a.yml")).unwrap(),
            "on: push\njobs: {}\n"
        );
        assert!(app
            .notice
            .as_deref()
            .unwrap()
            .contains("changed since the preview"));
        assert_eq!(backup_texts(&dir), kept);
    }

    #[test]
    fn restoring_a_copy_equal_to_the_file_writes_nothing() {
        let dir = Folder::new("undo-same");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        app.key(KeyCode::Char('y'));
        // a copy that equals the file as it is now
        let file = std::fs::canonicalize(dir.path("a.yml")).unwrap();
        let _ = gui_ops::backup(&dir.0.canonicalize().unwrap(), &file).unwrap();
        app.key(KeyCode::Char('u'));
        assert!(frame(&app, 120, 30).contains("nothing would change"));
        let before = backup_texts(&dir).len();
        app.key(KeyCode::Char('y'));
        assert!(app.notice.as_deref().unwrap().contains("nothing written"));
        assert_eq!(backup_texts(&dir).len(), before);
    }

    #[test]
    fn the_restore_preview_renders_at_any_size_and_scrolls() {
        let dir = Folder::new("undo-render");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        app.key(KeyCode::Char('y'));
        app.key(KeyCode::Char('u'));
        for _ in 0..50 {
            app.key(KeyCode::Down);
        }
        for (w, h) in [(20, 6), (60, 12), (80, 24), (200, 60)] {
            frame(&app, w, h);
        }
    }

    #[test]
    fn a_panic_with_the_hook_installed_unwinds_instead_of_aborting() {
        // The hook is process-wide, so this only checks that installing and dropping it around a panic is survivable.
        let outcome = std::panic::catch_unwind(|| {
            let _hook = HookGuard::install();
            panic!("boom");
        });
        assert!(outcome.is_err());
    }

    #[test]
    fn restoring_the_terminal_twice_is_harmless_without_a_terminal() {
        restore_terminal();
        restore_terminal();
    }

    const COMMENTED: &str = "on:\n  push: {}\njobs:\n  # pipechecker: ignore PC011\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n";
    const USES_SECRET: &str = "on:\n  push: {}\njobs:\n  build:\n    runs-on: ubuntu-latest\n    timeout-minutes: 5\n    steps:\n      - run: deploy --token ${{ secrets.TOKEN }}\n";

    fn codes_listed(app: &App) -> Vec<&'static str> {
        let file = app.current_file().unwrap();
        let rows = app.rows(file);
        app.visible()
            .iter()
            .map(|n| rows[*n].0.rule_code.unwrap_or("-"))
            .collect()
    }

    #[test]
    fn h_lists_what_a_comment_hides_after_the_others_and_h_again_puts_it_away() {
        let dir = Folder::new("hide-comment");
        dir.write("a.yml", COMMENTED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Enter);
        assert!(!codes_listed(&app).contains(&"PC011"));
        let before = codes_listed(&app).len();
        app.key(KeyCode::Char('H'));
        assert!(app.show_hidden);
        let listed = codes_listed(&app);
        assert_eq!(listed.len(), before + 1);
        assert_eq!(listed.last(), Some(&"PC011"), "hidden ones come after");
        let text = frame(&app, 120, 30);
        assert!(text.contains("[comment]"), "{text}");
        assert!(text.contains("incl. 1 hidden"));
        app.key(KeyCode::Char('H'));
        assert!(!codes_listed(&app).contains(&"PC011"));
        assert!(!frame(&app, 120, 30).contains("[comment]"));
    }

    #[test]
    fn a_rule_that_is_off_by_default_is_listed_as_rule_off() {
        let dir = Folder::new("hide-rule");
        dir.write("a.yml", USES_SECRET);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Enter);
        assert!(!codes_listed(&app).contains(&"PC007"));
        app.key(KeyCode::Char('H'));
        select(&mut app, "PC007");
        assert_eq!(app.selected_why(), Some(Why::RuleOff));
        assert!(frame(&app, 120, 30).contains("[rule off]"));
    }

    #[test]
    fn h_with_nothing_hidden_says_so_and_changes_nothing() {
        let dir = Folder::new("hide-none");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('H'));
        assert!(!app.show_hidden);
        assert!(app.notice.as_deref().unwrap().contains("nothing is hidden"));
    }

    #[test]
    fn h_is_text_while_searching() {
        let dir = Folder::new("hide-search");
        dir.write("a.yml", COMMENTED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('/'));
        app.key(KeyCode::Char('H'));
        assert!(!app.show_hidden);
        assert_eq!(app.query, "H");
    }

    #[test]
    fn s_and_v_and_b_refuse_a_finding_that_comments_or_rules_hide() {
        let dir = Folder::new("hide-refuse");
        dir.write("a.yml", COMMENTED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('H'));
        select(&mut app, "PC011");
        for key in ['s', 'b', 'v'] {
            app.notice = None;
            app.key(KeyCode::Char(key));
            assert!(app.preview.is_none(), "{key} opened a preview");
        }
        app.key(KeyCode::Char('s'));
        assert!(app.notice.as_deref().unwrap().contains("hidden (comment)"));
        assert_eq!(
            std::fs::read(dir.path("a.yml")).unwrap(),
            COMMENTED.as_bytes()
        );
    }

    #[test]
    fn b_on_a_baselined_finding_takes_it_out_again_and_the_file_is_as_before() {
        let dir = Folder::new("hide-unbaseline");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = open_with_baseline(&dir, "a.yml");
        let all = app.files[0].issues.len();
        select(&mut app, "PC011");
        app.key(KeyCode::Char('b'));
        app.key(KeyCode::Char('y'));
        assert_eq!(app.files[0].issues.len(), all - 1);
        app.key(KeyCode::Char('H'));
        select(&mut app, "PC011");
        assert_eq!(app.selected_why(), Some(Why::Baseline));
        app.key(KeyCode::Char('b'));
        let p = app.preview.as_ref().unwrap();
        assert_eq!(p.kind, Kind::Unbaseline);
        let before = std::fs::read_to_string(dir.path("base.json")).unwrap();
        assert!(frame(&app, 120, 30).contains("take it out"));
        app.key(KeyCode::Char('n'));
        assert_eq!(
            std::fs::read_to_string(dir.path("base.json")).unwrap(),
            before,
            "declining writes nothing"
        );
        app.key(KeyCode::Char('b'));
        app.key(KeyCode::Char('y'));
        assert_eq!(Baseline::read(&dir.path("base.json")).unwrap().total(), 0);
        assert_eq!(app.files[0].issues.len(), all);
        assert_eq!(app.files[0].baselined, 0);
        assert!(app.files[0].hidden.is_empty());
        assert!(app.notice.as_deref().unwrap().contains("reported again"));
        assert_eq!(
            std::fs::read(dir.path("a.yml")).unwrap(),
            NO_TIMEOUT.as_bytes(),
            "the workflow is never touched"
        );
    }

    #[test]
    fn taking_one_finding_out_keeps_the_other_one_hidden() {
        let dir = Folder::new("hide-two");
        dir.write("a.yml", TWO_JOBS);
        let mut app = open_with_baseline(&dir, "a.yml");
        for _ in 0..2 {
            select(&mut app, "PC011");
            app.key(KeyCode::Char('b'));
            app.key(KeyCode::Char('y'));
        }
        assert_eq!(app.files[0].baselined, 2);
        app.key(KeyCode::Char('H'));
        select(&mut app, "PC011");
        app.key(KeyCode::Char('b'));
        app.key(KeyCode::Char('y'));
        assert_eq!(Baseline::read(&dir.path("base.json")).unwrap().total(), 1);
        assert_eq!(app.files[0].baselined, 1);
        assert_eq!(count(&app, "PC011"), 1);
    }

    #[test]
    fn unbaselining_when_the_baseline_changed_underneath_writes_nothing() {
        let dir = Folder::new("hide-stale");
        dir.write("a.yml", NO_TIMEOUT);
        let mut app = open_with_baseline(&dir, "a.yml");
        select(&mut app, "PC011");
        app.key(KeyCode::Char('b'));
        app.key(KeyCode::Char('y'));
        app.key(KeyCode::Char('H'));
        select(&mut app, "PC011");
        app.key(KeyCode::Char('b'));
        Baseline::default().write(&dir.path("base.json")).unwrap();
        let before = std::fs::read_to_string(dir.path("base.json")).unwrap();
        app.key(KeyCode::Char('y'));
        assert!(app.notice.as_deref().unwrap().contains("no recording"));
        assert_eq!(
            std::fs::read_to_string(dir.path("base.json")).unwrap(),
            before
        );
    }

    #[test]
    fn x_on_a_hidden_finding_says_why_it_is_hidden() {
        let dir = Folder::new("hide-explain");
        dir.write("a.yml", COMMENTED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('H'));
        select(&mut app, "PC011");
        app.key(KeyCode::Char('x'));
        let lines = app.explain.as_ref().unwrap().lines.join("\n");
        assert!(
            lines.contains("hidden: a # pipechecker: ignore comment"),
            "{lines}"
        );
    }

    #[test]
    fn with_h_off_the_list_is_what_the_command_line_prints_and_with_h_on_it_adds_the_hidden() {
        let dir = Folder::new("hide-parity");
        dir.write("a.yml", COMMENTED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        let mut cli = crate::audit_file(&dir.path("a.yml"), AuditOptions::default())
            .unwrap()
            .issues;
        Config::default().apply_levels(&mut cli);
        assert_eq!(app.files[0].issues.len(), cli.len());
        let active = app.files[0].issues.len();
        app.key(KeyCode::Char('H'));
        let file = app.current_file().unwrap();
        assert_eq!(app.rows(file).len(), active + file.hidden.len());
        assert!(file.hidden.iter().all(|h| h.why == Why::Comment));
    }

    fn others(app: &App, code: &str) -> Vec<(Option<&'static str>, Option<String>, String)> {
        let mut v: Vec<_> = app.files[0]
            .issues
            .iter()
            .filter(|i| i.rule_code != Some(code))
            .map(fingerprint)
            .collect();
        v.sort();
        v
    }

    #[test]
    fn big_s_previews_one_comment_per_job_and_y_silences_exactly_that_rule() {
        let dir = Folder::new("batch-s");
        dir.write("a.yml", TWO_JOBS);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        assert_eq!(count(&app, "PC011"), 2);
        let rest = others(&app, "PC011");
        select(&mut app, "PC011");
        app.key(KeyCode::Char('S'));
        let p = app.preview.as_ref().unwrap();
        assert_eq!(p.kind, Kind::Suppress);
        assert_eq!(p.edits.len(), 2);
        assert!(frame(&app, 120, 30).contains("2 comments"));
        assert_eq!(
            std::fs::read(dir.path("a.yml")).unwrap(),
            TWO_JOBS.as_bytes(),
            "nothing is written before y"
        );
        app.key(KeyCode::Char('y'));
        assert_eq!(count(&app, "PC011"), 0);
        assert_eq!(others(&app, "PC011"), rest, "no other finding changed");
        let text = std::fs::read_to_string(dir.path("a.yml")).unwrap();
        assert_eq!(text.matches("# pipechecker: ignore PC011").count(), 2);
        let kept: Vec<&str> = text
            .lines()
            .filter(|l| !l.contains("pipechecker:"))
            .collect();
        assert_eq!(kept, TWO_JOBS.lines().collect::<Vec<_>>());
        assert_eq!(backup_texts(&dir), vec![TWO_JOBS.to_string()]);
        assert!(app.notice.as_deref().unwrap().contains("added 2 comments"));
    }

    #[test]
    fn big_s_on_a_rule_with_no_job_adds_one_file_wide_comment() {
        let dir = Folder::new("batch-s-file");
        dir.write("a.yml", TWO_JOBS);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        select(&mut app, "PC021");
        let rest = others(&app, "PC021");
        app.key(KeyCode::Char('S'));
        assert_eq!(app.preview.as_ref().unwrap().edits.len(), 1);
        app.key(KeyCode::Char('y'));
        assert_eq!(count(&app, "PC021"), 0);
        assert_eq!(others(&app, "PC021"), rest);
        assert!(std::fs::read_to_string(dir.path("a.yml"))
            .unwrap()
            .starts_with("# pipechecker: ignore-file PC021\n"));
    }

    #[test]
    fn big_b_records_every_finding_of_the_rule_in_one_go() {
        let dir = Folder::new("batch-b");
        dir.write("a.yml", TWO_JOBS);
        let mut app = open_with_baseline(&dir, "a.yml");
        let rest = others(&app, "PC011");
        select(&mut app, "PC011");
        app.key(KeyCode::Char('B'));
        let p = app.preview.as_ref().unwrap();
        assert_eq!(p.kind, Kind::Baseline);
        assert_eq!(p.count, 2);
        assert!(frame(&app, 120, 30).contains("record 2 findings"));
        assert!(!dir.0.join("base.json").exists(), "nothing before y");
        app.key(KeyCode::Char('y'));
        assert_eq!(Baseline::read(&dir.path("base.json")).unwrap().total(), 2);
        assert_eq!(count(&app, "PC011"), 0);
        assert_eq!(app.files[0].baselined, 2);
        assert_eq!(others(&app, "PC011"), rest);
        assert!(app
            .notice
            .as_deref()
            .unwrap()
            .contains("baselined 2 PC011 findings"));
        assert_eq!(
            std::fs::read(dir.path("a.yml")).unwrap(),
            TWO_JOBS.as_bytes()
        );
    }

    #[test]
    fn declining_s_or_b_in_bulk_writes_nothing_and_hidden_findings_are_refused() {
        let dir = Folder::new("batch-no");
        dir.write("a.yml", COMMENTED);
        let mut app = open_with_baseline(&dir, "a.yml");
        select(&mut app, "PC014");
        for key in ['S', 'B'] {
            app.key(KeyCode::Char(key));
            assert!(app.preview.is_some());
            app.key(KeyCode::Char('n'));
        }
        assert!(!dir.0.join("base.json").exists());
        assert_eq!(
            std::fs::read(dir.path("a.yml")).unwrap(),
            COMMENTED.as_bytes()
        );
        app.key(KeyCode::Char('H'));
        select(&mut app, "PC011");
        for key in ['S', 'B'] {
            app.key(KeyCode::Char(key));
            assert!(app.preview.is_none(), "{key} acted on a hidden finding");
        }
        assert!(app.notice.as_deref().unwrap().contains("hidden (comment)"));
    }

    #[test]
    fn big_s_and_big_b_are_text_while_searching_and_do_nothing_with_no_finding() {
        let dir = Folder::new("batch-text");
        dir.write("a.yml", CLEAN);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        for key in ['S', 'B'] {
            app.files[0].issues.clear();
            app.key(KeyCode::Char(key));
            assert!(app.preview.is_none());
            assert!(app
                .notice
                .as_deref()
                .unwrap()
                .contains("no finding selected"));
        }
        app.key(KeyCode::Char('/'));
        app.key(KeyCode::Char('S'));
        app.key(KeyCode::Char('B'));
        assert_eq!(app.query, "SB");
        assert!(app.preview.is_none());
    }
    #[test]
    fn big_s_still_works_when_the_same_rule_has_a_baselined_finding_in_another_job() {
        let dir = Folder::new("batch-s-baselined");
        dir.write("a.yml", TWO_JOBS);
        let mut app = open_with_baseline(&dir, "a.yml");
        // baseline the PC011 of the second job only
        select(&mut app, "PC011");
        app.key(KeyCode::Char('j'));
        while app
            .selected_issue()
            .and_then(|i| i.location.as_ref()?.job.as_deref())
            != Some("deploy")
            || app.selected_issue().and_then(|i| i.rule_code) != Some("PC011")
        {
            app.key(KeyCode::Char('j'));
        }
        app.key(KeyCode::Char('b'));
        app.key(KeyCode::Char('y'));
        assert_eq!(count(&app, "PC011"), 1);
        select(&mut app, "PC011");
        app.key(KeyCode::Char('S'));
        let p = app.preview.as_ref().expect("the preview opens");
        assert_eq!(
            p.edits.len(),
            1,
            "only the listed finding's job gets a comment"
        );
        app.key(KeyCode::Char('y'));
        assert_eq!(count(&app, "PC011"), 0);
        assert_eq!(
            app.files[0].baselined, 1,
            "the baselined one stays baselined"
        );
        let text = std::fs::read_to_string(dir.path("a.yml")).unwrap();
        assert_eq!(text.matches("# pipechecker: ignore PC011").count(), 1);
    }
}
