//! Drawing for `pipechecker tui`. Every frame is a pure function of the `App`, so it renders on a fake terminal in tests.

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap},
    Frame,
};

use super::{line_of, App, FileEntry, Kind, Pane};
use crate::{Issue, Severity};

const WIDE: u16 = 100;
const MIN_W: u16 = 30;
const MIN_H: u16 = 8;

fn color(severity: &Severity) -> Color {
    match severity {
        Severity::Error => Color::Red,
        Severity::Warning => Color::Yellow,
        Severity::Info => Color::Cyan,
    }
}

fn label(severity: &Severity) -> &'static str {
    match severity {
        Severity::Error => "ERR ",
        Severity::Warning => "WARN",
        Severity::Info => "INFO",
    }
}

fn counts(file: &FileEntry) -> (usize, usize, usize) {
    let n = |s: Severity| file.issues.iter().filter(|i| i.severity == s).count();
    (n(Severity::Error), n(Severity::Warning), n(Severity::Info))
}

fn block(title: &str, focused: bool) -> Block<'static> {
    let style = if focused {
        Style::default().fg(Color::Green)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    Block::default()
        .borders(Borders::ALL)
        .border_style(style)
        .title(format!(" {title} "))
}

pub fn draw(f: &mut Frame, app: &App) {
    let area = f.size();
    if area.width < MIN_W || area.height < MIN_H {
        f.render_widget(
            Paragraph::new(format!("terminal too small (need {MIN_W}x{MIN_H})")),
            area,
        );
        return;
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(3),
            Constraint::Length(1),
        ])
        .split(area);
    draw_header(f, rows[0], app);
    draw_footer(f, rows[2], app);
    let body = rows[1];
    if area.width >= WIDE {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([
                Constraint::Percentage(25),
                Constraint::Percentage(38),
                Constraint::Percentage(37),
            ])
            .split(body);
        draw_files(f, cols[0], app);
        draw_findings(f, cols[1], app);
        draw_detail(f, cols[2], app);
    } else if app.pane == Pane::Files {
        draw_files(f, body, app);
    } else {
        let stack = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Percentage(45), Constraint::Percentage(55)])
            .split(body);
        draw_findings(f, stack[0], app);
        draw_detail(f, stack[1], app);
    }
    if app.preview.is_some() {
        draw_preview(f, body, app);
    }
    if app.explain.is_some() {
        draw_explain(f, body, app);
    }
    if app.help {
        draw_help(f, body);
    }
}

const KEYS: &[(&str, &str)] = &[
    ("↑ ↓  j k", "move; PageUp PageDown g G jump"),
    ("enter  l  →", "findings pane"),
    ("h  ←", "files pane"),
    ("tab", "switch pane"),
    ("1  2  3  0", "only errors / warnings / info / all"),
    ("/", "search the findings (enter keeps, esc clears)"),
    ("f", "preview a fix of the file; y writes it, with a backup"),
    (
        "s",
        "preview the comment that silences this finding; y writes it",
    ),
    (
        "b",
        "preview recording this finding in the baseline file; y records",
    ),
    ("v", "secret finding: y real secret, h harmless, n cancel"),
    ("e", "open the file at this finding in $VISUAL / $EDITOR"),
    (
        "u",
        "preview putting an earlier copy of the file back ([ ] pick the copy); y restores",
    ),
    (
        "x",
        "explain this finding; on a secret, what the network and the forest each made of it",
    ),
    (
        "S  B",
        "like s and b, for every finding of the selected rule in this file at once",
    ),
    (
        "H",
        "show / hide what comments, the baseline and off rules keep out; b on a baselined one takes it out again",
    ),
    (
        "r",
        "scan again (the browser also reloads when a listed file changes)",
    ),
    ("?", "this list"),
    ("q  esc", "quit (in a preview: cancel)"),
];

/// The key list, over the panes. Any key closes it.
fn draw_help(f: &mut Frame, area: Rect) {
    let w = area.width.saturating_sub(4).clamp(1, 96);
    let h = (KEYS.len() as u16 + 4).min(area.height);
    let popup = Rect {
        x: area.x + area.width.saturating_sub(w) / 2,
        y: area.y + area.height.saturating_sub(h) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, popup);
    let outer = block("Keys", true);
    let inner = outer.inner(popup);
    f.render_widget(outer, popup);
    let mut lines: Vec<Line> = KEYS
        .iter()
        .map(|(k, what)| {
            Line::from(vec![
                Span::styled(
                    format!("{k:<13}"),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Span::raw(*what),
            ])
        })
        .collect();
    lines.push(Line::from(Span::styled(
        "Nothing is written until you answer a preview. Any key closes this list.",
        Style::default().fg(Color::DarkGray),
    )));
    f.render_widget(Paragraph::new(lines), inner);
}

/// `x`: the explanation of the selected finding, over the panes. ↑↓ scroll, any other key closes it.
fn draw_explain(f: &mut Frame, area: Rect, app: &App) {
    let Some(e) = &app.explain else {
        return;
    };
    let w = area.width.saturating_sub(4).clamp(1, 100);
    let h = area.height.saturating_sub(2).max(1);
    let popup = Rect {
        x: area.x + area.width.saturating_sub(w) / 2,
        y: area.y + area.height.saturating_sub(h) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, popup);
    let outer = block(&e.title, true);
    let inner = outer.inner(popup);
    f.render_widget(outer, popup);
    if inner.height < 2 {
        return;
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);
    let lines: Vec<Line> = e.lines.iter().map(|l| Line::from(l.as_str())).collect();
    f.render_widget(
        Paragraph::new(lines).scroll((e.scroll.min(u16::MAX as usize) as u16, 0)),
        rows[0],
    );
    f.render_widget(
        Paragraph::new("↑↓ scroll · any other key closes (nothing here changes a file)")
            .style(Style::default().fg(Color::Green)),
        rows[1],
    );
}

/// The preview of a change: a box over the panes with what will be added or replaced, and the question.
fn draw_preview(f: &mut Frame, area: Rect, app: &App) {
    let Some(p) = &app.preview else {
        return;
    };
    let w = area.width.saturating_sub(4).clamp(1, 110);
    let h = area.height.saturating_sub(2).max(1);
    let popup = Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    };
    f.render_widget(Clear, popup);
    let file = p.path.rsplit(['/', '\\']).next().unwrap_or(&p.path);
    let (title, question) = match p.kind {
        Kind::Fix => (
            format!("Fix preview: {} change(s) in {file}", p.count),
            "y write it (a backup is kept) · n cancel · ↑↓ scroll",
        ),
        Kind::Suppress => (
            if p.count > 1 {
                format!("Suppress preview: {} comments added to {file}", p.count)
            } else {
                format!("Suppress preview: one comment added to {file}")
            },
            "y write it (a backup is kept) · n cancel · ↑↓ scroll",
        ),
        Kind::Label => (
            format!("Verdict: is this a real secret? ({file})"),
            "y real secret · h harmless · n cancel",
        ),
        Kind::Baseline => (
            if p.count > 1 {
                format!("Baseline preview: record {} findings of {file}", p.count)
            } else {
                format!("Baseline preview: record a finding of {file}")
            },
            "y record it · n cancel · ↑↓ scroll",
        ),
        Kind::Unbaseline => (
            format!("Baseline preview: take a finding of {file} out again"),
            "y take it out · n cancel · ↑↓ scroll",
        ),
        Kind::Restore => (
            format!("Restore preview: put an earlier copy of {file} back"),
            "y restore · [ older copy · ] newer copy · n cancel · ↑↓ scroll",
        ),
    };
    let outer = block(&title, true);
    let inner = outer.inner(popup);
    f.render_widget(outer, popup);
    if inner.height < 2 {
        return;
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);
    let mut lines: Vec<Line> = Vec::new();
    for e in &p.edits {
        let at = if e.line == 0 {
            String::new()
        } else {
            format!("L{}", e.line)
        };
        if e.shows_old() {
            lines.push(Line::from(Span::styled(
                format!("{at:<5}- {}", e.old.trim_end()),
                Style::default().fg(Color::Red),
            )));
        }
        if e.shows_new() {
            lines.push(Line::from(Span::styled(
                format!(
                    "{:<5}+ {}",
                    if e.old.is_empty() { at.as_str() } else { "" },
                    e.new.trim_end()
                ),
                Style::default().fg(Color::Green),
            )));
        }
    }
    if !p.notes.is_empty() {
        lines.push(Line::from(Span::styled(
            p.notes_title,
            Style::default().add_modifier(Modifier::BOLD),
        )));
        for n in &p.notes {
            lines.push(Line::from(Span::styled(
                format!("  {n}"),
                Style::default().fg(Color::Yellow),
            )));
        }
    }
    f.render_widget(
        Paragraph::new(lines).scroll((p.scroll.min(u16::MAX as usize) as u16, 0)),
        rows[0],
    );
    f.render_widget(
        Paragraph::new(question).style(Style::default().fg(Color::Green)),
        rows[1],
    );
}

fn draw_header(f: &mut Frame, area: Rect, app: &App) {
    let mut spans = vec![Span::styled(
        " PipeChecker ",
        Style::default()
            .add_modifier(Modifier::BOLD)
            .fg(Color::Green),
    )];
    // before the path, which can be long enough to push anything after it off the screen
    let hidden: usize = app.files.iter().map(|f| f.baselined).sum();
    if hidden > 0 {
        spans.push(Span::styled(
            format!("[baseline hides {hidden}] "),
            Style::default().fg(Color::Magenta),
        ));
    }
    if let Some(file) = app.current_file() {
        let (e, w, i) = counts(file);
        spans.push(Span::raw(format!("{} ", file.path)));
        spans.push(Span::styled(
            format!("{e} errors "),
            Style::default().fg(Color::Red),
        ));
        spans.push(Span::styled(
            format!("{w} warnings "),
            Style::default().fg(Color::Yellow),
        ));
        spans.push(Span::styled(
            format!("{i} info"),
            Style::default().fg(Color::Cyan),
        ));
    }
    if let Some(s) = &app.severity {
        spans.push(Span::raw(format!("  [only {}]", label(s).trim())));
    }
    if !app.query.is_empty() {
        spans.push(Span::raw(format!("  [search: {}]", app.query)));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_footer(f: &mut Frame, area: Rect, app: &App) {
    let (text, color) = match (&app.notice, app.searching) {
        (Some(notice), false) => (format!(" {notice}"), Color::Yellow),
        (_, true) => (
            format!(" /{}█   enter keep · esc clear", app.query),
            Color::DarkGray,
        ),
        (None, false) => (
            " ? keys · f fix · s suppress · b baseline · v verdict · e edit · q quit".to_string(),
            Color::DarkGray,
        ),
    };
    f.render_widget(Paragraph::new(text).style(Style::default().fg(color)), area);
}

/// The folder every listed file shares, with its trailing slash (empty for a single file), so the list can drop it.
fn shared_folder(files: &[FileEntry]) -> &str {
    let Some(first) = files.first() else {
        return "";
    };
    let end = first.path.rfind('/').map_or(0, |n| n + 1);
    let folder = &first.path[..end];
    if files.iter().all(|f| f.path.starts_with(folder)) {
        folder
    } else {
        ""
    }
}

fn draw_files(f: &mut Frame, area: Rect, app: &App) {
    let folder = shared_folder(&app.files);
    let items: Vec<ListItem> = app
        .files
        .iter()
        .map(|file| {
            let tail = if file.error.is_some() {
                " ✗".to_string()
            } else {
                let (e, w, i) = counts(file);
                format!(" {e}E {w}W {i}I")
            };
            ListItem::new(format!("{}{tail}", &file.path[folder.len()..]))
        })
        .collect();
    let mut state = ListState::default().with_selected(Some(app.file_sel));
    let list = List::new(items)
        .block(block(
            if folder.is_empty() {
                "Files"
            } else {
                folder.trim_end_matches('/')
            },
            app.pane == Pane::Files,
        ))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    f.render_stateful_widget(list, area, &mut state);
}

fn draw_findings(f: &mut Frame, area: Rect, app: &App) {
    let focused = app.pane == Pane::Findings;
    let Some(file) = app.current_file() else {
        f.render_widget(block("Findings", focused), area);
        return;
    };
    if let Some(error) = &file.error {
        f.render_widget(
            Paragraph::new(format!("could not audit this file:\n{error}"))
                .wrap(Wrap { trim: false })
                .block(block("Findings", focused)),
            area,
        );
        return;
    }
    let visible = app.visible();
    let rows = app.rows(file);
    if visible.is_empty() {
        let note = if rows.is_empty() && !file.hidden.is_empty() {
            format!("no findings ({} hidden: H shows them)", file.hidden.len())
        } else if rows.is_empty() {
            "no findings".to_string()
        } else {
            "no findings match the filter".to_string()
        };
        f.render_widget(Paragraph::new(note).block(block("Findings", focused)), area);
        return;
    }
    let items: Vec<ListItem> = visible
        .iter()
        .map(|&n| {
            let (issue, why) = rows[n];
            let code = issue.rule_code.unwrap_or("-----");
            let mut spans = vec![Span::styled(
                label(&issue.severity),
                Style::default().fg(color(&issue.severity)),
            )];
            // before the message, which a narrow pane cuts off; the column keeps the rows lined up
            if app.show_hidden {
                spans.push(Span::styled(
                    format!(
                        " {:<10}",
                        why.map_or(String::new(), |w| format!("[{}]", w.label()))
                    ),
                    Style::default().fg(Color::Magenta),
                ));
            }
            spans.push(Span::raw(format!(
                " {code} L{:<4} {}",
                line_of(issue),
                issue.message
            )));
            ListItem::new(Line::from(spans))
        })
        .collect();
    let title = if app.show_hidden {
        format!(
            "Findings {}/{} (incl. {} hidden)",
            visible.len(),
            rows.len(),
            file.hidden.len()
        )
    } else {
        format!("Findings {}/{}", visible.len(), file.issues.len())
    };
    let mut state = ListState::default().with_selected(Some(app.finding_sel));
    let list = List::new(items)
        .block(block(&title, focused))
        .highlight_style(Style::default().add_modifier(Modifier::REVERSED));
    f.render_stateful_widget(list, area, &mut state);
}

fn detail_lines(app: &App, issue: &Issue, height: usize) -> Vec<Line<'static>> {
    let mut lines = vec![Line::from(vec![
        Span::styled(
            format!("{} ", label(&issue.severity)),
            Style::default()
                .fg(color(&issue.severity))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            issue.rule_code.unwrap_or("").to_string(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
    ])];
    lines.push(Line::raw(issue.message.clone()));
    if let Some(loc) = &issue.location {
        let job = loc
            .job
            .as_deref()
            .map_or(String::new(), |j| format!(" · job {j}"));
        lines.push(Line::styled(
            format!("line {}{job}", loc.line),
            Style::default().fg(Color::DarkGray),
        ));
    }
    if let Some(score) = issue.ml_score {
        lines.push(Line::styled(
            format!("detector score {score:.2}"),
            Style::default().fg(Color::DarkGray),
        ));
    }
    if let Some(hint) = &issue.suggestion {
        lines.push(Line::raw(""));
        lines.push(Line::styled(
            format!("fix: {hint}"),
            Style::default().fg(Color::Green),
        ));
    }
    let room = height.saturating_sub(lines.len() + 3);
    let context = app.context((room / 2).clamp(1, 6));
    if !context.is_empty() {
        lines.push(Line::raw(""));
        for (n, text, own) in context {
            let style = if own {
                Style::default().fg(Color::Red).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::Gray)
            };
            lines.push(Line::styled(format!("{n:>4} │ {text}"), style));
        }
    }
    lines
}

fn draw_detail(f: &mut Frame, area: Rect, app: &App) {
    let outer = block("Detail", false);
    let inner = outer.inner(area);
    f.render_widget(outer, area);
    match app.selected_issue() {
        Some(issue) => f.render_widget(
            Paragraph::new(detail_lines(app, issue, inner.height as usize))
                .wrap(Wrap { trim: false }),
            inner,
        ),
        None => f.render_widget(Paragraph::new("select a finding"), inner),
    }
}
