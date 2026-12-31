//! `pipechecker gui`: a small local web server that serves the dashboard and runs the real auditors on any workflow.
//!
//! Standard library only, no new dependencies. Safety rules, each covered by a test:
//! - listens on `127.0.0.1` only;
//! - rejects requests whose `Host` is not this server (blocks DNS rebinding) and cross-origin POSTs, and sends no
//!   CORS headers;
//! - `/api/file` serves only workflow files found under the chosen folder, after resolving `..` and symlinks;
//! - request bodies are capped at 1 MB and every response closes the connection;
//! - submitted YAML and values are never written to the terminal.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::gui_report::build_report_at;
use crate::{AuditOptions, Config};

const PAGE: &str = include_str!("gui/index.html");
const SAMPLES: &str = include_str!("gui/samples.json");
const MAX_HEADER: usize = 16 * 1024;
const MAX_BODY: usize = 1024 * 1024;
/// Characters `/api/student` reads.
const MAX_STUDENT_TEXT: usize = 4000;

pub struct Server {
    listener: TcpListener,
    base: PathBuf,
    library: Option<PathBuf>,
    feedback: Option<PathBuf>,
}

struct Cfg {
    base: std::sync::RwLock<PathBuf>,
    library: Option<PathBuf>,
    /// Where the person's real/not-secret verdicts are kept (`None` when there is no home folder).
    feedback: Option<PathBuf>,
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl Response {
    fn json(status: u16, value: &serde_json::Value) -> Self {
        Response {
            status,
            content_type: "application/json",
            body: value.to_string().into_bytes(),
        }
    }

    fn error(status: u16, message: &str) -> Self {
        Self::json(status, &serde_json::json!({ "error": message }))
    }
}

impl Server {
    /// Bind to `127.0.0.1:port` (0 picks a free port).
    pub fn bind(port: u16, base: PathBuf) -> std::io::Result<Server> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        Ok(Server {
            listener,
            base,
            library: None,
            feedback: crate::gui_ops::feedback_path(),
        })
    }

    /// Keep feedback labels in this file instead of `~/.pipechecker/feedback.jsonl` (tests use a temporary one).
    pub fn with_feedback(mut self, feedback: Option<PathBuf>) -> Server {
        self.feedback = feedback;
        self
    }

    /// Serve a folder made by `ml/dashboard/make_library.py` (INDEX.json plus workflows/) as a clickable library.
    pub fn with_library(mut self, library: Option<PathBuf>) -> Server {
        self.library = library;
        self
    }

    pub fn addr(&self) -> SocketAddr {
        self.listener
            .local_addr()
            .expect("bound listener has an address")
    }

    /// Serve requests until the process ends.
    pub fn run(self) {
        let port = self.addr().port();
        let cfg = std::sync::Arc::new(Cfg {
            base: std::sync::RwLock::new(self.base),
            library: self.library,
            feedback: self.feedback,
        });
        for stream in self.listener.incoming().flatten() {
            let cfg = cfg.clone();
            std::thread::spawn(move || {
                let _ = handle(stream, &cfg, port);
            });
        }
    }
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let hi = (b[i + 1] as char).to_digit(16);
            let lo = (b[i + 2] as char).to_digit(16);
            if let (Some(hi), Some(lo)) = (hi, lo) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn read_request(stream: &mut TcpStream) -> Result<Request, Response> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break p;
        }
        if buf.len() > MAX_HEADER {
            return Err(Response::error(431, "request headers too large"));
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return Err(Response::error(400, "incomplete request")),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let headers: HashMap<String, String> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let (path, query_text) = target.split_once('?').unwrap_or((target.as_str(), ""));
    let query = query_text
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (percent_decode(k), percent_decode(v)))
        .collect();

    let mut body = buf[header_end + 4..].to_vec();
    if method == "POST" {
        let len: usize = match headers.get("content-length").and_then(|v| v.parse().ok()) {
            Some(n) => n,
            None => return Err(Response::error(411, "Content-Length is required")),
        };
        if len > MAX_BODY {
            return Err(Response::error(413, "request body too large (limit 1 MB)"));
        }
        while body.len() < len {
            match stream.read(&mut chunk) {
                Ok(0) | Err(_) => return Err(Response::error(400, "incomplete body")),
                Ok(n) => body.extend_from_slice(&chunk[..n]),
            }
        }
        body.truncate(len);
    }
    Ok(Request {
        method,
        path: path.to_string(),
        query,
        headers,
        body,
    })
}

fn same_origin_host(host: &str, port: u16) -> bool {
    host.eq_ignore_ascii_case(&format!("127.0.0.1:{port}"))
        || host.eq_ignore_ascii_case(&format!("localhost:{port}"))
}

fn options(config: &Config, overrides: Option<&serde_json::Value>) -> AuditOptions {
    let flag = |k: &str| {
        overrides
            .and_then(|o| o.get(k))
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    };
    let mut rules = config.rules;
    if flag("no_permissions") {
        rules.permissions_check = false;
    }
    if flag("no_schema") {
        rules.schema_validation = false;
    }
    AuditOptions {
        check_docker_images: !flag("no_pinning"),
        strict_mode: flag("strict"),
        rules: Some(rules),
    }
}

fn json_body(body: &[u8]) -> Option<serde_json::Value> {
    serde_json::from_slice(body).ok()
}

fn route(req: &Request, cfg: &Cfg, port: u16) -> Response {
    let base_buf = cfg.base.read().map(|b| b.clone()).unwrap_or_default();
    let base = base_buf.as_path();
    let host_ok = req
        .headers
        .get("host")
        .is_some_and(|h| same_origin_host(h, port));
    if !host_ok {
        return Response::error(403, "unexpected Host header");
    }
    if req.method == "POST" {
        if let Some(origin) = req.headers.get("origin") {
            let allowed = origin.eq_ignore_ascii_case(&format!("http://127.0.0.1:{port}"))
                || origin.eq_ignore_ascii_case(&format!("http://localhost:{port}"));
            if !allowed {
                return Response::error(403, "cross-origin requests are not allowed");
            }
        }
        let json = req
            .headers
            .get("content-type")
            .is_some_and(|c| c.to_ascii_lowercase().starts_with("application/json"));
        if !json {
            return Response::error(415, "send application/json");
        }
    }
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => Response {
            status: 200,
            content_type: "text/html; charset=utf-8",
            body: PAGE.as_bytes().to_vec(),
        },
        ("GET", "/api/health") => Response::json(
            200,
            &serde_json::json!({ "ok": true, "version": env!("CARGO_PKG_VERSION") }),
        ),
        ("GET", "/api/samples") => Response {
            status: 200,
            content_type: "application/json",
            body: SAMPLES.as_bytes().to_vec(),
        },
        ("GET", "/api/library") => match cfg
            .library
            .as_ref()
            .and_then(|l| std::fs::read(l.join("INDEX.json")).ok())
        {
            Some(body) => Response {
                status: 200,
                content_type: "application/json",
                body,
            },
            None => Response::error(404, "no library"),
        },
        ("GET", "/api/lib") => {
            let (Some(lib), Some(name)) = (cfg.library.as_ref(), req.query.get("name")) else {
                return Response::error(404, "no such file");
            };
            if name.contains('/') || name.contains('\\') || name.contains("..") {
                return Response::error(404, "no such file");
            }
            let listed = std::fs::read(lib.join("INDEX.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                .and_then(|v| {
                    v.get("files")?
                        .as_array()?
                        .iter()
                        .any(|f| f.get("file").and_then(|x| x.as_str()) == Some(name.as_str()))
                        .then_some(())
                });
            if listed.is_none() {
                return Response::error(404, "no such file");
            }
            match std::fs::read_to_string(lib.join("workflows").join(name)) {
                Ok(content) => Response::json(
                    200,
                    &serde_json::json!({ "name": name, "content": content }),
                ),
                Err(_) => Response::error(404, "no such file"),
            }
        }
        ("GET", "/api/project") => {
            let after = req.query.get("after").map(String::as_str);
            Response::json(200, &crate::gui_ops::project_page(base, after))
        }
        ("POST", "/api/open") => {
            let Some(path) = json_body(&req.body)
                .and_then(|v| v.get("path").and_then(|p| p.as_str()).map(str::to_string))
            else {
                return Response::error(400, "missing \"path\"");
            };
            let expanded = match path.strip_prefix("~/") {
                Some(rest) => std::env::var("HOME")
                    .map(|h| PathBuf::from(h).join(rest))
                    .unwrap_or_else(|_| PathBuf::from(&path)),
                None => PathBuf::from(path.trim()),
            };
            let set_base = |dir: &Path| {
                if let Ok(mut b) = cfg.base.write() {
                    *b = dir.to_path_buf();
                }
            };
            match expanded.canonicalize() {
                // a folder: look for every YAML file under it
                Ok(p) if p.is_dir() => {
                    set_base(&p);
                    Response::json(200, &crate::gui_ops::project(&p))
                }
                // one YAML file: open its folder and tell the page which file to select
                Ok(p) if p.is_file() && crate::gui_ops::is_yaml_name(&p.to_string_lossy()) => {
                    let Some(dir) = p.parent() else {
                        return Response::error(404, "that file has no folder");
                    };
                    set_base(dir);
                    let mut project = crate::gui_ops::project(dir);
                    project["select"] =
                        serde_json::json!(p.file_name().map(|n| n.to_string_lossy().into_owned()));
                    Response::json(200, &project)
                }
                Ok(_) => Response::error(422, "choose a folder or a .yml / .yaml file"),
                Err(_) => Response::error(404, "that path does not exist"),
            }
        }
        ("GET", "/api/browse") => {
            match crate::gui_ops::browse(req.query.get("path").map(String::as_str)) {
                Ok(v) => Response::json(200, &v),
                Err(e) => Response::error(404, &e),
            }
        }
        ("POST", "/api/pick") => {
            let kind = json_body(&req.body)
                .and_then(|v| v.get("kind").and_then(|k| k.as_str()).map(str::to_string))
                .unwrap_or_else(|| "folder".to_string());
            match crate::gui_ops::native_pick(&kind) {
                Ok(Some(path)) => Response::json(200, &serde_json::json!({ "path": path })),
                Ok(None) => Response::json(200, &serde_json::json!({ "cancelled": true })),
                Err(e) => Response::error(501, &e),
            }
        }
        ("POST", "/api/run") => {
            let Some(args) = json_body(&req.body).and_then(|v| {
                v.get("args")?
                    .as_array()?
                    .iter()
                    .map(|a| a.as_str().map(str::to_string))
                    .collect::<Option<Vec<String>>>()
            }) else {
                return Response::error(400, "\"args\" must be a list of strings");
            };
            match crate::gui_ops::run_cli(base, &args) {
                Ok(v) => Response::json(200, &v),
                Err(e) => Response::error(422, &e),
            }
        }
        ("POST", "/api/config") => match json_body(&req.body) {
            Some(v) => match crate::gui_ops::save_config(base, &v) {
                Ok(r) => Response::json(200, &r),
                Err(e) => Response::error(422, &e),
            },
            None => Response::error(400, "body must be JSON"),
        },
        ("POST", "/api/save") => {
            let Some(v) = json_body(&req.body) else {
                return Response::error(400, "body must be JSON");
            };
            let (Some(path), Some(content)) = (
                v.get("path").and_then(|x| x.as_str()),
                v.get("content").and_then(|x| x.as_str()),
            ) else {
                return Response::error(400, "need \"path\" and \"content\"");
            };
            let read_at = match v.get("mtime") {
                None | Some(serde_json::Value::Null) => None,
                Some(t) => match t.as_u64() {
                    Some(t) => Some(t),
                    None => {
                        return Response::error(
                            400,
                            "\"mtime\" must be the number the file list gave",
                        )
                    }
                },
            };
            match crate::gui_ops::save_file_read_at(base, path, content, read_at) {
                Ok(r) => Response::json(200, &r),
                Err(e) => Response::error(422, &e),
            }
        }
        ("POST", "/api/label") => {
            let Some(feedback) = cfg.feedback.as_ref() else {
                return Response::error(501, "there is no home folder to keep feedback in");
            };
            let Some(v) = json_body(&req.body) else {
                return Response::error(400, "body must be JSON");
            };
            match crate::gui_ops::save_label(feedback, base, &v) {
                Ok(r) => Response::json(200, &r),
                Err(e) => Response::error(422, &e),
            }
        }
        ("GET", "/api/labels") => match cfg.feedback.as_ref() {
            Some(feedback) => Response::json(200, &crate::gui_ops::read_labels(feedback)),
            None => Response::json(
                200,
                &serde_json::json!({ "labelled": 0, "secret": 0, "not_secret": 0, "items": [] }),
            ),
        },
        ("GET", "/api/proof") => Response::json(200, &crate::gui_proof::proof()),
        ("GET", "/api/distill") => Response::json(200, &crate::gui_proof::distill()),
        ("POST", "/api/brain") => {
            let Ok(v) = serde_json::from_slice::<serde_json::Value>(&req.body) else {
                return Response::error(400, "body must be JSON");
            };
            let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let key = text("key");
            if key.is_empty() || key.len() > 200 {
                return Response::error(400, "missing or too long \"key\"");
            }
            Response::json(
                200,
                &crate::gui_proof::brain(&key, &text("value"), &text("place")),
            )
        }
        ("POST", "/api/why") => {
            let Some(log) = serde_json::from_slice::<serde_json::Value>(&req.body)
                .ok()
                .and_then(|v| v.get("log")?.as_str().map(str::to_string))
            else {
                return Response::error(400, "\"log\" must be the text of a build log");
            };
            match serde_json::to_value(crate::why::explain(&log)) {
                Ok(v) => Response::json(200, &v),
                Err(e) => Response::error(500, &e.to_string()),
            }
        }
        // The experiment's small model on typed text; `why` never uses it. The text is neither stored nor logged.
        ("POST", "/api/student") => {
            let Some(text) =
                json_body(&req.body).and_then(|v| v.get("text")?.as_str().map(str::to_string))
            else {
                return Response::error(400, "\"text\" must be a string");
            };
            if text.chars().count() > MAX_STUDENT_TEXT {
                return Response::error(400, "\"text\" is longer than 4,000 characters");
            }
            let answer = crate::why::student::predict(&text);
            Response::json(
                200,
                &serde_json::json!({
                    "kinds": crate::why::student::kinds(),
                    "probabilities": answer.as_ref().map(|a| a.probabilities),
                    "hidden": answer.as_ref().map(|a| &a.hidden),
                    "features": answer.as_ref().map_or(&[][..], |a| &a.features),
                }),
            )
        }
        ("POST", "/api/lab") => {
            let Ok(v) = serde_json::from_slice::<serde_json::Value>(&req.body) else {
                return Response::error(400, "body must be JSON");
            };
            let text = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let (key, value) = (text("key"), text("value"));
            if key.is_empty() || key.len() > 200 {
                return Response::error(400, "missing or too long \"key\"");
            }
            Response::json(200, &crate::gui_proof::lab(&key, &value, &text("place")))
        }
        ("GET", "/api/files") => {
            let root = base.canonicalize().unwrap_or_else(|_| base.to_path_buf());
            let files: Vec<_> = crate::gui_ops::yaml_files(base)
                .iter()
                .map(|p| crate::gui_ops::rel(base, p))
                .collect();
            Response::json(
                200,
                &serde_json::json!({ "base": root.to_string_lossy(), "files": files }),
            )
        }
        ("GET", "/api/file") => {
            let Some(rel) = req.query.get("path") else {
                return Response::error(400, "missing path");
            };
            let text = crate::gui_ops::listed_file(base, rel)
                .ok()
                .and_then(|p| std::fs::read_to_string(p).ok());
            match text {
                Some(content) => {
                    Response::json(200, &serde_json::json!({ "path": rel, "content": content }))
                }
                None => Response::error(404, "no such file"),
            }
        }
        ("POST", "/api/audit") => {
            let parsed: Result<serde_json::Value, _> = serde_json::from_slice(&req.body);
            let Ok(v) = parsed else {
                return Response::error(400, "body must be JSON");
            };
            let Some(content) = v.get("content").and_then(|c| c.as_str()) else {
                return Response::error(400, "missing \"content\"");
            };
            let name = v
                .get("name")
                .and_then(|n| n.as_str())
                .unwrap_or("pasted.yml");
            // a file of the project finds its local includes from its own place, pasted text from the chosen folder
            let source = match v.get("path").and_then(|p| p.as_str()) {
                Some(path) => match crate::gui_ops::listed_file(base, path) {
                    Ok(file) => file,
                    Err(_) => return Response::error(404, "no such file"),
                },
                None => base.join("pasted.yml"),
            };
            // settings with a mistake: the check still runs, on the defaults, and the answer says so
            let (config, config_error) = match crate::gui_ops::folder_settings(base).1 {
                Ok(config) => (config, None),
                Err(e) => (Config::default(), Some(e)),
            };
            let options = options(&config, v.get("options"));
            match build_report_at(content, name, &source, options, &config) {
                Ok(report) => match serde_json::to_value(&report) {
                    Ok(mut value) => {
                        value["config_error"] = serde_json::json!(config_error);
                        Response::json(200, &value)
                    }
                    Err(e) => Response::error(500, &e.to_string()),
                },
                // a file PipeChecker cannot read is a normal outcome of pasting YAML, not a server fault
                Err(e) => Response::json(
                    422,
                    &serde_json::json!({
                        "error": e.to_string(), "unreadable": true, "config_error": config_error,
                    }),
                ),
            }
        }
        (
            _,
            "/" | "/api/health" | "/api/samples" | "/api/files" | "/api/file" | "/api/audit"
            | "/api/proof" | "/api/lab" | "/api/brain" | "/api/library" | "/api/project"
            | "/api/open" | "/api/run" | "/api/config" | "/api/save" | "/api/lib" | "/api/browse"
            | "/api/pick" | "/api/label" | "/api/labels" | "/api/why" | "/api/distill"
            | "/api/student",
        ) => Response::error(405, "method not allowed"),
        _ => Response::error(404, "not found"),
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        411 => "Length Required",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        422 => "Unprocessable Entity",
        431 => "Request Header Fields Too Large",
        _ => "Error",
    }
}

fn write_response(stream: &mut TcpStream, resp: &Response) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n",
        resp.status,
        reason(resp.status),
        resp.content_type,
        resp.body.len()
    );
    if resp.content_type.starts_with("text/html") {
        head.push_str("Content-Security-Policy: default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; connect-src 'self'; img-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&resp.body)?;
    stream.flush()
}

fn handle(mut stream: TcpStream, cfg: &Cfg, port: u16) -> std::io::Result<()> {
    let resp = match read_request(&mut stream) {
        Ok(req) => route(&req, cfg, port),
        Err(resp) => resp,
    };
    write_response(&mut stream, &resp)
}

/// Open `url` in the default browser; failures are ignored (the address is printed anyway).
pub fn open_browser(url: &str) {
    let result = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else if cfg!(target_os = "windows") {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    let _ = result;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn project(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("pipechecker_gui_{name}_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(".github/workflows")).unwrap();
        fs::write(
            dir.join(".github/workflows/ci.yml"),
            "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n",
        )
        .unwrap();
        dir
    }

    fn start(base: PathBuf) -> u16 {
        let server = Server::bind(0, base).unwrap();
        let port = server.addr().port();
        std::thread::spawn(move || server.run());
        port
    }

    fn raw(port: u16, request: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(request.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    fn get(port: u16, path: &str, host: &str) -> String {
        raw(
            port,
            &format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n"),
        )
    }

    fn post(port: u16, body: &str, extra: &str) -> String {
        raw(
            port,
            &format!(
                "POST /api/audit HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        )
    }

    #[test]
    fn serves_the_page_and_health() {
        let port = start(project("page"));
        let host = format!("127.0.0.1:{port}");
        let page = get(port, "/", &host);
        assert!(page.starts_with("HTTP/1.1 200"), "{page}");
        assert!(page.contains("PipeChecker"));
        assert!(page.contains("Content-Security-Policy"));
        assert!(!page.to_ascii_lowercase().contains("access-control-allow"));
        assert!(get(port, "/api/health", &host).contains("\"ok\":true"));
        assert!(get(port, "/nope", &host).starts_with("HTTP/1.1 404"));
    }

    #[test]
    fn audits_posted_yaml_with_the_real_auditors() {
        let port = start(project("audit"));
        let body = serde_json::json!({
            "content": "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n",
            "name": "x.yml"
        })
        .to_string();
        let reply = post(port, &body, "");
        assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
        assert!(
            reply.contains("\"PC011\""),
            "no timeout should be reported: {reply}"
        );
        assert!(reply.contains("\"provider\":\"GitHub Actions\""));
        let bad = post(port, r#"{"content":"{{{ not yaml"}"#, "");
        assert!(bad.starts_with("HTTP/1.1 422"), "{bad}");
        assert!(post(port, "not json", "").starts_with("HTTP/1.1 400"));
    }

    #[test]
    fn rejects_foreign_hosts_origins_and_content_types() {
        let port = start(project("hosts"));
        assert!(get(port, "/", "evil.example").starts_with("HTTP/1.1 403"));
        assert!(get(port, "/api/files", "127.0.0.1:1").starts_with("HTTP/1.1 403"));
        let cross = post(port, "{}", "Origin: http://evil.example\r\n");
        assert!(cross.starts_with("HTTP/1.1 403"), "{cross}");
        let text = raw(
            port,
            &format!("POST /api/audit HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\n{{}}"),
        );
        assert!(text.starts_with("HTTP/1.1 415"), "{text}");
    }

    #[test]
    fn serves_proof_and_lab() {
        let port = start(project("proof"));
        let host = format!("127.0.0.1:{port}");
        let p = get(port, "/api/proof", &host);
        assert!(p.starts_with("HTTP/1.1 200"), "{p}");
        assert!(p.contains("\"held_out\"") && p.contains("microseconds_per_value"));
        let body = r#"{"key":"API_KEY","value":"${{ secrets.API_KEY }}"}"#;
        let r = raw(
            port,
            &format!("POST /api/lab HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()),
        );
        assert!(
            r.starts_with("HTTP/1.1 200") && r.contains("reference"),
            "{r}"
        );
    }

    #[test]
    fn explains_a_pasted_build_log() {
        let port = start(project("why"));
        let host = format!("127.0.0.1:{port}");
        let post = |body: &str| {
            raw(
                port,
                &format!("POST /api/why HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()),
            )
        };
        let r = post(
            r#"{"log":"npm ERR! code ERESOLVE\nnpm ERR! ERESOLVE unable to resolve dependency tree\n##[error]Process completed with exit code 1.\n"}"#,
        );
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert!(
            r.contains("\"kind\":\"dependency\"") && r.contains("\"hint\""),
            "{r}"
        );
        assert!(post(r#"{"text":"x"}"#).starts_with("HTTP/1.1 400"));
        assert!(get(port, "/api/why", &host).starts_with("HTTP/1.1 405"));
    }

    #[test]
    fn runs_the_small_model_on_typed_text() {
        let port = start(project("student"));
        let host = format!("127.0.0.1:{port}");
        let post = |body: &str| {
            raw(
                port,
                &format!("POST /api/student HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()),
            )
        };
        let text = |t: String| serde_json::json!({ "text": t }).to_string();
        let r = post(r#"{"text":"FAILED tests/x.py - assert 1 == 2"}"#);
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert!(
            r.contains("\"probabilities\":[") && r.contains("\"hidden\":["),
            "{r}"
        );
        assert!(r.contains("\"kinds\":[\"timeout\",\"network\""), "{r}");
        let r = post(r#"{"text":"!"}"#);
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert!(
            r.contains("\"probabilities\":null")
                && r.contains("\"hidden\":null")
                && r.contains("\"features\":[]"),
            "{r}"
        );
        for bad in [r#"{"text":5}"#, r#"{"log":"x"}"#, "not json"] {
            assert!(post(bad).starts_with("HTTP/1.1 400"), "{bad}");
        }
        // the limit counts characters, not bytes
        assert!(post(&text("é".repeat(4000))).starts_with("HTTP/1.1 200"));
        assert!(post(&text("a".repeat(4001))).starts_with("HTTP/1.1 400"));
        assert!(get(port, "/api/student", &host).starts_with("HTTP/1.1 405"));
    }

    #[test]
    fn serves_the_recorded_distillation_run() {
        let port = start(project("distill"));
        let host = format!("127.0.0.1:{port}");
        let r = get(port, "/api/distill", &host);
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert!(r.contains("\"examples\"") && r.contains("\"gates\""), "{r}");
        let wrong = raw(
            port,
            &format!("POST /api/distill HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"),
        );
        assert!(wrong.starts_with("HTTP/1.1 405"), "{wrong}");
    }

    #[test]
    fn library_serves_only_listed_files() {
        let lib = project("lib");
        fs::create_dir_all(lib.join("workflows")).unwrap();
        fs::write(lib.join("workflows/a__b__ci.yml"), "on: push\njobs: {}\n").unwrap();
        fs::write(lib.join("secret.txt"), "top secret").unwrap();
        fs::write(
            lib.join("INDEX.json"),
            r#"{"count":1,"picks":{},"files":[{"file":"a__b__ci.yml"}]}"#,
        )
        .unwrap();
        let server = Server::bind(0, lib.clone())
            .unwrap()
            .with_library(Some(lib));
        let port = server.addr().port();
        std::thread::spawn(move || server.run());
        let host = format!("127.0.0.1:{port}");
        assert!(get(port, "/api/library", &host).contains("a__b__ci.yml"));
        assert!(get(port, "/api/lib?name=a__b__ci.yml", &host).contains("on: push"));
        for bad in [
            "/api/lib?name=../secret.txt",
            "/api/lib?name=secret.txt",
            "/api/lib?name=..%2Fsecret.txt",
            "/api/lib?name=INDEX.json",
            "/api/lib",
        ] {
            let r = get(port, bad, &host);
            assert!(
                !r.contains("top secret") && !r.starts_with("HTTP/1.1 200"),
                "{bad}: {r}"
            );
        }
    }

    #[test]
    fn opens_a_folder_or_a_single_yaml_file_and_browses() {
        let dir = project("open");
        fs::create_dir_all(dir.join("deploy")).unwrap();
        fs::write(
            dir.join("deploy/release.yml"),
            "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - run: echo hi\n",
        )
        .unwrap();
        fs::write(dir.join("notes.txt"), "not yaml").unwrap();
        let port = start(std::env::temp_dir());
        let host = format!("127.0.0.1:{port}");
        let post = |path: &str, body: &str| {
            raw(
                port,
                &format!(
                    "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                ),
            )
        };
        // a folder: every YAML file under it, even outside .github/workflows
        let folder = post(
            "/api/open",
            &serde_json::json!({ "path": dir.to_string_lossy() }).to_string(),
        );
        assert!(folder.starts_with("HTTP/1.1 200"), "{folder}");
        assert!(
            folder.contains("deploy/release.yml") && folder.contains(".github/workflows/ci.yml")
        );
        // the read and list routes serve those files too, not only the standard layout
        let read = get(port, "/api/file?path=deploy%2Frelease.yml", &host);
        assert!(
            read.starts_with("HTTP/1.1 200") && read.contains("runs-on"),
            "{read}"
        );
        let listing = get(port, "/api/files", &host);
        assert!(listing.contains("deploy/release.yml"), "{listing}");
        let outside = get(port, "/api/file?path=notes.txt", &host);
        assert!(!outside.starts_with("HTTP/1.1 200"), "{outside}");
        // one YAML file: its folder opens and the file is selected
        let file = post(
            "/api/open",
            &serde_json::json!({ "path": dir.join("deploy/release.yml").to_string_lossy() })
                .to_string(),
        );
        assert!(file.starts_with("HTTP/1.1 200"), "{file}");
        assert!(file.contains("\"select\":\"release.yml\""), "{file}");
        // not a pipeline file, and not there
        let txt = post(
            "/api/open",
            &serde_json::json!({ "path": dir.join("notes.txt").to_string_lossy() }).to_string(),
        );
        assert!(txt.starts_with("HTTP/1.1 422"), "{txt}");
        let missing = post("/api/open", r#"{"path":"/definitely/not/here"}"#);
        assert!(missing.starts_with("HTTP/1.1 404"), "{missing}");
        // the in-page folder picker
        let list = get(
            port,
            &format!(
                "/api/browse?path={}",
                dir.to_string_lossy()
                    .bytes()
                    .map(|b| if b.is_ascii_alphanumeric() {
                        (b as char).to_string()
                    } else {
                        format!("%{b:02X}")
                    })
                    .collect::<String>()
            ),
            &host,
        );
        assert!(
            list.starts_with("HTTP/1.1 200") && list.contains("\"deploy\""),
            "{list}"
        );
        assert!(!list.contains("notes.txt"));
        assert!(
            get(port, "/api/browse?path=%2Fdefinitely%2Fnot%2Fhere", &host)
                .starts_with("HTTP/1.1 404")
        );
        // a cross-origin page cannot open a system window
        let evil = raw(
            port,
            &format!("POST /api/pick HTTP/1.1\r\nHost: {host}\r\nOrigin: http://evil.example\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"),
        );
        assert!(evil.starts_with("HTTP/1.1 403"), "{evil}");
    }

    #[test]
    fn rejects_oversized_bodies() {
        let port = start(project("big"));
        let reply = raw(
            port,
            &format!("POST /api/audit HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: 2000000\r\n\r\n"),
        );
        assert!(reply.starts_with("HTTP/1.1 413"), "{reply}");
    }

    #[test]
    fn serves_only_discovered_workflow_files() {
        let dir = project("files");
        fs::write(dir.join("secret.txt"), "top secret").unwrap();
        let port = start(dir);
        let host = format!("127.0.0.1:{port}");
        let list = get(port, "/api/files", &host);
        assert!(list.contains("ci.yml"), "{list}");
        let ok = get(port, "/api/file?path=.github/workflows/ci.yml", &host);
        assert!(ok.contains("runs-on"), "{ok}");
        for bad in [
            "/api/file?path=secret.txt",
            "/api/file?path=../secret.txt",
            "/api/file?path=..%2F..%2Fetc%2Fpasswd",
            "/api/file?path=%2Fetc%2Fpasswd",
            "/api/file",
        ] {
            let r = get(port, bad, &host);
            assert!(
                !r.contains("top secret") && !r.contains("root:"),
                "{bad}: {r}"
            );
            assert!(!r.starts_with("HTTP/1.1 200"), "{bad}: {r}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_cannot_escape_the_project() {
        let dir = project("link");
        let outside =
            std::env::temp_dir().join(format!("pipechecker_outside_{}.yml", std::process::id()));
        fs::write(&outside, "on: push\njobs: {}\n# outside").unwrap();
        std::os::unix::fs::symlink(&outside, dir.join(".github/workflows/leak.yml")).unwrap();
        let port = start(dir);
        let host = format!("127.0.0.1:{port}");
        let r = get(port, "/api/file?path=.github/workflows/leak.yml", &host);
        assert!(
            !r.starts_with("HTTP/1.1 200") && !r.contains("# outside"),
            "{r}"
        );
        let list = get(port, "/api/files", &host);
        assert!(!list.contains("leak.yml"), "{list}");
    }

    fn labelled_project(name: &str) -> PathBuf {
        let dir = project(name);
        fs::write(
            dir.join(".github/workflows/ci.yml"),
            "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    env:\n      DEPLOY_PASSWORD: correct-horse-battery-staple\n    steps:\n      - run: echo hi\n",
        )
        .unwrap();
        dir
    }

    fn start_with_feedback(base: PathBuf, feedback: PathBuf) -> u16 {
        let server = Server::bind(0, base).unwrap().with_feedback(Some(feedback));
        let port = server.addr().port();
        std::thread::spawn(move || server.run());
        port
    }

    fn post_json(port: u16, path: &str, body: &str) -> String {
        raw(
            port,
            &format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        )
    }

    fn label_body(label: &str, preview: &str, key: &str) -> String {
        serde_json::json!({
            "path": ".github/workflows/ci.yml", "job": "build", "key": key, "place": "env-job",
            "occurrence": 0, "length": 28, "preview": preview, "label": label
        })
        .to_string()
    }

    #[test]
    fn labels_are_kept_as_features_and_never_as_the_value() {
        let value = "correct-horse-battery-staple";
        let feedback =
            std::env::temp_dir().join(format!("pipechecker_fb_ok_{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&feedback);
        let port = start_with_feedback(labelled_project("label_ok"), feedback.clone());
        let host = format!("127.0.0.1:{port}");
        let preview = crate::gui_report::mask(value);
        let r = post_json(
            port,
            "/api/label",
            &label_body("secret", &preview, "DEPLOY_PASSWORD"),
        );
        assert!(r.starts_with("HTTP/1.1 200"), "{r}");
        assert!(r.contains("\"labelled\":1"), "{r}");
        let stored = fs::read_to_string(&feedback).unwrap();
        assert!(
            !stored.contains(value),
            "the value itself must not be stored"
        );
        assert!(stored.contains("\"sparse\"") && stored.contains("\"feature_version\":1"));
        // changing your mind replaces the verdict instead of adding a second one
        let r = post_json(
            port,
            "/api/label",
            &label_body("not_secret", &preview, "DEPLOY_PASSWORD"),
        );
        assert!(
            r.contains("\"labelled\":1") && r.contains("\"not_secret\":1"),
            "{r}"
        );
        let list = get(port, "/api/labels", &host);
        assert!(
            list.contains("DEPLOY_PASSWORD") && !list.contains("sparse"),
            "{list}"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&feedback).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "the feedback file must be private");
        }
    }

    #[test]
    fn bad_labels_are_refused_and_nothing_is_written() {
        let value = "correct-horse-battery-staple";
        let feedback =
            std::env::temp_dir().join(format!("pipechecker_fb_bad_{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&feedback);
        let port = start_with_feedback(labelled_project("label_bad"), feedback.clone());
        let preview = crate::gui_report::mask(value);
        let refused = |body: String| {
            let r = post_json(port, "/api/label", &body);
            assert!(r.starts_with("HTTP/1.1 422"), "{body}: {r}");
        };
        refused(label_body("maybe", &preview, "DEPLOY_PASSWORD")); // not one of the two verdicts
        refused(label_body(
            "secret",
            "wrong\u{2022}\u{2022}",
            "DEPLOY_PASSWORD",
        )); // the file changed since the check
        refused(label_body("secret", &preview, "NO_SUCH_KEY")); // value no longer in the file
        refused(
            label_body("secret", &preview, "DEPLOY_PASSWORD")
                .replace(".github/workflows/ci.yml", "../outside.yml"),
        ); // outside the project
        assert!(
            post_json(port, "/api/label", "not json").starts_with("HTTP/1.1 400"),
            "bad JSON is a 400"
        );
        // a page on another site must not be able to write into the person's home folder
        let body = label_body("secret", &preview, "DEPLOY_PASSWORD");
        let cross = raw(
            port,
            &format!(
                "POST /api/label HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://evil.example\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(cross.starts_with("HTTP/1.1 403"), "{cross}");
        assert!(
            !feedback.exists(),
            "a refused label must not create the file"
        );
    }

    #[test]
    fn percent_decoding_handles_edges() {
        assert_eq!(percent_decode("a%2Fb+c"), "a/b c");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%zz"), "%zz");
    }
}
