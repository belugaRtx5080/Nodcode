// Browser runner for local web previews.
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::modules::console::{ConsoleState, Level};
use crate::modules::fmt_num::fmt_num;
use crate::modules::theme;
use crate::modules::theme::palette;

/// Maximum number of page events kept while the UI is not draining them.
const MAX_EVENTS: usize = 2_000;

/// One message forwarded from the injected page bridge.
#[derive(Clone, Debug)]
struct RunnerEvent {
    level: Level,
    text: String,
}

/// Local preview server and its injected script bridge.
pub struct Runner {
    server: Option<Arc<Server>>,
    stop_flag: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<RunnerEvent>>>,
    close_requested: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    url: Option<String>,
    child: Option<std::process::Child>,
    main: String,
    /// Last failure reported by the runner, if any.
    pub last_error: Option<String>,
}

impl Default for Runner {
    fn default() -> Self {
        Self {
            server: None,
            stop_flag: Arc::new(AtomicBool::new(false)),
            events: Arc::new(Mutex::new(Vec::new())),
            close_requested: Arc::new(AtomicBool::new(false)),
            thread: None,
            url: None,
            child: None,
            main: String::new(),
            last_error: None,
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Runner {
    /// Bundles, serves and launches a web project.
    pub fn run(
        &mut self,
        _root: &Path,
        main_file: &Path,
        console: &mut ConsoleState,
    ) -> Result<(), String> {
        self.stop();

        let html = match bundle_html(main_file) {
            Ok(html) => html,
            Err(error) => {
                self.last_error = Some(error.clone());
                console.push(Level::Error, error.clone());
                console.open = true;
                return Err(error);
            }
        };
        let document = inject_bridge(&html);

        let session = match start_session(document) {
            Ok(session) => session,
            Err(message) => {
                self.last_error = Some(message.clone());
                console.push(Level::Error, message.clone());
                console.open = true;
                return Err(message);
            }
        };
        let url = session.url.clone();
        let port = session.port;

        self.server = Some(session.server);
        self.stop_flag = session.stop;
        self.events = session.events;
        self.close_requested = session.close_requested;
        self.thread = Some(session.thread);
        self.url = Some(url.clone());
        self.main = main_file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();

        match launch_preview(&url, port) {
            Ok(child) => self.child = child,
            Err(error) => {
                self.last_error = Some(error.clone());
                console.push(Level::Error, error.clone());
                console.open = true;
                self.stop();
                return Err(error);
            }
        }

        self.last_error = None;
        console.push(Level::Info, format!("Preview started: {}", self.main));
        console.open = false;
        Ok(())
    }

    /// Pulls events from the page bridge into the console.
    pub fn drain(&mut self, console: &mut ConsoleState) {
        let mut batch = Vec::new();
        if let Ok(mut queue) = self.events.try_lock() {
            if !queue.is_empty() {
                batch = std::mem::take(&mut *queue);
            }
        }
        for event in batch {
            console.push(event.level, event.text);
        }

        if self.running() && self.close_requested.load(Ordering::Relaxed) {
            self.close_requested.store(false, Ordering::Relaxed);
            self.stop();
            console.push(Level::Info, "Preview closed");
        }
    }

    /// Stops the local server.
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(child) = self.child.take() {
            reap_preview(child);
        }
        self.server = None;
        self.url = None;
        // The worker owns its own Arc<Server> and leaves its recv_timeout loop
        // within one poll window. The handle is detached so the UI never blocks.
        self.thread = None;
        self.main.clear();
    }

    /// True while a preview server is active.
    pub fn running(&self) -> bool {
        self.url.is_some()
            && self.server.is_some()
            && self.thread.is_some()
            && !self.stop_flag.load(Ordering::Relaxed)
    }

    /// Draws the diagnostic console when no preview is running.
    /// The preview window itself hosts the live console and controls.
    pub fn ui(&mut self, ctx: &egui::Context, console: &mut ConsoleState) {
        if self.running() || !console.open {
            return;
        }

        let screen = ctx.screen_rect();
        let width = (screen.width() * 0.7).clamp(320.0, (screen.width() - 360.0).max(320.0));
        let mut clear_clicked = false;
        let mut collapse_clicked = false;
        let title = format!("Console · {}", fmt_num(console.errors));

        egui::Area::new(egui::Id::new("nodcode_console_drawer"))
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(16.0, -16.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                theme::card_frame().show(ui, |ui| {
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(&title)
                                .color(palette::TEXT)
                                .size(13.0)
                                .strong(),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if pill(ui, "×", false).clicked() {
                                    collapse_clicked = true;
                                }
                                if pill(ui, "Clear", false).clicked() {
                                    clear_clicked = true;
                                }
                            },
                        );
                    });
                    ui.add_space(6.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 200.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| console.ui(ui),
                    );
                });
            });

        if clear_clicked {
            console.clear();
        }
        if collapse_clicked {
            console.open = false;
        }
    }
}

/// Draws one compact pill button.
fn pill(ui: &mut egui::Ui, label: &str, accent: bool) -> egui::Response {
    let (fill, color) = if accent {
        (palette::ACCENT_DEEP, palette::ACCENT)
    } else {
        (palette::TILE, palette::TEXT_MUTED)
    };
    ui.add(
        egui::Button::new(egui::RichText::new(label).size(12.0).color(color))
            .fill(fill)
            .corner_radius(egui::CornerRadius::same(palette::RADIUS_PILL))
            .min_size(egui::vec2(0.0, 26.0)),
    )
}

/// A live preview server plus the queue filled by the page bridge.
struct PreviewSession {
    server: Arc<Server>,
    stop: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<RunnerEvent>>>,
    close_requested: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
    url: String,
    port: u16,
}

/// Starts the local server for an already bundled and bridged document.
fn start_session(document: String) -> Result<PreviewSession, String> {
    let server = Server::http("127.0.0.1:0")
        .map_err(|error| format!("Could not start the local preview server: {error}"))?;
    let port = server
        .server_addr()
        .to_ip()
        .map(|address| address.port())
        .ok_or_else(|| "Could not determine the local preview server port.".to_string())?;
    let url = format!("http://127.0.0.1:{port}/");

    let server = Arc::new(server);
    let stop = Arc::new(AtomicBool::new(false));
    let events: Arc<Mutex<Vec<RunnerEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let close_requested = Arc::new(AtomicBool::new(false));
    let thread_server = Arc::clone(&server);
    let thread_stop = Arc::clone(&stop);
    let thread_events = Arc::clone(&events);
    let thread_close = Arc::clone(&close_requested);
    let thread_document = Arc::new(document.into_bytes());
    let thread = std::thread::Builder::new()
        .name("nodcode-preview".to_string())
        .spawn(move || {
            serve(
                thread_server,
                thread_stop,
                thread_events,
                thread_close,
                thread_document,
            )
        })
        .map_err(|error| format!("Could not spawn the preview server thread: {error}"))?;

    Ok(PreviewSession {
        server,
        stop,
        events,
        close_requested,
        thread,
        url,
        port,
    })
}

/// Serves the bundled document and receives bridge events until stopped.
fn serve(
    server: Arc<Server>,
    stop: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<RunnerEvent>>>,
    close_requested: Arc<AtomicBool>,
    document: Arc<Vec<u8>>,
) {
    while !stop.load(Ordering::Relaxed) {
        match server.recv_timeout(Duration::from_millis(200)) {
            Ok(Some(request)) => {
                handle_request(request, &document, &events, &close_requested)
            }
            Ok(None) => {}
            Err(_) => break,
        }
    }
}

/// Handles one HTTP request from the Chromium app window.
fn handle_request(
    mut request: Request,
    document: &Arc<Vec<u8>>,
    events: &Arc<Mutex<Vec<RunnerEvent>>>,
    close_requested: &Arc<AtomicBool>,
) {
    let path = request
        .url()
        .split(['?', '#'])
        .next()
        .unwrap_or("/")
        .to_string();
    let is_get = request.method() == &Method::Get;
    let is_post = request.method() == &Method::Post;

    if is_get && (path == "/" || path == "/index.html") {
        let header = Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
            .expect("static header is valid");
        let response = Response::from_data(document.to_vec())
            .with_status_code(StatusCode(200))
            .with_header(header);
        let _ = request.respond(response);
        return;
    }

    if is_get && path == "/favicon.ico" {
        let _ = request.respond(Response::empty(StatusCode(204)));
        return;
    }

    if is_post && path == "/event" {
        let mut raw = Vec::new();
        {
            let mut reader = request.as_reader().take(256 * 1024);
            let _ = reader.read_to_end(&mut raw);
        }
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&raw) {
            let level = match value.get("level").and_then(|value| value.as_str()) {
                Some("warn") => Level::Warn,
                Some("error") => Level::Error,
                Some("info") => Level::Info,
                _ => Level::Log,
            };
            if let Some(text) = value.get("text").and_then(|value| value.as_str()) {
                if let Ok(mut queue) = events.lock() {
                    if queue.len() >= MAX_EVENTS {
                        queue.remove(0);
                    }
                    queue.push(RunnerEvent {
                        level,
                        text: text.to_string(),
                    });
                }
            }
        }
        let _ = request.respond(Response::empty(StatusCode(204)));
        return;
    }

    if is_post && path == "/control" {
        let mut raw = Vec::new();
        {
            let mut reader = request.as_reader().take(64 * 1024);
            let _ = reader.read_to_end(&mut raw);
        }
        if let Ok(value) = serde_json::from_slice::<serde_json::Value>(&raw) {
            let action = value.get("action").and_then(|value| value.as_str());
            if matches!(action, Some("close") | Some("back")) {
                close_requested.store(true, Ordering::Relaxed);
            }
        }
        let _ = request.respond(Response::empty(StatusCode(204)));
        return;
    }

    let _ = request.respond(
        Response::from_string("Not found").with_status_code(StatusCode(404)),
    );
}

/// Stops a preview browser without blocking the UI thread.
fn reap_preview(mut child: std::process::Child) {
    let _ = child.kill();
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

/// Launches a chromeless app window, falling back to the desktop opener.
/// Returns the child process when the browser runs with an isolated profile,
/// so the back and close controls can shut the preview window down again.
fn launch_preview(url: &str, port: u16) -> Result<Option<std::process::Child>, String> {
    let candidates = [
        "chromium",
        "google-chrome",
        "chromium-browser",
        "brave-browser",
        "microsoft-edge",
    ];
    let profile = std::env::temp_dir().join(format!("nodcode-preview-{port}"));
    let _ = std::fs::create_dir_all(&profile);
    let mut last_error: Option<String> = None;

    for binary in candidates {
        let spawned = std::process::Command::new(binary)
            .arg(format!("--app={url}"))
            .arg("--window-size=1280,860")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg(format!("--user-data-dir={}", profile.display()))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match spawned {
            Ok(child) => return Ok(Some(child)),
            Err(error) => last_error = Some(format!("{binary}: {error}")),
        }
    }

    match open::that(url) {
        Ok(()) => Ok(None),
        Err(error) => Err(format!(
            "Could not open the preview window ({}): {error}",
            last_error.unwrap_or_else(|| "no supported browser was found".to_string())
        )),
    }
}

// ---------------------------------------------------------------------------
// HTML bundling
// ---------------------------------------------------------------------------

/// Inlines every local stylesheet and script into one HTML document.
pub fn bundle_html(html_path: &Path) -> Result<String, String> {
    let html = std::fs::read_to_string(html_path).map_err(|error| {
        format!(
            "Could not read the main HTML file {}: {error}",
            html_path.display()
        )
    })?;
    let parent = html_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let lower = html.to_ascii_lowercase();

    let mut output = String::with_capacity(html.len() + 1024);
    let mut copied = 0usize;
    let mut cursor = 0usize;

    while cursor < html.len() {
        let Some(offset) = html[cursor..].find('<') else {
            break;
        };
        let start = cursor + offset;

        if html[start..].starts_with("<!--") {
            if let Some(end) = html[start + 4..].find("-->") {
                cursor = start + 4 + end + 3;
                continue;
            }
            break;
        }

        let next = html.as_bytes().get(start + 1).copied();
        let looks_like_tag = matches!(next, Some(b'/') | Some(b'!') | Some(b'?'))
            || next.map(|byte| byte.is_ascii_alphabetic()).unwrap_or(false);
        if !looks_like_tag {
            // A bare "<" in text content, not an element boundary.
            cursor = start + 1;
            continue;
        }

        let Some(tag_end) = find_tag_end(&html, start) else {
            break;
        };
        let tag = &html[start..=tag_end];
        let name = tag_name(tag);

        let replacement = match name.as_str() {
            "link" => bundle_link(tag, parent),
            "script" => bundle_script(tag, parent),
            _ => None,
        };
        let replaced = replacement.is_some();

        if let Some(new_tag) = replacement {
            output.push_str(&html[copied..start]);
            output.push_str(&new_tag);
            copied = tag_end + 1;
        }

        if name == "script" || name == "style" {
            // Skip raw text so tags inside scripts or styles are never touched.
            let closing = format!("</{name}");
            if let Some(close_offset) = lower[tag_end + 1..].find(&closing) {
                let close_start = tag_end + 1 + close_offset;
                if let Some(close_end) = find_tag_end(&html, close_start) {
                    if replaced {
                        // The bundled replacement already contains a closing tag.
                        copied = close_end + 1;
                    }
                    cursor = close_end + 1;
                    continue;
                }
            }
        }

        cursor = tag_end + 1;
    }

    output.push_str(&html[copied..]);
    Ok(output)
}

/// Bundles one `<link>` tag when it is a local stylesheet.
fn bundle_link(tag: &str, parent: &Path) -> Option<String> {
    let attributes = parse_attributes(tag);
    let href = stylesheet_href(&attributes)?;
    if is_remote_url(&href) {
        return None;
    }
    let path = local_asset_path(&href, parent);
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    if content.is_empty() {
        Some(String::from("<style></style>"))
    } else {
        Some(format!("<style>\n{content}\n</style>"))
    }
}

/// Bundles one `<script src>` tag when the source is local.
fn bundle_script(tag: &str, parent: &Path) -> Option<String> {
    let attributes = parse_attributes(tag);
    let src = attributes
        .iter()
        .find(|attribute| attribute.name == "src" && !attribute.value.trim().is_empty())?;
    if is_remote_url(&src.value) {
        return None;
    }

    let path = local_asset_path(&src.value, parent);
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    // Keep an inline `</script>` from terminating the generated tag early.
    let content = content.replace("</script", "<\\/script");

    let before = tag[..src.name_start].trim_end();
    let after = tag[src.end..].trim_start();
    let after = after.strip_prefix('/').unwrap_or(after).trim_start();
    let opening = if after.starts_with('>') {
        format!("{before}{after}")
    } else {
        format!("{before} {after}")
    };
    Some(format!("{opening}\n{content}\n</script>"))
}

/// One parsed HTML attribute with the byte span needed to remove it.
struct Attribute {
    name: String,
    value: String,
    name_start: usize,
    end: usize,
}

/// Parses attributes of a single tag (including its angle brackets).
fn parse_attributes(tag: &str) -> Vec<Attribute> {
    let bytes = tag.as_bytes();
    let len = bytes.len();
    let mut index = 1usize;

    while index < len
        && !bytes[index].is_ascii_whitespace()
        && bytes[index] != b'>'
        && bytes[index] != b'/'
    {
        index += 1;
    }

    let mut attributes = Vec::new();
    while index < len {
        while index < len && (bytes[index].is_ascii_whitespace() || bytes[index] == b'/') {
            index += 1;
        }
        if index >= len || bytes[index] == b'>' || bytes[index] == b'<' {
            break;
        }

        let name_start = index;
        while index < len
            && !bytes[index].is_ascii_whitespace()
            && bytes[index] != b'='
            && bytes[index] != b'>'
            && bytes[index] != b'/'
        {
            index += 1;
        }
        let name = tag[name_start..index].to_ascii_lowercase();

        let mut cursor = index;
        while cursor < len && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }

        let mut value = String::new();
        if cursor < len && bytes[cursor] == b'=' {
            cursor += 1;
            while cursor < len && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < len && (bytes[cursor] == b'"' || bytes[cursor] == b'\'') {
                let quote = bytes[cursor];
                cursor += 1;
                let value_start = cursor;
                while cursor < len && bytes[cursor] != quote {
                    cursor += 1;
                }
                value = tag[value_start..cursor].to_string();
                if cursor < len {
                    cursor += 1;
                }
            } else {
                let value_start = cursor;
                while cursor < len
                    && !bytes[cursor].is_ascii_whitespace()
                    && bytes[cursor] != b'>'
                {
                    cursor += 1;
                }
                value = tag[value_start..cursor].to_string();
            }
        }

        attributes.push(Attribute {
            name,
            value,
            name_start,
            end: cursor,
        });
        index = cursor;
    }
    attributes
}

/// Returns the href of a `<link rel="stylesheet">` tag, if present.
fn stylesheet_href(attributes: &[Attribute]) -> Option<String> {
    let rel = attributes
        .iter()
        .find(|attribute| attribute.name == "rel")?;
    if !rel
        .value
        .split_ascii_whitespace()
        .any(|part| part.eq_ignore_ascii_case("stylesheet"))
    {
        return None;
    }
    let href = attributes
        .iter()
        .find(|attribute| attribute.name == "href")?;
    let value = href.value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// True for URLs that must be left untouched.
fn is_remote_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("//")
        || lower.starts_with("data:")
        || lower.starts_with("blob:")
        || lower.starts_with("javascript:")
        || lower.starts_with("mailto:")
        || lower.starts_with('#')
}

/// Resolves one local asset URL against the HTML file's parent folder.
fn local_asset_path(url: &str, parent: &Path) -> PathBuf {
    let without_fragment = url.split(['?', '#']).next().unwrap_or(url);
    parent.join(percent_decode(without_fragment))
}

/// Decodes `%XX` escapes so paths with spaces still resolve.
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                decoded.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(decoded).unwrap_or_else(|_| input.to_string())
}

/// Returns the index of the `>` that closes a tag, ignoring quoted text.
fn find_tag_end(html: &str, start: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut quote = 0u8;
    for (offset, byte) in bytes[start..].iter().enumerate() {
        match *byte {
            b'"' | b'\'' => {
                if quote == 0 {
                    quote = *byte;
                } else if quote == *byte {
                    quote = 0;
                }
            }
            b'>' if quote == 0 => return Some(start + offset),
            _ => {}
        }
    }
    None
}

/// Returns the lowercase name of a tag.
fn tag_name(tag: &str) -> String {
    let bytes = tag.as_bytes();
    let mut index = 1usize;
    if index < bytes.len() && bytes[index] == b'/' {
        index += 1;
    }
    let start = index;
    while index < bytes.len()
        && (bytes[index].is_ascii_alphanumeric()
            || bytes[index] == b'-'
            || bytes[index] == b'_'
            || bytes[index] == b':')
    {
        index += 1;
    }
    tag[start..index].to_ascii_lowercase()
}

// ---------------------------------------------------------------------------
// Page bridge
// ---------------------------------------------------------------------------

/// Inserts the bridge right after `<head>`, or at the start of the document.
fn inject_bridge(html: &str) -> String {
    let script = format!("<script>\n{BRIDGE_JS}\n</script>");
    let lower = html.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut search = 0usize;

    while let Some(offset) = lower[search..].find("<head") {
        let position = search + offset;
        let boundary = bytes.get(position + 5).copied();
        let is_head_tag = matches!(
            boundary,
            Some(b'>') | Some(b'/') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')
        );
        if is_head_tag {
            if let Some(end) = find_tag_end(html, position) {
                let mut output = String::with_capacity(html.len() + script.len());
                output.push_str(&html[..=end]);
                output.push_str(&script);
                output.push_str(&html[end + 1..]);
                return output;
            }
        }
        search = position + 5;
    }

    let insert_at = if lower.starts_with("<!doctype") {
        html.find('>').map(|position| position + 1).unwrap_or(0)
    } else {
        0
    };
    let mut output = String::with_capacity(html.len() + script.len());
    output.push_str(&html[..insert_at]);
    output.push_str(&script);
    output.push_str(&html[insert_at..]);
    output
}

/// In-page bridge: intercepts alerts and forwards console output to `/event`.
const BRIDGE_JS: &str = r##"
(function () {
  "use strict";

  var EVENT_ENDPOINT = "/event";
  var CONTROL_ENDPOINT = "/control";
  var MAX_LINES = 500;

  var view = {
    ready: false,
    open: false,
    errors: 0,
    pending: []
  };

  function post(path, payload) {
    try {
      fetch(path, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload)
      }).catch(function () {});
    } catch (error) {
      /* The preview server may already be gone. */
    }
  }

  function report(level, text) {
    post(EVENT_ENDPOINT, { level: level, text: String(text) });
  }

  function postControl(action) {
    var body = JSON.stringify({ action: action });
    try {
      if (navigator.sendBeacon) {
        var blob = new Blob([body], { type: "application/json" });
        if (navigator.sendBeacon(CONTROL_ENDPOINT, blob)) return;
      }
    } catch (error) {
      /* Fall through to fetch. */
    }
    post(CONTROL_ENDPOINT, { action: action });
  }

  function format(value) {
    if (typeof value === "string") return value;
    if (value instanceof Error) return value.stack || value.message || String(value);
    try {
      var json = JSON.stringify(value);
      return json === undefined ? String(value) : json;
    } catch (error) {
      return String(value);
    }
  }

  function joinArgs(args) {
    var parts = [];
    for (var index = 0; index < args.length; index += 1) {
      parts.push(format(args[index]));
    }
    return parts.join(" ");
  }

  function groupNumber(value) {
    return String(value).replace(/\B(?=(\d{3})+(?!\d))/g, " ");
  }

  function colorFor(level) {
    if (level === "warn") return "#FDD663";
    if (level === "error") return "#F28B82";
    if (level === "info") return "#A8C7FA";
    return "#9AA0A6";
  }

  function installStyles() {
    if (document.getElementById("nodcode-preview-style")) return;
    var style = document.createElement("style");
    style.id = "nodcode-preview-style";
    style.textContent = `
#nodcode-controls { position: fixed; top: 0; left: 0; right: 0; height: 52px; box-sizing: border-box; padding: 0 14px; display: flex; align-items: center; justify-content: space-between; gap: 8px; background: rgba(19, 19, 20, 0.86); backdrop-filter: blur(12px); -webkit-backdrop-filter: blur(12px); z-index: 2147483001; font-family: Roboto, system-ui, -apple-system, sans-serif; pointer-events: auto; }
.nodcode-ui-pill { appearance: none; border: 0; margin: 0; padding: 0 14px; height: 34px; min-width: 34px; display: inline-flex; align-items: center; justify-content: center; gap: 8px; border-radius: 999px; background: rgba(30, 31, 32, 0.9); color: #E3E3E3; font: 600 12px/1 Roboto, system-ui, -apple-system, sans-serif; cursor: pointer; box-shadow: 0 8px 24px rgba(0, 0, 0, 0.35); backdrop-filter: blur(12px); -webkit-backdrop-filter: blur(12px); opacity: 0.82; transition: opacity 0.15s ease, background 0.15s ease; }
.nodcode-ui-pill:hover { opacity: 1; background: #282A2C; }
.nodcode-ui-icon { width: 34px; padding: 0; font-size: 18px; font-weight: 500; }
.nodcode-mini { height: 26px; min-width: 26px; padding: 0 10px; font-size: 11px; box-shadow: none; background: #282A2C; }
#nodcode-console-toggle { flex: 0 0 auto; }
.nodcode-badge { display: none; min-width: 16px; height: 16px; padding: 0 5px; border-radius: 999px; background: #F28B82; color: #131314; font: 700 10px/16px Roboto, system-ui, sans-serif; text-align: center; }
#nodcode-console { position: fixed; left: 50%; bottom: 14px; width: min(760px, calc(100vw - 28px)); max-height: 46vh; display: flex; flex-direction: column; background: #1E1F20; border-radius: 16px; box-shadow: 0 24px 64px rgba(0, 0, 0, 0.5); z-index: 2147483002; transform: translate(-50%, calc(100% + 28px)); opacity: 0; pointer-events: none; transition: transform 0.24s cubic-bezier(0.2, 0.8, 0.2, 1), opacity 0.2s ease; font-family: Roboto, system-ui, -apple-system, sans-serif; color: #E3E3E3; overflow: hidden; }
#nodcode-console.open { transform: translate(-50%, 0); opacity: 1; pointer-events: auto; }
#nodcode-console-head { display: flex; align-items: center; gap: 8px; padding: 10px 14px; }
#nodcode-console-title { font-size: 12px; font-weight: 600; letter-spacing: 0.01em; }
#nodcode-console-head .nodcode-mini { margin-left: 6px; }
#nodcode-console-body { overflow-y: auto; padding: 2px 14px 14px; font: 12px/1.5 "SFMono-Regular", Menlo, Consolas, monospace; }
.nodcode-line { display: flex; gap: 8px; padding: 2px 0; white-space: pre-wrap; word-break: break-word; color: #E3E3E3; }
.nodcode-dot { flex: 0 0 auto; font-size: 9px; line-height: 18px; }
.nodcode-empty { color: #6E7277; font-size: 12px; padding: 4px 0 8px; }
`;
    (document.head || document.documentElement).appendChild(style);
  }

  function updateBadge() {
    var badge = document.getElementById("nodcode-console-badge");
    if (!badge) return;
    badge.textContent = groupNumber(view.errors);
    badge.style.display = view.errors > 0 ? "inline-flex" : "none";
  }

  function appendLine(level, text) {
    if (!view.ready) {
      view.pending.push([level, String(text)]);
      if (document.readyState !== "loading") ensureUi();
      return;
    }

    var body = document.getElementById("nodcode-console-body");
    if (!body) return;
    var empty = body.querySelector(".nodcode-empty");
    if (empty) empty.remove();

    var row = document.createElement("div");
    row.className = "nodcode-line";

    var dot = document.createElement("span");
    dot.className = "nodcode-dot";
    dot.textContent = "\u25cf";
    dot.style.color = colorFor(level);

    var message = document.createElement("span");
    message.textContent = String(text);

    row.appendChild(dot);
    row.appendChild(message);
    body.appendChild(row);

    while (body.childElementCount > MAX_LINES) {
      body.removeChild(body.firstElementChild);
    }

    body.scrollTop = body.scrollHeight;

    if (level === "error") {
      view.errors += 1;
      updateBadge();
    }
  }

  function setOpen(open) {
    view.open = open;
    var panel = document.getElementById("nodcode-console");
    if (panel) panel.classList.toggle("open", open);
    // The top bar toggle stays visible so the console can always be reopened.
  }

  function clearConsole() {
    var body = document.getElementById("nodcode-console-body");
    if (body) {
      body.textContent = "";
      var empty = document.createElement("div");
      empty.className = "nodcode-empty";
      empty.textContent = "No output";
      body.appendChild(empty);
    }
    view.errors = 0;
    updateBadge();
  }

  function closePreview(action) {
    postControl(action);
    setTimeout(function () {
      try {
        window.close();
      } catch (error) {
        /* The server also stops the preview on the control request. */
      }
    }, 60);
  }

  function pill(id, label, iconOnly, title) {
    var button = document.createElement("button");
    button.type = "button";
    button.id = id;
    button.className = "nodcode-ui-pill" + (iconOnly ? " nodcode-ui-icon" : "");
    button.textContent = label;
    if (title) button.title = title;
    return button;
  }

  function ensureUi() {
    if (view.ready || !document.body) return;
    installStyles();

    // Top bar: only "← Back" on the left and the ">_ Console" toggle on the right.
    var controls = document.createElement("header");
    controls.id = "nodcode-controls";

    var back = pill("nodcode-back", "\u2190 Back", false, "Back");
    back.addEventListener("click", function () { closePreview("back"); });
    controls.appendChild(back);

    var panel = document.createElement("section");
    panel.id = "nodcode-console";

    var head = document.createElement("div");
    head.id = "nodcode-console-head";

    var title = document.createElement("span");
    title.id = "nodcode-console-title";
    title.textContent = "Console";

    var spacer = document.createElement("span");
    spacer.style.flex = "1 1 auto";

    var clear = pill("nodcode-console-clear", "Clear", false, "Clear console");
    clear.classList.add("nodcode-mini");
    clear.addEventListener("click", function () { clearConsole(); });

    var collapse = pill("nodcode-console-close", "\u00d7", true, "Hide console");
    collapse.classList.add("nodcode-mini");
    collapse.addEventListener("click", function () { setOpen(false); });

    head.appendChild(title);
    head.appendChild(spacer);
    head.appendChild(clear);
    head.appendChild(collapse);

    var body = document.createElement("div");
    body.id = "nodcode-console-body";

    var empty = document.createElement("div");
    empty.className = "nodcode-empty";
    empty.textContent = "No output";
    body.appendChild(empty);

    panel.appendChild(head);
    panel.appendChild(body);
    document.body.appendChild(panel);

    var toggle = document.createElement("button");
    toggle.type = "button";
    toggle.id = "nodcode-console-toggle";
    toggle.className = "nodcode-ui-pill";
    toggle.title = "Toggle console";
    toggle.appendChild(document.createTextNode(">_ Console"));

    var badge = document.createElement("span");
    badge.id = "nodcode-console-badge";
    badge.className = "nodcode-badge";
    toggle.appendChild(badge);
    toggle.addEventListener("click", function () { setOpen(true); });
    controls.appendChild(toggle);
    document.body.appendChild(controls);

    view.ready = true;
    updateBadge();

    var pending = view.pending.splice(0, view.pending.length);
    for (var index = 0; index < pending.length; index += 1) {
      appendLine(pending[index][0], pending[index][1]);
    }
  }

  function modal(message) {
    var existing = document.getElementById("nodcode-modal-root");
    if (existing) existing.remove();

    var root = document.createElement("div");
    root.id = "nodcode-modal-root";
    root.style.cssText = "position:fixed;inset:0;z-index:2147483647;display:flex;align-items:center;justify-content:center;background:rgba(0,0,0,0.55);opacity:0;transition:opacity .18s ease;font-family:Roboto,system-ui,-apple-system,sans-serif;";

    var card = document.createElement("div");
    card.style.cssText = "min-width:280px;max-width:420px;background:#1E1F20;color:#E3E3E3;border-radius:20px;padding:24px;box-shadow:0 18px 48px rgba(0,0,0,0.45);transform:scale(0.92);opacity:0;transition:transform .18s cubic-bezier(0.2,0.8,0.2,1),opacity .18s ease;";

    var text = document.createElement("div");
    text.textContent = String(message);
    text.style.cssText = "font-size:15px;line-height:1.5;white-space:pre-wrap;word-break:break-word;";

    var actions = document.createElement("div");
    actions.style.cssText = "display:flex;justify-content:flex-end;margin-top:20px;";

    var ok = document.createElement("button");
    ok.type = "button";
    ok.textContent = "OK";
    ok.style.cssText = "background:#004A77;color:#A8C7FA;border:none;border-radius:999px;padding:10px 24px;font-size:14px;font-weight:600;cursor:pointer;font-family:inherit;";

    actions.appendChild(ok);
    card.appendChild(text);
    card.appendChild(actions);
    root.appendChild(card);
    (document.body || document.documentElement).appendChild(root);

    requestAnimationFrame(function () {
      root.style.opacity = "1";
      card.style.transform = "scale(1)";
      card.style.opacity = "1";
    });

    function close() {
      root.style.opacity = "0";
      card.style.transform = "scale(0.94)";
      card.style.opacity = "0";
      document.removeEventListener("keydown", onKey);
      setTimeout(function () {
        if (root.parentNode) root.parentNode.removeChild(root);
      }, 180);
    }

    function onKey(event) {
      if (event.key === "Escape" || event.key === "Enter") {
        event.preventDefault();
        close();
      }
    }

    ok.addEventListener("click", function (event) {
      event.stopPropagation();
      close();
    });
    root.addEventListener("click", function (event) {
      if (event.target === root) close();
    });
    document.addEventListener("keydown", onKey);
    setTimeout(function () { ok.focus(); }, 20);
  }

  ["log", "info", "warn", "error"].forEach(function (name) {
    var original = console[name];
    console[name] = function () {
      var text = joinArgs(arguments);
      appendLine(name, text);
      report(name, text);
      if (original) original.apply(console, arguments);
    };
  });

  window.alert = function (message) {
    var text = String(message);
    appendLine("log", "alert: " + text);
    report("log", "alert: " + text);
    modal(text);
  };

  window.onerror = function (message, source, line) {
    var text = String(message);
    if (source) text += " (" + source + ":" + line + ")";
    appendLine("error", text);
    report("error", text);
    return false;
  };

  window.addEventListener("error", function (event) {
    var target = event && event.target;
    if (target && target !== window && (target.src || target.href)) {
      var text = "Failed to load resource: " + (target.src || target.href);
      appendLine("error", text);
      report("error", text);
    }
  }, true);

  window.addEventListener("unhandledrejection", function (event) {
    var text = "Unhandled promise rejection: " + format(event && event.reason);
    appendLine("error", text);
    report("error", text);
  });

  window.__nodcode = {
    post: post,
    openConsole: function () { setOpen(true); }
  };

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", ensureUi);
  } else {
    ensureUi();
  }
})();
"##;

#[cfg(test)]
mod tests {
    use super::{bundle_html, inject_bridge, start_session, Level, PreviewSession, Runner};
    use std::io::{Read, Write};
    use std::time::Duration;

    /// Sends one HTTP/1.1 request over a raw loopback socket.
    fn http_roundtrip(port: u16, method: &str, path: &str, body: Option<&str>) -> String {
        let body = body.unwrap_or("");
        let mut stream =
            std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect to preview server");
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .expect("set read timeout");
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream
            .write_all(request.as_bytes())
            .expect("write preview request");
        let mut response = String::new();
        let _ = stream.read_to_string(&mut response);
        response
    }

    #[test]
    fn preview_server_serves_document_and_queues_bridge_events() {
        let document = inject_bridge(
            "<!doctype html><html><head></head><body><p>Hello</p></body></html>",
        );
        let session = start_session(document).expect("start preview session");
        let port: u16 = session
            .url
            .trim_start_matches("http://127.0.0.1:")
            .trim_end_matches('/')
            .parse()
            .expect("parse preview port");

        let response = http_roundtrip(port, "GET", "/", None);
        assert!(response.contains("200"), "unexpected response: {response}");
        assert!(
            response.contains("window.alert = function"),
            "bridge script was not served"
        );
        assert!(response.contains("Hello"), "document body was not served");
        for marker in [
            "nodcode-controls",
            "nodcode-back",
            "nodcode-console-toggle",
            "nodcode-console",
            "/control",
        ] {
            assert!(
                response.contains(marker),
                "missing preview UI marker: {marker}"
            );
        }

        let response = http_roundtrip(
            port,
            "POST",
            "/event",
            Some(r#"{"level":"error","text":"boom"}"#),
        );
        assert!(response.contains("204"), "unexpected response: {response}");

        let mut received = None;
        for _ in 0..100 {
            if let Ok(queue) = session.events.lock() {
                if let Some(event) = queue.first() {
                    received = Some((event.level, event.text.clone()));
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let (level, text) = received.expect("bridge event should be queued");
        assert_eq!(level, Level::Error);
        assert_eq!(text, "boom");

        let response = http_roundtrip(
            port,
            "POST",
            "/control",
            Some(r#"{"action":"close"}"#),
        );
        assert!(response.contains("204"), "unexpected response: {response}");
        let mut close_requested = false;
        for _ in 0..100 {
            if session
                .close_requested
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                close_requested = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(close_requested, "close control should reach the runner");

        let PreviewSession {
            server,
            stop,
            events,
            close_requested,
            thread,
            url,
            ..
        } = session;
        let mut runner = Runner::default();
        runner.server = Some(server);
        runner.stop_flag = stop;
        runner.events = events;
        runner.close_requested = close_requested;
        runner.thread = Some(thread);
        runner.url = Some(url);
        runner.main = String::from("index.html");

        let mut console = crate::modules::console::ConsoleState::default();
        assert!(runner.running());
        runner.drain(&mut console);
        assert!(!runner.running(), "close control must stop the preview");
        assert!(console
            .lines
            .iter()
            .any(|line| line.text == "Preview closed"));
    }

    #[test]
    fn preview_page_hosts_console_controls_and_alert_modal() {
        let candidates = [
            "chromium",
            "google-chrome",
            "chromium-browser",
            "brave-browser",
        ];
        let Some(binary) = candidates.iter().find(|binary| {
            std::process::Command::new(binary)
                .arg("--version")
                .output()
                .is_ok()
        }) else {
            return;
        };

        let page = "<!doctype html><html><head><meta charset=\"utf-8\"></head>\
                    <body><script>console.log('boot'); alert('hello');</script></body></html>";
        let session = start_session(inject_bridge(page)).expect("start preview session");
        let profile = std::env::temp_dir().join(format!(
            "nodcode-headless-preview-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&profile);

        let run = |headless_flag: &str, profile: &std::path::Path| {
            std::process::Command::new(binary)
                .arg(headless_flag)
                .arg("--disable-gpu")
                .arg("--no-sandbox")
                .arg("--disable-dev-shm-usage")
                .arg(format!("--user-data-dir={}", profile.display()))
                .arg("--virtual-time-budget=2000")
                .arg("--dump-dom")
                .arg(&session.url)
                .output()
                .expect("run headless browser")
        };

        let mut output = run("--headless=new", &profile);
        if !output.status.success() {
            let _ = std::fs::remove_dir_all(&profile);
            output = run("--headless", &profile);
        }

        let dom = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        session
            .stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&profile);

        assert!(
            output.status.success(),
            "headless browser failed: {stderr}\n{dom}"
        );
        for marker in [
            "nodcode-controls",
            "nodcode-back",
            "nodcode-console-toggle",
            "nodcode-console",
        ] {
            assert!(dom.contains(marker), "missing DOM marker: {marker}");
        }
        assert!(
            dom.contains("alert: hello"),
            "alert was not captured into the in-page console"
        );
        assert!(
            dom.contains("boot"),
            "console.log was not captured into the in-page console"
        );
        assert!(
            dom.contains("nodcode-modal-root"),
            "alert modal overlay was not created"
        );

        let mut bridged = false;
        for _ in 0..200 {
            if let Ok(queue) = session.events.lock() {
                if queue.iter().any(|event| event.text == "boot") {
                    bridged = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(bridged, "console.log did not reach /event");
    }

    #[test]
    fn bundles_local_css_and_js_and_keeps_remote_urls() {
        let base = std::env::temp_dir().join(format!(
            "nodcode-bundle-test-{}",
            std::process::id()
        ));
        let nested = base.join("nested");
        std::fs::create_dir_all(&nested).expect("create test folders");

        std::fs::write(base.join("style.css"), "body { color: #E3E3E3; }")
            .expect("write css");
        std::fs::write(nested.join("app.js"), "console.log('hello');")
            .expect("write js");
        let html_path = base.join("index.html");
        std::fs::write(
            &html_path,
            "<!DOCTYPE html><html><head>\
             <LINK HREF='style.css' REL='stylesheet'>\
             <link rel=\"stylesheet\" href=\"https://cdn.example.com/remote.css\">\
             <link rel=\"stylesheet\" href=\"missing.css\">\
             <script defer src='./nested/app.js'></script>\
             <script src=\"missing.js\"></script>\
             </head><body>\
             <script src=\"https://cdn.example.com/lib.js\"></script>\
             </body></html>",
        )
        .expect("write html");

        let bundled = bundle_html(&html_path).expect("bundle succeeds");
        assert!(bundled.contains("<style>\nbody { color: #E3E3E3; }\n</style>"));
        assert!(bundled.contains("<style></style>"));
        assert!(bundled.contains("console.log('hello');"));
        assert!(bundled.contains("defer"));
        assert!(!bundled.contains("./nested/app.js"));
        assert!(bundled.contains("https://cdn.example.com/remote.css"));
        assert!(bundled.contains("https://cdn.example.com/lib.js"));
        assert_eq!(bundled.matches("</script>").count(), 3);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn injects_bridge_after_head_before_user_scripts() {
        let html = "<!DOCTYPE html><html><head><script>window.user = 1;</script></head><body></body></html>";
        let result = super::inject_bridge(html);
        let bridge = result.find("nodcode-modal-root").expect("bridge present");
        let user = result.find("window.user = 1;").expect("user script present");
        assert!(bridge < user);
        assert!(result.contains("window.alert = function (message)"));
    }
}

#[cfg(test)]
mod bridge_layout_tests {
    use super::BRIDGE_JS;

    /// Returns the CSS rule text for an element id, if present.
    fn css_rule(selector: &str) -> Option<&'static str> {
        let start = BRIDGE_JS.find(selector)?;
        let rest = &BRIDGE_JS[start..];
        let end = rest.find('}')?;
        Some(&rest[..=end])
    }

    #[test]
    fn top_bar_offers_only_back_and_console() {
        // The bar is built from exactly two controls: Back on the left, Console on the right.
        assert!(BRIDGE_JS.contains(r"\u2190 Back"), "missing ← Back label");
        assert!(BRIDGE_JS.contains(">_ Console"), "missing >_ Console label");
        assert!(BRIDGE_JS.contains("controls.appendChild(back);"));
        assert!(BRIDGE_JS.contains("controls.appendChild(toggle);"));
        // The old close control must be gone from the bar.
        assert!(!BRIDGE_JS.contains("nodcode-close"));
        assert!(!BRIDGE_JS.contains(r#"closePreview("close")"#));
    }

    #[test]
    fn top_bar_is_a_full_width_strip_at_the_top() {
        let rule = css_rule("#nodcode-controls {").expect("top bar css present");
        assert!(rule.contains("position: fixed"), "{rule}");
        assert!(rule.contains("top: 0"), "{rule}");
        assert!(rule.contains("height: 52px"), "{rule}");
        assert!(rule.contains("left: 0") && rule.contains("right: 0"), "{rule}");
    }

    #[test]
    fn console_toggle_lives_in_the_bar_not_floating_bottom_right() {
        let toggle = css_rule("#nodcode-console-toggle {").expect("toggle css present");
        assert!(!toggle.contains("position: fixed"), "{toggle}");
        assert!(!toggle.contains("bottom:"), "{toggle}");
    }
}
