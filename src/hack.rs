//! `pipechecker hack`: an animated, hacker-style terminal dashboard.
//!
//! It runs the real auditors on a workflow and replays the result as a scan: a beam sweeps the source, the job graph
//! is mapped, the check groups light up one by one, and the secret detector's 64 neurons fire for each value. Every
//! frame is a pure function of the report and a clock, so the whole animation can be tested without a terminal.

use std::io::{self, IsTerminal};
use std::path::Path;
use std::time::{Duration, Instant};

use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::{Backend, CrosstermBackend},
    buffer::Buffer,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    widgets::{Block, BorderType, Borders, Widget},
    Frame, Terminal,
};

use crate::auditors::secret_model::{confirm_threshold, sure_threshold, trace, Trace};
use crate::gui_report::{build_report_at, raw_values, Report};
use crate::{discover_workflows, parsers, AuditOptions, DiscoveryOptions};

const MIN_W: u16 = 100;
const MIN_H: u16 = 34;

const GREEN: Color = Color::Rgb(0, 255, 140);
const DIM: Color = Color::Rgb(0, 120, 70);
const DARK: Color = Color::Rgb(0, 45, 28);
const RED: Color = Color::Rgb(255, 70, 70);
const AMBER: Color = Color::Rgb(255, 190, 40);
const CYAN: Color = Color::Rgb(70, 225, 255);
const WHITE: Color = Color::Rgb(225, 255, 238);

// ---------------------------------------------------------------------------------------------------------------------
// small helpers

fn hash(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

fn glyph(seed: u64) -> char {
    const G: &[u8] = b"01abcdef23456789#$%&*+=<>?/|";
    G[(hash(seed) % G.len() as u64) as usize] as char
}

fn rgb(c: (u8, u8, u8), k: f64) -> Color {
    let k = k.clamp(0.0, 1.0);
    Color::Rgb(
        (c.0 as f64 * k) as u8,
        (c.1 as f64 * k) as u8,
        (c.2 as f64 * k) as u8,
    )
}

fn progress(t: f64, start: f64, dur: f64) -> f64 {
    if dur <= 0.0 {
        return 1.0;
    }
    ((t - start) / dur).clamp(0.0, 1.0)
}

fn put(buf: &mut Buffer, clip: Rect, x: i32, y: i32, s: &str, style: Style) {
    if y < clip.y as i32 || y >= clip.y as i32 + clip.height as i32 {
        return;
    }
    for (cx, ch) in (x..).zip(s.chars()) {
        if cx >= clip.x as i32 && cx < clip.x as i32 + clip.width as i32 {
            buf.get_mut(cx as u16, y as u16)
                .set_char(ch)
                .set_style(style);
        }
    }
}

/// True during the first half of every `period_ms`, for blinking things.
fn blink_on(t_ms: f64, period_ms: f64) -> bool {
    ((t_ms / period_ms) as u64) & 1 == 0
}

fn fg(c: Color) -> Style {
    Style::default().fg(c)
}

fn bold(c: Color) -> Style {
    Style::default().fg(c).add_modifier(Modifier::BOLD)
}

fn panel(buf: &mut Buffer, area: Rect, title: &str, color: Color) -> Rect {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Plain)
        .border_style(fg(color))
        .title(format!("╡ {title} ╞"))
        .title_style(bold(color));
    let inner = block.inner(area);
    block.render(area, buf);
    inner
}

fn short(id: &str) -> &'static str {
    match id {
        "structure" => "STRUCTURE",
        "order" => "JOB ORDER",
        "secrets" => "SECRETS",
        "versions" => "VERSIONS",
        "timeouts" => "TIME LIMITS",
        "permissions" => "PERMISSIONS",
        "concurrency" => "DUPLICATES",
        "artifacts" => "CACHES",
        "matrix" => "MATRIX",
        "deprecated" => "OUTDATED",
        "cost" => "COST",
        "history" => "RUN HISTORY",
        _ => "CHECK",
    }
}

fn sev_color(sev: &str) -> Color {
    match sev {
        "error" => RED,
        "warning" => AMBER,
        _ => CYAN,
    }
}

/// Falling green code, drawn over `area` with the given brightness.
fn rain(buf: &mut Buffer, area: Rect, t_ms: f64, strength: f64) {
    let h = area.height as i64;
    if h == 0 {
        return;
    }
    for dx in 0..area.width {
        let seed = hash((area.x + dx) as u64 * 7919 + 13);
        if seed % 3 < 1 {
            continue;
        }
        let speed = 5.0 + (seed % 9) as f64;
        let len = 5 + ((seed >> 8) % 9) as i64;
        let cycle = h + len;
        let head = ((t_ms / 1000.0 * speed) as i64 + ((seed >> 16) % cycle as u64) as i64) % cycle;
        for k in 0..len {
            let y = head - k;
            if y < 0 || y >= h {
                continue;
            }
            let c = if k == 0 {
                rgb((200, 255, 225), strength)
            } else {
                rgb(
                    (0, 255, 120),
                    strength * (1.0 - k as f64 / len as f64) * 0.8,
                )
            };
            let ch = glyph(seed ^ (y as u64 * 131) ^ ((t_ms / 90.0) as u64));
            buf.get_mut(area.x + dx, area.y + y as u16)
                .set_char(ch)
                .set_style(fg(c));
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// the scan: data and timeline

struct BrainView {
    key: String,
    preview: String,
    length: usize,
    trace: Trace,
    flagged: bool,
    old: bool,
}

struct Timeline {
    intro: f64,
    scan: f64,
    detect: f64,
    map: f64,
    checks: f64,
    brain: f64,
    report: f64,
    map_gap: f64,
    check_gap: f64,
    brain_gap: f64,
}

impl Timeline {
    fn new(lines: usize, jobs: usize, checks: usize, brains: usize, intro: bool) -> Timeline {
        let map_gap = (2000.0 / jobs.max(1) as f64).clamp(25.0, 170.0);
        let brain_gap = if brains == 0 {
            650.0
        } else {
            (6000.0f64 / brains as f64).min(650.0)
        };
        Timeline {
            intro: if intro { 1500.0 } else { 0.0 },
            scan: (lines as f64 * 35.0).clamp(800.0, 2400.0),
            detect: 500.0,
            map: map_gap * jobs as f64 + 300.0,
            checks: 170.0 * checks as f64 + 200.0,
            brain: if brains == 0 {
                500.0
            } else {
                brain_gap * brains as f64
            },
            report: 1400.0,
            map_gap,
            check_gap: 170.0,
            brain_gap,
        }
    }
    fn s_scan(&self) -> f64 {
        self.intro
    }
    fn s_detect(&self) -> f64 {
        self.s_scan() + self.scan
    }
    fn s_map(&self) -> f64 {
        self.s_detect() + self.detect
    }
    fn s_checks(&self) -> f64 {
        self.s_map() + self.map
    }
    fn s_brain(&self) -> f64 {
        self.s_checks() + self.checks
    }
    fn s_report(&self) -> f64 {
        self.s_brain() + self.brain
    }
    fn end(&self) -> f64 {
        self.s_report() + self.report
    }
    /// 0 intro, 1 read, 2 kind, 3 map, 4 checks, 5 brain, 6 done
    fn phase(&self, t: f64) -> usize {
        if t < self.s_scan() {
            0
        } else if t < self.s_detect() {
            1
        } else if t < self.s_map() {
            2
        } else if t < self.s_checks() {
            3
        } else if t < self.s_brain() {
            4
        } else if t < self.s_report() {
            5
        } else {
            6
        }
    }
}

struct Scan {
    name: String,
    content: String,
    report: Option<Report>,
    error: Option<String>,
    brains: Vec<BrainView>,
    skipped: usize,
    log: Vec<(f64, String, Color)>,
    tl: Timeline,
}

fn build_scan(name: &str, content: &str, intro: bool) -> Scan {
    // settings with a mistake are shown as the error: a check on the default settings would look like the real one
    let report = crate::try_load().and_then(|config| {
        let options = AuditOptions {
            check_docker_images: true,
            strict_mode: false,
            rules: Some(config.rules),
        };
        build_report_at(content, name, Path::new(name), options, &config).map_err(|e| e.to_string())
    });
    let report = match report {
        Ok(r) => r,
        Err(e) => {
            let tl = Timeline::new(content.lines().count(), 0, 0, 0, intro);
            return Scan {
                name: name.to_string(),
                content: content.to_string(),
                report: None,
                error: Some(e),
                brains: Vec::new(),
                skipped: 0,
                log: Vec::new(),
                tl,
            };
        }
    };
    let mut brains = Vec::new();
    let mut skipped = 0;
    if let Ok(provider) = parsers::detect_provider(content) {
        if let Ok(pipeline) = parsers::parse(content, provider) {
            for ((_, key, value, place), info) in
                raw_values(&pipeline).into_iter().zip(&report.values)
            {
                if info.skip_reason.is_some() {
                    skipped += 1;
                    continue;
                }
                brains.push(BrainView {
                    trace: trace(&key, &value, place),
                    preview: info.preview.clone(),
                    length: info.length,
                    flagged: info.flagged,
                    old: info.heuristic,
                    key,
                });
            }
        }
    }
    let tl = Timeline::new(
        report.lines,
        report.jobs.len(),
        report.checks.len(),
        brains.len(),
        intro,
    );
    let mut log = vec![
        (
            tl.s_scan(),
            format!("open {name} ({} lines)", report.lines),
            GREEN,
        ),
        (
            tl.s_detect(),
            format!("provider = {}", report.provider),
            CYAN,
        ),
    ];
    for i in &report.issues {
        if !i.whole_file {
            let t = tl.s_scan() + tl.scan * (i.line as f64 / report.lines.max(1) as f64);
            let text: String = i.message.chars().take(70).collect();
            log.push((
                t,
                format!("L{:<3} [{}] {text}", i.line, i.code.unwrap_or("----")),
                sev_color(i.severity),
            ));
        }
    }
    for (n, j) in report.jobs.iter().enumerate() {
        let needs = if j.needs.is_empty() {
            String::new()
        } else {
            format!(" <- {}", j.needs.join(","))
        };
        log.push((
            tl.s_map() + tl.map_gap * n as f64,
            format!("job {} :: {} steps{needs}", j.id, j.steps),
            GREEN,
        ));
    }
    for (n, c) in report.checks.iter().enumerate() {
        let (txt, col) = match c.status {
            "ran" if c.found > 0 => (format!("{} HIT", c.found), RED),
            "ran" => ("clear".to_string(), GREEN),
            "not_applicable" => ("n/a".to_string(), DIM),
            _ => ("off".to_string(), DIM),
        };
        log.push((
            tl.s_checks() + tl.check_gap * n as f64,
            format!("check {} :: {txt}", short(c.id).to_lowercase()),
            col,
        ));
    }
    for (n, b) in brains.iter().enumerate() {
        let (txt, col) = if b.flagged {
            ("ALARM", RED)
        } else {
            ("quiet", GREEN)
        };
        log.push((
            tl.s_brain() + tl.brain_gap * n as f64,
            format!("brain {} :: {:.0}% :: {txt}", b.key, b.trace.score * 100.0),
            col,
        ));
    }
    log.push((
        tl.s_report(),
        format!(
            "done :: {} fix / {} warn / {} tip",
            report.counts.errors, report.counts.warnings, report.counts.infos
        ),
        AMBER,
    ));
    log.sort_by(|a, b| a.0.total_cmp(&b.0));
    Scan {
        name: name.to_string(),
        content: content.to_string(),
        report: Some(report),
        error: None,
        brains,
        skipped,
        log,
        tl,
    }
}

pub struct App {
    sources: Vec<(String, String)>,
    idx: usize,
    scan: Scan,
    clock: f64,
    paused: bool,
    speed: f64,
    scroll: i32,
    brain_sel: usize,
    intro: bool,
}

fn demo_sources() -> Vec<(String, String)> {
    let samples: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("gui/samples.json")).unwrap_or_default();
    samples
        .iter()
        .filter_map(|s| {
            Some((
                format!("demo:{}", s.get("id")?.as_str()?),
                s.get("yaml")?.as_str()?.to_string(),
            ))
        })
        .collect()
}

impl App {
    pub fn new(file: Option<&str>) -> App {
        let mut sources: Vec<(String, String)> = Vec::new();
        if let Some(f) = file {
            if let Ok(c) = std::fs::read_to_string(f) {
                sources.push((f.to_string(), c));
            }
        } else {
            for f in discover_workflows(Path::new("."), &DiscoveryOptions::default()) {
                if let Ok(c) = std::fs::read_to_string(&f) {
                    sources.push((f, c));
                }
            }
        }
        let demos = demo_sources();
        // demos stand in when nothing was found, so the screen is never empty
        if sources.is_empty() {
            sources = demos;
        } else {
            sources.extend(demos);
        }
        let scan = build_scan(&sources[0].0, &sources[0].1, true);
        App {
            sources,
            idx: 0,
            scan,
            clock: 0.0,
            paused: false,
            speed: 1.0,
            scroll: 0,
            brain_sel: 0,
            intro: true,
        }
    }

    fn load(&mut self, idx: usize, intro: bool) {
        self.idx = idx % self.sources.len();
        let (n, c) = &self.sources[self.idx];
        self.scan = build_scan(n, c, intro);
        self.clock = 0.0;
        self.scroll = 0;
        self.brain_sel = self.scan.brains.iter().position(|b| b.flagged).unwrap_or(0);
        self.intro = intro;
    }

    fn tick(&mut self, dt_ms: f64) {
        if !self.paused {
            self.clock = (self.clock + dt_ms * self.speed).min(self.scan.tl.end() + 3_600_000.0);
        }
    }

    /// Handle a key; returns false to quit.
    pub fn key(&mut self, code: KeyCode) -> bool {
        let n = self.sources.len();
        match code {
            KeyCode::Char('q') | KeyCode::Esc => return false,
            KeyCode::Char(' ') => self.paused = !self.paused,
            KeyCode::Right | KeyCode::Tab | KeyCode::Char('n') => self.load(self.idx + 1, false),
            KeyCode::Left | KeyCode::BackTab | KeyCode::Char('p') => {
                self.load(self.idx + n - 1, false)
            }
            KeyCode::Char('r') => self.load(self.idx, false),
            KeyCode::Char('s') => self.clock = self.scan.tl.end(),
            KeyCode::Char('+') | KeyCode::Char('=') => self.speed = (self.speed * 2.0).min(8.0),
            KeyCode::Char('-') => self.speed = (self.speed / 2.0).max(0.25),
            KeyCode::Char(']') => {
                let m = self.scan.brains.len().max(1);
                self.brain_sel = (self.brain_sel + 1) % m;
            }
            KeyCode::Char('[') => {
                let m = self.scan.brains.len().max(1);
                self.brain_sel = (self.brain_sel + m - 1) % m;
            }
            KeyCode::Down | KeyCode::Char('j') => self.scroll += 2,
            KeyCode::Up | KeyCode::Char('k') => self.scroll -= 2,
            _ => {}
        }
        true
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// drawing

fn draw_header(buf: &mut Buffer, area: Rect, app: &App) {
    let t = app.clock;
    let tl = &app.scan.tl;
    rain(buf, area, t, 0.35);
    let glitch = t < tl.intro + 900.0;
    let mut logo = String::from(" ▓▒░ PIPECHECKER ░▒▓ ");
    if glitch {
        logo = logo
            .chars()
            .enumerate()
            .map(|(i, c)| {
                if c != ' ' && hash(i as u64 + (t / 70.0) as u64 * 31) % 5 < 1 {
                    glyph(i as u64 + t as u64)
                } else {
                    c
                }
            })
            .collect();
    }
    put(
        buf,
        area,
        area.x as i32 + 1,
        area.y as i32,
        &logo,
        bold(GREEN),
    );
    put(
        buf,
        area,
        area.x as i32 + 24,
        area.y as i32,
        "// CI/CD THREAT SCANNER · learned secret detector online",
        fg(DIM),
    );
    let names = ["BOOT", "READ", "KIND", "MAP", "CHECKS", "BRAIN", "DONE"];
    let ph = tl.phase(t);
    let mut x = area.x as i32 + 1;
    for (i, n) in names.iter().enumerate() {
        let (txt, style) = if i < ph {
            (format!("[✓ {n}]"), fg(GREEN))
        } else if i == ph {
            let blink = blink_on(t, 250.0);
            (
                format!("[▶ {n}]"),
                if blink { bold(WHITE) } else { bold(GREEN) },
            )
        } else {
            (format!("[· {n}]"), fg(DARK))
        };
        put(buf, area, x, area.y as i32 + 1, &txt, style);
        x += txt.chars().count() as i32 + 1;
    }
    let w = area.width.saturating_sub(2) as usize;
    let p = (t / tl.end()).clamp(0.0, 1.0);
    let filled = (p * w as f64) as usize;
    let bar: String = (0..w).map(|i| if i < filled { '█' } else { '░' }).collect();
    put(
        buf,
        area,
        area.x as i32 + 1,
        area.y as i32 + 2,
        &bar,
        fg(if p >= 1.0 { GREEN } else { DIM }),
    );
    if let Some(r) = &app.scan.report {
        if ph >= 6 {
            let threats = r.counts.errors + r.counts.warnings;
            let blink = blink_on(t, 400.0);
            let (txt, col) = if r.counts.errors > 0 {
                (
                    format!("▲ {} FIX · {} WARN", r.counts.errors, r.counts.warnings),
                    RED,
                )
            } else if threats > 0 {
                (format!("▲ {threats} WARN · 0 FIX"), AMBER)
            } else {
                ("■ ALL CLEAR".to_string(), GREEN)
            };
            let style = if blink { bold(col) } else { fg(col) };
            let x = area.x as i32 + area.width as i32 - txt.chars().count() as i32 - 2;
            put(buf, area, x, area.y as i32, &txt, style);
        } else {
            let dots = ".".repeat(((t / 300.0) as usize) % 4);
            let msg = format!("SCANNING{dots:<3}");
            let x = area.x as i32 + area.width as i32 - msg.len() as i32 - 2;
            put(buf, area, x, area.y as i32, &msg, bold(AMBER));
        }
    }
}

fn draw_source(buf: &mut Buffer, area: Rect, app: &App) {
    let inner = panel(buf, area, &format!("SOURCE · {}", app.scan.name), GREEN);
    let tl = &app.scan.tl;
    let t = app.clock;
    let lines: Vec<&str> = app.scan.content.lines().collect();
    let total = lines.len().max(1);
    let p = progress(t, tl.s_scan(), tl.scan);
    let beam = p * total as f64;
    let h = inner.height as i32;
    let follow = (beam as i32 - h / 2).max(0);
    let max_top = (total as i32 - h).max(0);
    let top = if p < 1.0 {
        follow.min(max_top)
    } else {
        app.scroll.clamp(0, max_top)
    };
    for row in 0..h {
        let li = (top + row) as usize;
        if li >= lines.len() {
            break;
        }
        let line_no = li + 1;
        let scanned = (li as f64) < beam;
        let at_beam = p < 1.0 && (li as f64) <= beam && beam < li as f64 + 1.0;
        let issue = app.scan.report.as_ref().and_then(|r| {
            r.issues
                .iter()
                .filter(|i| !i.whole_file && i.line == line_no)
                .map(|i| i.severity)
                .min_by_key(|s| match *s {
                    "error" => 0,
                    "warning" => 1,
                    _ => 2,
                })
        });
        let y = inner.y as i32 + row;
        let num = format!("{line_no:>3} ");
        let beam_style = bold(WHITE).bg(Color::Rgb(0, 90, 50));
        let (text_style, num_style) = if at_beam {
            (beam_style, beam_style)
        } else if scanned {
            match issue {
                Some("error") => (fg(WHITE).bg(Color::Rgb(70, 10, 10)), fg(RED)),
                Some("warning") => (fg(WHITE).bg(Color::Rgb(70, 45, 0)), fg(AMBER)),
                Some(_) => (fg(WHITE).bg(Color::Rgb(10, 35, 70)), fg(CYAN)),
                None => (fg(Color::Rgb(150, 230, 190)), fg(DIM)),
            }
        } else {
            (fg(DARK), fg(DARK))
        };
        if at_beam || (scanned && issue.is_some()) {
            put(
                buf,
                inner,
                inner.x as i32,
                y,
                &" ".repeat(inner.width as usize),
                text_style,
            );
        }
        put(buf, inner, inner.x as i32, y, &num, num_style);
        let marker = if at_beam {
            "▶"
        } else if scanned && issue.is_some() {
            "●"
        } else {
            " "
        };
        put(buf, inner, inner.x as i32 + 4, y, marker, text_style);
        put(buf, inner, inner.x as i32 + 6, y, lines[li], text_style);
    }
}

type DepthMap = std::collections::HashMap<String, usize>;

fn layers(report: &Report) -> (Vec<usize>, Vec<bool>) {
    let n = report.jobs.len();
    let idx: DepthMap = report
        .jobs
        .iter()
        .enumerate()
        .map(|(i, j)| (j.id.clone(), i))
        .collect();
    let mut depth = vec![None::<usize>; n];
    let mut looped = vec![false; n];

    fn visit(
        i: usize,
        report: &Report,
        idx: &DepthMap,
        depth: &mut [Option<usize>],
        looped: &mut [bool],
        stack: &mut Vec<usize>,
    ) -> usize {
        if let Some(d) = depth[i] {
            return d;
        }
        if let Some(pos) = stack.iter().position(|&s| s == i) {
            for &s in &stack[pos..] {
                looped[s] = true;
            }
            return 0;
        }
        stack.push(i);
        let mut d = 0;
        for need in &report.jobs[i].needs {
            if let Some(&k) = idx.get(need) {
                d = d.max(visit(k, report, idx, depth, looped, stack) + 1);
            }
        }
        stack.pop();
        depth[i] = Some(d);
        d
    }
    for i in 0..n {
        let mut stack = Vec::new();
        visit(i, report, &idx, &mut depth, &mut looped, &mut stack);
    }
    // Two CircleCI workflows can run the same jobs in opposite orders, which looks like a loop here and is none.
    if !report.issues.iter().any(|i| i.code == Some("PC005")) {
        looped.fill(false);
    }
    (depth.into_iter().map(|d| d.unwrap_or(0)).collect(), looped)
}

fn job_color(report: &Report, id: &str) -> Color {
    let worst = report
        .issues
        .iter()
        .filter(|i| i.job.as_deref() == Some(id))
        .map(|i| match i.severity {
            "error" => 0,
            "warning" => 1,
            _ => 2,
        })
        .min();
    match worst {
        Some(0) => RED,
        Some(1) => AMBER,
        Some(_) => CYAN,
        None => GREEN,
    }
}

/// Path of an edge as (x, y, char) cells, from the right side of one box to the left side of the next.
fn edge_path(x1: i32, y1: i32, x2: i32, y2: i32) -> Vec<(i32, i32, char)> {
    let mut v = Vec::new();
    let xm = (x1 + x2) / 2;
    let step = |a: i32, b: i32| if b >= a { 1 } else { -1 };
    let mut x = x1;
    while x != xm {
        v.push((x, y1, '─'));
        x += step(x1, xm);
    }
    let mut y = y1;
    while y != y2 {
        v.push((xm, y, '│'));
        y += step(y1, y2);
    }
    let mut x = xm;
    while x != x2 {
        v.push((x, y2, '─'));
        x += step(xm, x2);
    }
    v.push((x2, y2, if x2 >= x1 { '▶' } else { '◀' }));
    v
}

fn draw_graph(buf: &mut Buffer, area: Rect, app: &App) {
    let inner = panel(buf, area, "JOB GRAPH", CYAN);
    let Some(r) = &app.scan.report else {
        return;
    };
    let tl = &app.scan.tl;
    let t = app.clock;
    if r.jobs.is_empty() {
        put(
            buf,
            inner,
            inner.x as i32 + 1,
            inner.y as i32,
            "no jobs",
            fg(DIM),
        );
        return;
    }
    let colored = t >= tl.s_checks();
    let shown = if t < tl.s_map() {
        0
    } else {
        (((t - tl.s_map()) / tl.map_gap) as usize + 1).min(r.jobs.len())
    };
    if r.jobs.len() > 14 {
        let per_row = (inner.width as usize / 2).max(1);
        for (i, j) in r.jobs.iter().enumerate().take(shown) {
            let x = inner.x as i32 + (i % per_row) as i32 * 2;
            let y = inner.y as i32 + (i / per_row) as i32;
            let col = if colored { job_color(r, &j.id) } else { GREEN };
            put(buf, inner, x, y, "■", fg(col));
        }
        return;
    }
    let (depth, looped) = layers(r);
    let mut row_of_depth: std::collections::HashMap<usize, i32> = std::collections::HashMap::new();
    let mut pos: Vec<(i32, i32)> = Vec::new();
    for d in &depth {
        let row = row_of_depth.entry(*d).or_insert(0);
        pos.push((
            inner.x as i32 + 1 + *d as i32 * 22,
            inner.y as i32 + *row * 4,
        ));
        *row += 1;
    }
    let idx: DepthMap = r
        .jobs
        .iter()
        .enumerate()
        .map(|(i, j)| (j.id.clone(), i))
        .collect();
    let mut e = 0;
    for (i, j) in r.jobs.iter().enumerate() {
        for need in &j.needs {
            let Some(&k) = idx.get(need) else { continue };
            e += 1;
            if i >= shown || k >= shown {
                continue;
            }
            let bad = looped[i] && looped[k];
            let col = if bad { RED } else { DIM };
            let path = edge_path(pos[k].0 + 16, pos[k].1 + 1, pos[i].0 - 1, pos[i].1 + 1);
            for (x, y, c) in &path {
                put(buf, inner, *x, *y, &c.to_string(), fg(col));
            }
            if shown >= r.jobs.len() && !path.is_empty() {
                let f = ((t / 1400.0) + e as f64 * 0.31).fract();
                let (x, y, _) = path[(f * (path.len() - 1) as f64) as usize];
                put(buf, inner, x, y, "◆", bold(if bad { RED } else { WHITE }));
            }
        }
    }
    for (i, j) in r.jobs.iter().enumerate().take(shown) {
        let age = t - (tl.s_map() + tl.map_gap * i as f64);
        let col = if colored { job_color(r, &j.id) } else { GREEN };
        let fresh = age < 260.0;
        let (tl_c, tr_c, bl_c, br_c, hz, vt) = if fresh {
            ('╔', '╗', '╚', '╝', '═', '║')
        } else {
            ('┌', '┐', '└', '┘', '─', '│')
        };
        let (x, y) = pos[i];
        let style = if fresh { bold(WHITE) } else { fg(col) };
        let top = format!("{tl_c}{}{tr_c}", hz.to_string().repeat(14));
        let bot = format!("{bl_c}{}{br_c}", hz.to_string().repeat(14));
        let n = r
            .issues
            .iter()
            .filter(|x| x.job.as_deref() == Some(&j.id))
            .count();
        let id: String = j.id.chars().take(10).collect();
        let badge = if colored && n > 0 {
            format!("●{n}")
        } else {
            String::new()
        };
        let mid = format!("{vt} {id:<10}{badge:>2} {vt}");
        put(buf, inner, x, y, &top, style);
        put(buf, inner, x, y + 1, &mid, style);
        put(buf, inner, x, y + 2, &bot, style);
        let steps: String = "▪".repeat(j.steps.min(14));
        put(buf, inner, x + 1, y + 3, &steps, fg(DIM));
        if looped[i] && colored {
            put(buf, inner, x + 16, y, "⟲", bold(RED));
        }
    }
}

fn draw_checks(buf: &mut Buffer, area: Rect, app: &App) {
    let inner = panel(buf, area, "CHECKS", AMBER);
    let Some(r) = &app.scan.report else {
        return;
    };
    let tl = &app.scan.tl;
    let t = app.clock;
    const SPIN: [char; 4] = ['|', '/', '-', '\\'];
    for (i, c) in r.checks.iter().enumerate() {
        let start = tl.s_checks() + tl.check_gap * i as f64;
        let y = inner.y as i32 + i as i32;
        let title = short(c.id);
        let w = inner.width as usize;
        let (icon, status, col) = if t < start {
            ("[ ]".to_string(), String::new(), DARK)
        } else if t < start + tl.check_gap {
            (
                format!("[{}]", SPIN[((t / 60.0) as usize) % 4]),
                "scanning".to_string(),
                WHITE,
            )
        } else {
            match c.status {
                "ran" if c.found > 0 => {
                    let blink = blink_on(t, 300.0);
                    (
                        "[!]".to_string(),
                        format!("{} HIT", c.found),
                        if blink { RED } else { Color::Rgb(180, 40, 40) },
                    )
                }
                "ran" => ("[✓]".to_string(), "clear".to_string(), GREEN),
                "not_applicable" => ("[-]".to_string(), "n/a".to_string(), DIM),
                _ => ("[-]".to_string(), "off".to_string(), DIM),
            }
        };
        let dots = w.saturating_sub(4 + title.chars().count() + status.chars().count() + 2);
        let line = format!(
            "{icon} {title} {}{}",
            "·".repeat(dots),
            if status.is_empty() {
                String::new()
            } else {
                format!(" {status}")
            }
        );
        put(
            buf,
            inner,
            inner.x as i32,
            y,
            &line,
            if t < start { fg(DARK) } else { bold(col) },
        );
    }
}

fn draw_brain(buf: &mut Buffer, area: Rect, app: &App) {
    let inner = panel(
        buf,
        area,
        "NEURAL CORE · 64 neurons",
        Color::Rgb(255, 90, 220),
    );
    let tl = &app.scan.tl;
    let t = app.clock;
    let x0 = inner.x as i32 + 1;
    let y0 = inner.y as i32;
    if app.scan.brains.is_empty() {
        put(buf, inner, x0, y0, "no values for the brain", fg(DIM));
        put(
            buf,
            inner,
            x0,
            y0 + 1,
            &format!("{} skipped by exact rules", app.scan.skipped),
            fg(DIM),
        );
        return;
    }
    let (bi, since) = if t < tl.s_brain() {
        put(buf, inner, x0, y0, "standing by…", fg(DIM));
        put(
            buf,
            inner,
            x0,
            y0 + 1,
            &format!("{} values queued", app.scan.brains.len()),
            fg(DARK),
        );
        return;
    } else if t < tl.s_report() {
        let i = (((t - tl.s_brain()) / tl.brain_gap) as usize).min(app.scan.brains.len() - 1);
        (i, (t - tl.s_brain()) - i as f64 * tl.brain_gap)
    } else {
        (app.brain_sel.min(app.scan.brains.len() - 1), 1e9)
    };
    let b = &app.scan.brains[bi];
    let revealed = (since / 22.0) as usize;
    let shown: String = b
        .preview
        .chars()
        .enumerate()
        .map(|(i, c)| {
            if i < revealed {
                c
            } else {
                glyph(i as u64 * 17 + (t / 50.0) as u64)
            }
        })
        .collect();
    put(buf, inner, x0, y0, &b.key, bold(WHITE));
    put(
        buf,
        inner,
        x0,
        y0 + 1,
        &format!("= {shown} ({})", b.length),
        fg(GREEN),
    );
    let maxv = b.trace.votes.iter().fold(1e-6f32, |m, v| m.max(v.abs())) as f64;
    for (i, (&n, &v)) in b.trace.neurons.iter().zip(&b.trace.votes).enumerate() {
        let (cx, cy) = (x0 + (i as i32 % 8) * 3, y0 + 3 + (i as i32 / 8));
        if since < i as f64 * 7.0 {
            continue;
        }
        if n > 0.0 {
            let pulse = 0.75 + 0.25 * ((t / 170.0) + i as f64 * 0.6).sin();
            let k = (0.35 + 0.65 * (v.abs() as f64 / maxv)) * pulse;
            let c = if v >= 0.0 {
                rgb((255, 70, 70), k)
            } else {
                rgb((0, 255, 140), k)
            };
            put(buf, inner, cx, cy, "●", fg(c));
        } else {
            put(buf, inner, cx, cy, "·", fg(DARK));
        }
    }
    let score = b.trace.score as f64;
    let reveal = (since / 500.0).clamp(0.0, 1.0);
    let w = (inner.width as usize).saturating_sub(12).clamp(10, 24);
    let filled = (score * reveal * w as f64) as usize;
    let mut bar: Vec<char> = (0..w).map(|i| if i < filled { '█' } else { '░' }).collect();
    for th in [confirm_threshold() as f64, sure_threshold() as f64] {
        let p = ((th * w as f64) as usize).min(w - 1);
        if p >= filled {
            bar[p] = '┃';
        }
    }
    let bar: String = bar.into_iter().collect();
    let col = if b.flagged { RED } else { GREEN };
    let ys = y0 + 12;
    put(
        buf,
        inner,
        x0,
        ys,
        &format!("[{bar}] {:>3.0}%", score * reveal * 100.0),
        bold(col),
    );
    let verdict = if since < 500.0 {
        "…".to_string()
    } else if b.flagged {
        "▲ ALARM".to_string()
    } else {
        "■ quiet".to_string()
    };
    put(buf, inner, x0, ys + 1, &verdict, bold(col));
    put(
        buf,
        inner,
        x0 + 10,
        ys + 1,
        &format!("old rule: {}", if b.old { "alarm" } else { "quiet" }),
        fg(DIM),
    );
    put(
        buf,
        inner,
        x0,
        ys + 3,
        &format!("{} other values skipped by exact rules", app.scan.skipped),
        fg(DARK),
    );
    put(
        buf,
        inner,
        x0,
        ys + 2,
        &format!(
            "net {:+.1}  trees {:+.1}  avg {:+.1}",
            b.trace.z,
            b.trace.forest_z,
            (b.trace.z + b.trace.forest_z) / 2.0
        ),
        fg(DIM),
    );
}

fn draw_log(buf: &mut Buffer, area: Rect, app: &App) {
    let inner = panel(buf, area, "EVENT LOG", GREEN);
    let t = app.clock;
    let visible: Vec<&(f64, String, Color)> = app.scan.log.iter().filter(|e| e.0 <= t).collect();
    let h = inner.height as usize;
    let start = visible.len().saturating_sub(h);
    let last = visible.len().saturating_sub(1);
    for (i, e) in visible.iter().enumerate().skip(start) {
        let row = i - start;
        let stamp = format!(
            "[{:02}:{:05.2}]",
            (e.0 / 60000.0) as u32,
            (e.0 % 60000.0) / 1000.0
        );
        let mut text = e.1.clone();
        if i == last {
            let chars = ((t - e.0) / 12.0) as usize;
            text = text.chars().take(chars).collect();
            if blink_on(t, 300.0) {
                text.push('█');
            }
        }
        let y = inner.y as i32 + row as i32;
        put(buf, inner, inner.x as i32, y, &stamp, fg(DIM));
        put(buf, inner, inner.x as i32 + 11, y, &text, fg(e.2));
    }
}

fn draw_footer(buf: &mut Buffer, area: Rect, app: &App) {
    let keys =
        " q quit · space pause · ←/→ file · r replay · s skip · +/- speed · [ ] value · ↑↓ scroll";
    put(buf, area, area.x as i32, area.y as i32, keys, fg(DIM));
    let right = format!(
        "{} {}/{} x{} ",
        if app.paused { "PAUSED" } else { "LIVE" },
        app.idx + 1,
        app.sources.len(),
        app.speed
    );
    put(
        buf,
        area,
        area.x as i32 + area.width as i32 - right.chars().count() as i32,
        area.y as i32,
        &right,
        bold(if app.paused { AMBER } else { GREEN }),
    );
}

fn draw_intro(buf: &mut Buffer, area: Rect, app: &App) {
    let t = app.clock;
    rain(buf, area, t, 0.8);
    let p = progress(t, 0.0, app.scan.tl.intro * 0.8);
    let title = "P I P E C H E C K E R";
    let w = title.chars().count() as i32;
    let x = area.x as i32 + (area.width as i32 - w) / 2;
    let y = area.y as i32 + area.height as i32 / 2 - 1;
    let shown: String = title
        .chars()
        .enumerate()
        .map(|(i, c)| {
            if c == ' ' || (i as f64 / w as f64) < p {
                c
            } else {
                glyph(i as u64 * 7 + (t / 40.0) as u64)
            }
        })
        .collect();
    let pad = " ".repeat((w + 6) as usize);
    for dy in -1..=3 {
        put(
            buf,
            area,
            x - 3,
            y + dy,
            &pad,
            Style::default().bg(Color::Black),
        );
    }
    put(buf, area, x, y, &shown, bold(GREEN).bg(Color::Black));
    put(
        buf,
        area,
        x - 2,
        y + 2,
        &format!("loading neural core {:>3.0}%", p * 100.0),
        fg(DIM).bg(Color::Black),
    );
}

pub fn ui(f: &mut Frame, app: &App) {
    let area = f.size();
    let buf = f.buffer_mut();
    for y in area.y..area.y + area.height {
        for x in area.x..area.x + area.width {
            buf.get_mut(x, y)
                .set_char(' ')
                .set_style(Style::default().bg(Color::Black));
        }
    }
    if area.width < MIN_W || area.height < MIN_H {
        put(
            buf,
            area,
            area.x as i32 + 1,
            area.y as i32 + 1,
            &format!(
                "terminal too small: need {MIN_W}x{MIN_H}, have {}x{}",
                area.width, area.height
            ),
            bold(AMBER),
        );
        return;
    }
    if app.clock < app.scan.tl.intro {
        draw_intro(buf, area, app);
        return;
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Min(10),
            Constraint::Length(1),
        ])
        .split(area);
    draw_header(buf, rows[0], app);
    draw_footer(buf, rows[2], app);
    if let Some(e) = &app.scan.error {
        let inner = panel(buf, rows[1], "ERROR", RED);
        put(
            buf,
            inner,
            inner.x as i32 + 1,
            inner.y as i32 + 1,
            "UNREADABLE PIPELINE",
            bold(RED),
        );
        let msg: String = e.chars().take(inner.width as usize - 4).collect();
        put(
            buf,
            inner,
            inner.x as i32 + 1,
            inner.y as i32 + 3,
            &msg,
            fg(AMBER),
        );
        return;
    }
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(42), Constraint::Percentage(58)])
        .split(rows[1]);
    let left = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(8), Constraint::Length(10)])
        .split(cols[0]);
    let right = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(10), Constraint::Min(10)])
        .split(cols[1]);
    let low = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(right[1]);
    draw_source(buf, left[0], app);
    draw_log(buf, left[1], app);
    draw_graph(buf, right[0], app);
    draw_checks(buf, low[0], app);
    draw_brain(buf, low[1], app);
}

// ---------------------------------------------------------------------------------------------------------------------
// terminal loop

fn run_loop<B: Backend>(terminal: &mut Terminal<B>, app: &mut App) -> io::Result<()> {
    let mut last = Instant::now();
    loop {
        terminal.draw(|f| ui(f, app))?;
        if event::poll(Duration::from_millis(33))? {
            if let Event::Key(k) = event::read()? {
                if k.kind == KeyEventKind::Press {
                    if app.intro && app.clock < app.scan.tl.intro {
                        app.clock = app.scan.tl.intro;
                    }
                    if !app.key(k.code) {
                        return Ok(());
                    }
                }
            }
        }
        let now = Instant::now();
        app.tick(now.duration_since(last).as_secs_f64() * 1000.0);
        last = now;
    }
}

/// Run the animated terminal dashboard on `file`, or on the workflows found in the current folder.
pub fn run(file: Option<&str>) -> io::Result<()> {
    if !io::stdout().is_terminal() {
        eprintln!("pipechecker hack needs an interactive terminal");
        return Ok(());
    }
    let mut app = App::new(file);
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout))?;
    let result = run_loop(&mut terminal, &mut app);
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;

    fn frame(app: &App, w: u16, h: u16) -> String {
        let mut term = Terminal::new(TestBackend::new(w, h)).unwrap();
        term.draw(|f| ui(f, app)).unwrap();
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

    fn app_on(name: &str) -> App {
        let mut a = App::new(None);
        let i = a
            .sources
            .iter()
            .position(|(n, _)| n == name)
            .expect("demo present");
        a.load(i, false);
        a
    }

    #[test]
    fn every_stage_of_the_animation_renders_without_panicking() {
        for demo in ["demo:risky", "demo:tangled", "demo:gitlab", "demo:healthy"] {
            let mut a = app_on(demo);
            let end = a.scan.tl.end();
            let mut t = 0.0;
            while t <= end + 2000.0 {
                a.clock = t;
                assert!(!frame(&a, 120, 38).is_empty());
                t += 97.0;
            }
        }
    }

    #[test]
    fn finished_scan_shows_the_findings_and_the_brain() {
        let mut a = app_on("demo:risky");
        a.clock = a.scan.tl.end() + 1000.0;
        let s = frame(&a, 120, 38);
        assert!(s.contains("PIPECHECKER"), "{s}");
        assert!(s.contains("JOB GRAPH") && s.contains("CHECKS") && s.contains("NEURAL CORE"));
        assert!(s.contains("deploy"), "job box missing");
        assert!(s.contains("HIT"), "no hits shown");
        assert!(s.contains("WARN"), "verdict missing");
    }

    #[test]
    fn a_dependency_loop_is_drawn_in_red() {
        let mut a = app_on("demo:tangled");
        a.clock = a.scan.tl.end() + 500.0;
        let mut term = Terminal::new(TestBackend::new(120, 38)).unwrap();
        term.draw(|f| ui(f, &a)).unwrap();
        let buf = term.backend().buffer();
        let red_arrow = (0..buf.area.height).any(|y| {
            (0..buf.area.width).any(|x| {
                let c = buf.get(x, y);
                (c.symbol() == "▶" || c.symbol() == "◀") && c.fg == RED
            })
        });
        assert!(red_arrow, "no red loop edge");
    }

    #[test]
    fn opposite_orders_in_two_circleci_workflows_are_not_drawn_as_a_loop() {
        let looped = |workflows: &str| {
            let yaml = format!(
                "version: 2.1\njobs:\n  a:\n    steps: [checkout]\n  b:\n    steps: [checkout]\nworkflows:\n{workflows}"
            );
            let report = build_scan("config.yml", &yaml, false).report.unwrap();
            assert_eq!(report.jobs.iter().map(|j| j.needs.len()).sum::<usize>(), 2);
            layers(&report).1
        };
        let two = "  one:\n    jobs: [a, {b: {requires: [a]}}]\n  two:\n    jobs: [b, {a: {requires: [b]}}]\n";
        assert_eq!(looped(two), [false, false]);
        let one = "  one:\n    jobs: [{a: {requires: [b]}}, {b: {requires: [a]}}]\n";
        assert_eq!(looped(one), [true, true]);
    }

    #[test]
    fn small_terminals_get_a_message_not_a_crash() {
        let a = app_on("demo:risky");
        assert!(frame(&a, 60, 12).contains("too small"));
    }

    #[test]
    fn keys_navigate_pause_and_quit() {
        let mut a = app_on("demo:risky");
        let n = a.sources.len();
        let i = a.idx;
        assert!(a.key(KeyCode::Right));
        assert_eq!(a.idx, (i + 1) % n);
        assert!(a.key(KeyCode::Left));
        assert_eq!(a.idx, i);
        a.key(KeyCode::Char(' '));
        let c = a.clock;
        a.tick(500.0);
        assert_eq!(a.clock, c, "paused clock must not move");
        a.key(KeyCode::Char('+'));
        assert_eq!(a.speed, 2.0);
        a.key(KeyCode::Char('s'));
        assert_eq!(a.clock, a.scan.tl.end());
        assert!(!a.key(KeyCode::Char('q')));
    }

    #[test]
    fn unreadable_yaml_shows_an_error_panel() {
        let mut a = app_on("demo:risky");
        a.scan = build_scan("bad.yml", "{{{ not yaml", false);
        a.clock = 5000.0;
        assert!(frame(&a, 120, 38).contains("UNREADABLE"));
    }
}
