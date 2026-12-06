// Lightweight, non-blocking Language Server Protocol client.
//
// The client owns at most one server session for the active file. Servers are
// spawned on demand for the file language, spoken to over framed JSON-RPC on
// stdio, and never block a frame: spawning, writing and reading all happen on
// background threads. When a server binary is not on `PATH` the client reports
// `LSP: Offline (not installed)` instead of failing.
mod protocol;
mod transport;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::modules::storage::Language;
use transport::ServerProcess;

pub use protocol::{identifier_range, DefinitionTarget, Diagnostic, Position, Severity};

/// How long a spawned server may stay silent before it is considered offline.
const INIT_TIMEOUT: Duration = Duration::from_secs(12);
/// Idle time before a full `didChange` notification is flushed.
const CHANGE_DEBOUNCE: Duration = Duration::from_millis(280);

/// Why a language server is unavailable.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OfflineReason {
    NotInstalled,
    NoResponse,
    Stopped,
}

/// Session status rendered in the editor status bar.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Status {
    Idle,
    Starting,
    Ready,
    Offline(OfflineReason),
}

/// A request waiting for its JSON-RPC response.
enum Pending {
    Initialize,
    Hover(Position),
    Definition,
}

/// Language server client for the open editor file.
pub struct LspClient {
    status: Status,
    path: Option<PathBuf>,
    uri: String,
    language: Language,
    root: PathBuf,
    session: Option<ServerProcess>,
    next_id: u64,
    pending: HashMap<u64, Pending>,
    /// Bodies queued by the current frame, flushed after the state updates.
    outbox: Vec<String>,
    diagnostics: Vec<Diagnostic>,
    version: i64,
    needs_open: bool,
    change_pending: bool,
    last_edit: Instant,
    started_at: Instant,
    hover: Option<(Position, String)>,
    definition: Option<DefinitionTarget>,
    changed: bool,
}

impl Default for LspClient {
    fn default() -> Self {
        Self {
            status: Status::Idle,
            path: None,
            uri: String::new(),
            language: Language::Other,
            root: PathBuf::from("."),
            session: None,
            next_id: 1,
            pending: HashMap::new(),
            outbox: Vec::new(),
            diagnostics: Vec::new(),
            version: 0,
            needs_open: false,
            change_pending: false,
            last_edit: Instant::now(),
            started_at: Instant::now(),
            hover: None,
            definition: None,
            changed: false,
        }
    }
}

impl LspClient {
    /// Synchronizes the session with the editor file and its current text.
    ///
    /// Opens or replaces the session when the path or language changes, drains
    /// background messages and flushes a debounced `didChange`. Returns true
    /// when visible state (diagnostics, hover, definition, status) changed.
    pub fn sync(&mut self, path: Option<&Path>, language: Language, text: &str) -> bool {
        self.changed = false;
        match path {
            Some(path) => {
                if self.path.as_deref() != Some(path) || self.language != language {
                    self.start(path, language);
                }
            }
            None => {
                self.reset();
                return false;
            }
        }

        self.drain();

        if self.session.as_ref().map(ServerProcess::is_closed).unwrap_or(false) {
            self.session = None;
            match self.status {
                Status::Starting => self.status = Status::Offline(OfflineReason::NotInstalled),
                Status::Ready => self.status = Status::Offline(OfflineReason::Stopped),
                _ => {}
            }
            self.changed = true;
        }
        if self.status == Status::Starting && self.started_at.elapsed() > INIT_TIMEOUT {
            self.session = None;
            self.status = Status::Offline(OfflineReason::NoResponse);
            self.changed = true;
        }
        if self.status == Status::Ready && self.needs_open {
            self.send_open(text);
            self.needs_open = false;
            self.changed = true;
        }
        if self.status == Status::Ready
            && self.change_pending
            && self.last_edit.elapsed() >= CHANGE_DEBOUNCE
        {
            self.send_change(text);
            self.change_pending = false;
            self.changed = true;
        }

        self.flush();
        self.changed
    }

    /// Marks the buffer as edited so a debounced `didChange` is sent.
    pub fn mark_dirty(&mut self) {
        if self.status == Status::Ready {
            self.change_pending = true;
            self.last_edit = Instant::now();
        }
    }

    /// True when the server completed its initialize handshake.
    pub fn is_ready(&self) -> bool {
        self.status == Status::Ready
    }

    /// True while a request, a pending edit or the handshake awaits a frame.
    pub fn wants_repaint(&self) -> bool {
        self.change_pending
            || !self.pending.is_empty()
            || matches!(self.status, Status::Starting)
    }

    /// Compiler diagnostics for the open file.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Number of errors reported for the open file.
    pub fn error_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Error)
            .count()
    }

    /// Number of warnings reported for the open file.
    pub fn warning_count(&self) -> usize {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == Severity::Warning)
            .count()
    }

    /// Session status label rendered in the status bar.
    pub fn status_label(&self) -> &'static str {
        match self.status {
            Status::Idle => "LSP: Idle",
            Status::Starting => "LSP: Starting",
            Status::Ready => "LSP: Ready",
            Status::Offline(OfflineReason::NotInstalled) => "LSP: Offline (not installed)",
            Status::Offline(OfflineReason::NoResponse) => "LSP: Offline (no response)",
            Status::Offline(OfflineReason::Stopped) => "LSP: Offline (stopped)",
        }
    }

    /// Sends a hover request. Returns false while another hover is in flight.
    pub fn request_hover(&mut self, position: Position) -> bool {
        if self.status != Status::Ready {
            return false;
        }
        if self
            .pending
            .values()
            .any(|pending| matches!(pending, Pending::Hover(_)))
        {
            return false;
        }
        let id = self.next_request(Pending::Hover(position));
        self.outbox.push(protocol::request(
            id,
            "textDocument/hover",
            self.position_params(position),
        ));
        self.flush();
        true
    }

    /// Sends a go-to-definition request for one position.
    pub fn request_definition(&mut self, position: Position) {
        if self.status != Status::Ready {
            return;
        }
        let id = self.next_request(Pending::Definition);
        self.outbox.push(protocol::request(
            id,
            "textDocument/definition",
            self.position_params(position),
        ));
        self.flush();
    }

    /// Hover text already received for exactly this position.
    pub fn hover_text(&self, position: Position) -> Option<&str> {
        self.hover
            .as_ref()
            .filter(|(anchor, _)| *anchor == position)
            .map(|(_, text)| text.as_str())
    }

    /// Takes a resolved definition target, if one arrived.
    pub fn take_definition(&mut self) -> Option<DefinitionTarget> {
        self.definition.take()
    }

    fn reset(&mut self) {
        self.session = None;
        self.pending.clear();
        self.outbox.clear();
        self.diagnostics.clear();
        self.hover = None;
        self.definition = None;
        self.path = None;
        self.uri.clear();
        self.status = Status::Idle;
        self.change_pending = false;
        self.needs_open = false;
    }

    fn start(&mut self, path: &Path, language: Language) {
        self.reset();
        self.path = Some(path.to_path_buf());
        self.language = language;
        self.uri = protocol::path_to_uri(path);
        self.root = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));
        self.changed = true;

        let Some((program, args)) = protocol::server(language) else {
            return;
        };
        self.status = Status::Starting;
        self.started_at = Instant::now();
        match ServerProcess::spawn(program, args, &self.root) {
            Ok(process) => {
                self.session = Some(process);
                let id = self.next_request(Pending::Initialize);
                let root_uri = protocol::path_to_uri(&self.root);
                let name = self
                    .root
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "project".to_owned());
                let params = json!({
                    "processId": std::process::id(),
                    "clientInfo": { "name": "NodCode", "version": "0.1.0" },
                    "rootUri": root_uri,
                    "workspaceFolders": [{ "uri": root_uri, "name": name }],
                    "capabilities": {
                        "textDocument": {
                            "synchronization": { "dynamicRegistration": false, "didSave": false },
                            "definition": { "linkSupport": true },
                            "hover": { "contentFormat": ["markdown", "plaintext"] },
                            "publishDiagnostics": { "relatedInformation": false }
                        },
                        "workspace": { "configuration": true, "workspaceFolders": true }
                    }
                });
                self.outbox.push(protocol::request(id, "initialize", params));
                self.flush();
            }
            Err(reason) => {
                self.session = None;
                self.status = Status::Offline(if reason == "not installed" {
                    OfflineReason::NotInstalled
                } else {
                    OfflineReason::Stopped
                });
            }
        }
    }

    fn send_open(&mut self, text: &str) {
        self.version = 1;
        let params = json!({
            "textDocument": {
                "uri": self.uri,
                "languageId": protocol::language_id(self.language),
                "version": self.version,
                "text": text
            }
        });
        self.outbox
            .push(protocol::notification("textDocument/didOpen", params));
        self.change_pending = false;
    }

    fn send_change(&mut self, text: &str) {
        self.version += 1;
        let params = json!({
            "textDocument": { "uri": self.uri, "version": self.version },
            "contentChanges": [{ "text": text }]
        });
        self.outbox
            .push(protocol::notification("textDocument/didChange", params));
    }

    fn position_params(&self, position: Position) -> Value {
        json!({
            "textDocument": { "uri": self.uri },
            "position": position
        })
    }

    fn next_request(&mut self, pending: Pending) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.pending.insert(id, pending);
        id
    }

    fn flush(&mut self) {
        if let Some(session) = &self.session {
            for body in self.outbox.drain(..) {
                session.send(body);
            }
        }
    }

    fn drain(&mut self) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        for message in session.drain() {
            self.handle_message(message);
        }
    }

    fn handle_message(&mut self, message: Value) {
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            // Servers may call back into the client. Answer immediately so a
            // `workspace/configuration` request can never stall the session.
            if let Some(id) = message.get("id") {
                let result = if method == "workspace/configuration" {
                    json!([])
                } else {
                    Value::Null
                };
                self.outbox.push(protocol::result(id, result));
                return;
            }
            if method == "textDocument/publishDiagnostics" {
                if let Some(params) = message.get("params") {
                    if let Some((uri, diagnostics)) = protocol::parse_diagnostics(params) {
                        if uri == self.uri {
                            self.diagnostics = diagnostics;
                            self.changed = true;
                        }
                    }
                }
            }
            return;
        }

        let Some(id) = message.get("id").and_then(Value::as_u64) else {
            return;
        };
        let Some(pending) = self.pending.remove(&id) else {
            return;
        };
        if message.get("error").is_some() {
            if matches!(pending, Pending::Initialize) {
                self.session = None;
                self.status = Status::Offline(OfflineReason::Stopped);
            }
            self.changed = true;
            return;
        }
        let result = message.get("result").cloned().unwrap_or(Value::Null);
        match pending {
            Pending::Initialize => {
                self.status = Status::Ready;
                self.needs_open = true;
                self.outbox
                    .push(protocol::notification("initialized", json!({})));
                self.changed = true;
            }
            Pending::Hover(position) => {
                self.hover = protocol::parse_hover(&result).map(|text| (position, text));
                self.changed = true;
            }
            Pending::Definition => {
                self.definition = protocol::parse_definition(&result);
                self.changed = true;
            }
        }
    }
}
