// JSON-RPC framing, LSP payloads, URIs and language server mapping.
//
// The protocol layer is pure: it never touches a process, a socket or the UI.
// `transport` owns the pipes and `mod.rs` owns the session state machine.
use std::io::{self, BufRead};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::modules::storage::Language;

/// One LSP position, measured in UTF-16 code units on a zero-based line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

/// Diagnostic severity reported by a language server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
    Hint,
}

impl Severity {
    /// Maps the numeric LSP severity to the local enum.
    fn from_code(code: u64) -> Severity {
        match code {
            1 => Severity::Error,
            2 => Severity::Warning,
            3 => Severity::Info,
            _ => Severity::Hint,
        }
    }

    /// Short human readable label used in tooltips.
    pub fn label(self) -> &'static str {
        match self {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Info => "info",
            Severity::Hint => "hint",
        }
    }
}

/// One compiler diagnostic for the open file.
#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub severity: Severity,
    pub message: String,
}

/// A resolved go-to-definition target.
#[derive(Clone, Debug)]
pub struct DefinitionTarget {
    pub path: PathBuf,
    pub line: usize,
}

/// Wraps a JSON-RPC body in the `Content-Length` stdio frame.
pub fn frame(body: &str) -> Vec<u8> {
    let mut framed = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    framed.extend_from_slice(body.as_bytes());
    framed
}

/// Builds a JSON-RPC request body.
pub fn request(id: u64, method: &str, params: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params
    })
    .to_string()
}

/// Builds a JSON-RPC notification body.
pub fn notification(method: &str, params: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params
    })
    .to_string()
}

/// Builds a JSON-RPC result response for a server-initiated request.
pub fn result(id: &Value, result: Value) -> String {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result
    })
    .to_string()
}

/// Reads one framed JSON-RPC message from a blocking reader.
pub fn read_message<R: BufRead>(reader: &mut R) -> io::Result<Option<String>> {
    let mut length: Option<usize> = None;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        if read == 0 {
            return Ok(None);
        }
        let header = line.trim_end_matches(|c| c == '\r' || c == '\n');
        if header.is_empty() {
            break;
        }
        if let Some(value) = header.strip_prefix("Content-Length:") {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let Some(length) = length else {
        return Ok(None);
    };
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body)?;
    Ok(Some(String::from_utf8_lossy(&body).into_owned()))
}

/// Installed language server command and arguments for a language.
pub fn server(language: Language) -> Option<(&'static str, &'static [&'static str])> {
    match language {
        Language::Rust => Some(("rust-analyzer", &[])),
        Language::Cpp | Language::C => Some(("clangd", &[])),
        Language::Go => Some(("gopls", &[])),
        Language::Python => Some(("pyright-langserver", &["--stdio"])),
        Language::Js | Language::TypeScript => {
            Some(("typescript-language-server", &["--stdio"]))
        }
        _ => None,
    }
}

/// LSP `languageId` for a NodCode language.
pub fn language_id(language: Language) -> &'static str {
    match language {
        Language::Rust => "rust",
        Language::Cpp => "cpp",
        Language::C => "c",
        Language::Go => "go",
        Language::Python => "python",
        Language::Js => "javascript",
        Language::TypeScript => "typescript",
        _ => "plaintext",
    }
}

/// Encodes an absolute path as a `file://` URI.
pub fn path_to_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut uri = String::with_capacity(raw.len() + 7);
    uri.push_str("file://");
    for &byte in raw.as_bytes() {
        let c = byte as char;
        if c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '_' | '.' | '~' | ':') {
            uri.push(c);
        } else {
            uri.push_str(&format!("%{byte:02X}"));
        }
    }
    uri
}

/// Decodes a `file://` URI back to a filesystem path.
pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let path = if rest.starts_with('/') {
        rest
    } else {
        &rest[rest.find('/')?..]
    };
    Some(PathBuf::from(percent_decode(path)))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex_digit(bytes[index + 1]), hex_digit(bytes[index + 2]))
            {
                out.push(high * 16 + low);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Byte range of the identifier that surrounds `byte`.
pub fn identifier_range(text: &str, byte: usize) -> Option<(usize, usize)> {
    let byte = byte.min(text.len());
    let mut start = byte;
    while start > 0 {
        let Some(previous) = text[..start].chars().next_back() else {
            break;
        };
        if is_identifier_char(previous) {
            start -= previous.len_utf8();
        } else {
            break;
        }
    }
    let mut end = byte;
    while end < text.len() {
        let Some(next) = text[end..].chars().next() else {
            break;
        };
        if is_identifier_char(next) {
            end += next.len_utf8();
        } else {
            break;
        }
    }
    if start == end {
        None
    } else {
        Some((start, end))
    }
}

fn is_identifier_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Parses a `textDocument/publishDiagnostics` payload.
pub fn parse_diagnostics(params: &Value) -> Option<(String, Vec<Diagnostic>)> {
    let uri = params.get("uri")?.as_str()?.to_owned();
    let mut diagnostics = Vec::new();
    if let Some(items) = params.get("diagnostics").and_then(Value::as_array) {
        for item in items {
            if let Some(diagnostic) = parse_diagnostic(item) {
                diagnostics.push(diagnostic);
            }
        }
    }
    Some((uri, diagnostics))
}

fn parse_diagnostic(item: &Value) -> Option<Diagnostic> {
    let range = item.get("range")?;
    let start = range.get("start")?;
    let end = range.get("end")?;
    let line = start.get("line")?.as_u64()? as usize;
    let start_col = start.get("character")?.as_u64()? as usize;
    let end_line = end.get("line")?.as_u64().unwrap_or(line as u64) as usize;
    let end_col = end.get("character")?.as_u64()? as usize;
    let severity = Severity::from_code(item.get("severity").and_then(Value::as_u64).unwrap_or(1));
    let message = item
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    Some(Diagnostic {
        line,
        start_col,
        end_line,
        end_col,
        severity,
        message,
    })
}

/// Extracts plain hover text from a `textDocument/hover` result.
pub fn parse_hover(result: &Value) -> Option<String> {
    let contents = result.get("contents")?;
    let text = hover_contents(contents)?;
    let cleaned = clean_markup(&text);
    if cleaned.trim().is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn hover_contents(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(items) => {
            let parts: Vec<String> = items.iter().filter_map(hover_contents).collect();
            if parts.is_empty() {
                None
            } else {
                Some(parts.join("\n\n"))
            }
        }
        Value::Object(_) => value
            .get("value")
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => None,
    }
}

/// Drops Markdown fence markers so the tooltip renders as clean plain text.
fn clean_markup(text: &str) -> String {
    text.lines()
        .filter(|line| !line.trim_start().starts_with("```"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Extracts the first definition target from a `textDocument/definition` result.
pub fn parse_definition(result: &Value) -> Option<DefinitionTarget> {
    match result {
        Value::Object(_) => definition_from(result),
        Value::Array(items) => items.iter().find_map(definition_from),
        _ => None,
    }
}

fn definition_from(value: &Value) -> Option<DefinitionTarget> {
    let uri = value
        .get("uri")
        .or_else(|| value.get("targetUri"))?
        .as_str()?;
    let range = value
        .get("range")
        .or_else(|| value.get("targetSelectionRange"))
        .or_else(|| value.get("targetRange"))?;
    let line = range.get("start")?.get("line")?.as_u64()? as usize + 1;
    Some(DefinitionTarget {
        path: uri_to_path(uri)?,
        line,
    })
}
