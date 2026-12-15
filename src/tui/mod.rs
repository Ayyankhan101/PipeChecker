//! `pipechecker tui`: browse findings in the terminal.
//!
//! The model in this file has no terminal in it: it audits files with the same options the command line uses,
//! holds the selection and the filters, and answers `key` presses. `ui` draws it, so every screen can be tested
//! with a fake terminal. This first stage only reads: nothing here writes a workflow file.

mod ui;

use std::io::{self, IsTerminal};
use std::path::Path;
use std::time::Duration;

use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{backend::CrosstermBackend, Terminal};

use crate::{
    audit_file, discover_workflows, AuditOptions, Config, DiscoveryOptions, Issue, Severity,
};

/// One workflow file, audited.
pub struct FileEntry {
    pub path: String,
    pub source: String,
    /// Sorted: errors first, then warnings, then info, each by line.
    pub issues: Vec<Issue>,
    /// Set when the file could not be read or parsed; `issues` is empty then.
    pub error: Option<String>,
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
            }
        }
        Err(e) => FileEntry {
            path: path.to_string(),
            source,
            issues: Vec::new(),
            error: Some(e.to_string()),
        },
    }
}

impl App {
    /// Build the browser for `target`: one workflow file, a folder to search, or (None) the current folder.
    pub fn open(target: Option<&str>) -> Result<App, String> {
        let config = crate::config::try_load()?;
        let options = AuditOptions {
            check_docker_images: true,
            strict_mode: false,
            rules: Some(config.rules),
        };
        let paths: Vec<String> = match target {
            Some(t) if Path::new(t).is_file() => vec![t.to_string()],
            Some(t) if Path::new(t).is_dir() => {
                discover_workflows(Path::new(t), &DiscoveryOptions::default())
            }
            Some(t) => return Err(format!("{t}: no such file or folder")),
            None => discover_workflows(Path::new("."), &DiscoveryOptions::default()),
        };
        let multi = paths.len() > 1;
        let files = paths
            .iter()
            .filter(|p| !(multi && config.should_ignore(p)))
            .map(|p| load_entry(p, options, &config))
            .collect();
        Ok(App::from_files(files))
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
        }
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
    loop {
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
}
