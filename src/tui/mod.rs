//! `pipechecker tui`: browse findings in the terminal.
//!
//! The model in this file has no terminal in it: it audits files with the same options the command line uses,
//! holds the selection and the filters, and answers `key` presses. `ui` draws it, so every screen can be tested
//! with a fake terminal. `r` audits everything again, and the run loop does the same when a listed file changes on
//! disk, keeping the cursor on the same finding. The one thing here that writes a workflow file is `f`: it shows the
//! fix as a diff first, and only `y` writes it, after copying the old file into `.pipechecker-backups/`.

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

use crate::fix::{fix_content, fixed_text};
use crate::{audit_file, files_in_folder, gui_ops, AuditOptions, Config, Issue, Severity};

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
}

/// One line the fix would change.
pub struct Edit {
    pub line: usize,
    pub old: String,
    pub new: String,
}

/// A fix waiting for `y` or `n`. Nothing has been written while this exists.
pub struct FixPreview {
    pub path: String,
    /// The file as the preview was built from it; `y` refuses to write if the file no longer matches.
    original: String,
    fixed: String,
    pub fixes: usize,
    pub edits: Vec<Edit>,
    pub warnings: Vec<String>,
    pub scroll: usize,
}

impl FixPreview {
    /// How many lines the diff body takes, for scrolling.
    pub fn body_len(&self) -> usize {
        let warn = if self.warnings.is_empty() {
            0
        } else {
            self.warnings.len() + 1
        };
        self.edits.len() * 2 + warn
    }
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
    /// The fix being previewed, if any. While it is open, keys answer it and nothing else.
    pub fix: Option<FixPreview>,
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
fn load_entry(path: &str, options: AuditOptions, config: &Config) -> FileEntry {
    // Read the time first, so an edit made during the audit is noticed as a change afterwards.
    let modified = modified_at(path);
    let source = std::fs::read_to_string(path).unwrap_or_default();
    match audit_file(path, options) {
        Ok(mut result) => {
            config.apply_levels(&mut result.issues);
            result
                .issues
                .sort_by_key(|i| (rank(&i.severity), line_of(i), i.rule_code));
            FileEntry {
                path: path.to_string(),
                source,
                issues: result.issues,
                error: None,
                modified,
            }
        }
        Err(e) => FileEntry {
            path: path.to_string(),
            source,
            issues: Vec::new(),
            error: Some(e.to_string()),
            modified,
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

/// What identifies a finding across a rescan: its line moves when the file is edited, the rest rarely does.
fn fingerprint(issue: &Issue) -> (Option<&'static str>, Option<String>, String) {
    (
        issue.rule_code,
        issue.location.as_ref().and_then(|l| l.job.clone()),
        issue.message.clone(),
    )
}

/// Audit every file `target` names: one workflow file, a folder to search, or (None) the current folder.
fn scan(target: Option<&str>) -> Result<Vec<FileEntry>, String> {
    let config = crate::config::try_load()?;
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
        .map(|p| load_entry(p, options, &config))
        .collect())
}

impl App {
    /// Build the browser for `target`: one workflow file, a folder to search, or (None) the current folder.
    pub fn open(target: Option<&str>) -> Result<App, String> {
        let mut app = App::from_files(scan(target)?);
        app.target = target.map(str::to_string);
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
            fix: None,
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
        let files = scan(self.target.as_deref())?;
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
                .filter(|(_, n)| fingerprint(&file.issues[**n]) == want)
                .map(|(pos, _)| pos)
                .min_by_key(|pos| pos.abs_diff(old_sel))
        });
        self.finding_sel = same.unwrap_or(old_sel).min(shown.len().saturating_sub(1));
        Ok(())
    }

    /// Build the fix for the selected file and open the preview. Reads the file from disk, not from the audit,
    /// so what is shown is what `y` would change.
    pub fn preview_fix(&mut self) {
        let Some(file) = self.current_file() else {
            self.notice = Some("no file selected".into());
            return;
        };
        let path = file.path.clone();
        let original = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                self.notice = Some(format!("cannot read {path}: {e}"));
                return;
            }
        };
        let result = fix_content(&original);
        let warnings: Vec<String> = result
            .changes
            .iter()
            .filter_map(|c| c.trim_start().strip_prefix("⚠️"))
            .map(|w| w.trim().to_string())
            .collect();
        if result.fixed == 0 {
            self.notice = Some(if warnings.is_empty() {
                format!("nothing to fix in {path}: it pins known actions and :latest images only")
            } else {
                format!("nothing to fix in {path}: {}", warnings.join("; "))
            });
            return;
        }
        let fixed = fixed_text(&original, &result);
        let edits = original
            .lines()
            .zip(fixed.lines())
            .enumerate()
            .filter(|(_, (old, new))| old != new)
            .map(|(n, (old, new))| Edit {
                line: n + 1,
                old: old.to_string(),
                new: new.to_string(),
            })
            .collect();
        self.fix = Some(FixPreview {
            path,
            original,
            fixed,
            fixes: result.fixed,
            edits,
            warnings,
            scroll: 0,
        });
    }

    /// Write the previewed fix, after a backup. Refuses (and writes nothing) when the file changed since the
    /// preview or the backup could not be made.
    fn apply_fix(&mut self) {
        let Some(preview) = self.fix.take() else {
            return;
        };
        let name = &preview.path;
        if std::fs::read_to_string(name).ok().as_deref() != Some(preview.original.as_str()) {
            let _ = self.rescan();
            self.notice = Some(format!(
                "{name} changed since the preview: nothing written, rescanned"
            ));
            return;
        }
        let file = Path::new(name)
            .canonicalize()
            .unwrap_or_else(|_| PathBuf::from(name));
        let (base, in_cwd) = backup_base(&file);
        let Some(kept) = gui_ops::backup(&base, &file) else {
            self.notice = Some(format!("could not back up {name}: nothing written"));
            return;
        };
        if let Err(e) = std::fs::write(&file, &preview.fixed) {
            self.notice = Some(format!("could not write {name}: {e}"));
            return;
        }
        // Short when it sits under the current folder; otherwise say which folder holds it.
        let kept = if in_cwd {
            kept
        } else {
            format!("{} in {}", kept, base.display())
        };
        let said = match self.rescan() {
            Ok(()) => format!("fixed {} in {name}, backup {kept}", preview.fixes),
            Err(e) => format!("fixed {name}, but the rescan failed: {e}"),
        };
        self.notice = Some(said);
    }

    fn fix_key(&mut self, code: KeyCode) {
        match code {
            // Only `y` writes. Enter means "switch pane" everywhere else, so it must not write here.
            KeyCode::Char('y') => self.apply_fix(),
            KeyCode::Char('n') | KeyCode::Esc | KeyCode::Char('q') => {
                self.fix = None;
                self.notice = Some("fix cancelled: nothing written".into());
            }
            KeyCode::Down | KeyCode::Char('j') => {
                if let Some(p) = &mut self.fix {
                    p.scroll = (p.scroll + 1).min(p.body_len().saturating_sub(1));
                }
            }
            KeyCode::Up | KeyCode::Char('k') => {
                if let Some(p) = &mut self.fix {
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

    /// Indices into the current file's issues that pass the severity filter and the search text.
    pub fn visible(&self) -> Vec<usize> {
        let Some(file) = self.current_file() else {
            return Vec::new();
        };
        let needle = self.query.to_lowercase();
        file.issues
            .iter()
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
        file.issues.get(n)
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
        if self.fix.is_some() {
            self.fix_key(code);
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
            KeyCode::Char('f') => self.preview_fix(),
            _ => {}
        }
        true
    }
}

/// Restores the terminal when dropped, so an error or a panic never leaves it in raw mode.
struct RawGuard;

impl RawGuard {
    fn enter() -> io::Result<RawGuard> {
        enable_raw_mode()?;
        execute!(io::stdout(), EnterAlternateScreen)?;
        Ok(RawGuard)
    }
}

impl Drop for RawGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }
}

/// Run the interactive browser until the user quits.
pub fn run(target: Option<&str>) -> io::Result<()> {
    if !io::stdout().is_terminal() {
        eprintln!("pipechecker tui needs an interactive terminal");
        std::process::exit(2);
    }
    let app = App::open(target).unwrap_or_else(|e| {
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
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        let p = app.fix.as_ref().expect("a preview opens");
        assert_eq!(p.fixes, 1);
        assert_eq!(p.edits.len(), 1);
        assert_eq!(p.edits[0].line, 6);
        assert!(p.edits[0].old.contains("actions/checkout"));
        assert!(p.edits[0].new.contains("actions/checkout@v7"));
        assert_eq!(p.warnings.len(), 1);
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
            assert!(app.fix.is_none());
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
        assert!(app.fix.is_none());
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
        assert!(app.fix.is_none());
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
        assert!(app.fix.is_none());
    }

    #[test]
    fn a_clean_file_has_nothing_to_preview() {
        let dir = Folder::new("clean");
        dir.write("a.yml", CLEAN);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        assert!(app.fix.is_none());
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
        let p = app.fix.as_ref().unwrap();
        assert_eq!(p.scroll, p.body_len() - 1);
        for _ in 0..500 {
            app.key(KeyCode::Up);
        }
        assert_eq!(app.fix.as_ref().unwrap().scroll, 0);
        for (w, h) in [(120, 40), (80, 24), (40, 10), (30, 8), (10, 3)] {
            let _ = frame(&app, w, h);
        }
        // Other keys do nothing while the question is open.
        app.key(KeyCode::Char('r'));
        app.key(KeyCode::Char('/'));
        assert!(app.fix.is_some() && !app.searching);
    }

    #[test]
    fn f_typed_into_the_search_is_text_not_a_fix() {
        let dir = Folder::new("search");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('/'));
        app.key(KeyCode::Char('f'));
        assert!(app.fix.is_none());
        assert_eq!(app.query, "f");
    }

    #[test]
    fn enter_does_not_write_the_fix() {
        let dir = Folder::new("enter");
        dir.write("a.yml", UNPINNED);
        let mut app = App::open(Some(&dir.path("a.yml"))).unwrap();
        app.key(KeyCode::Char('f'));
        app.key(KeyCode::Enter);
        assert!(app.fix.is_some(), "the question is still open");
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
        assert_eq!(app.fix.as_ref().unwrap().edits.len(), 1);
        app.key(KeyCode::Char('y'));
        assert_eq!(
            std::fs::read_to_string(dir.path("a.yml")).unwrap(),
            crlf.replace("actions/checkout", "actions/checkout@v7")
        );
    }
}
