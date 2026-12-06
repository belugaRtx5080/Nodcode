#![allow(dead_code)]

// Streaming local chat completion used by the harness.
//
// Ollama streams NDJSON from `/api/chat`; llama.cpp streams SSE from
// `/v1/chat/completions`. Both are read incrementally on a worker thread so the
// feed can render tokens while they arrive. Reasoning fields
// (`message.thinking` and `delta.reasoning_content`) are forwarded separately
// from the visible content, and the completion ends only on `"done": true`
// (Ollama) or `[DONE]` (OpenAI-compatible SSE).
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use super::backend_discovery::{BackendKind, ModelConfig};
use super::harness_db::ChatMessage;

/// Connect timeout for one local inference request.
const CONNECT_TIMEOUT_MS: u64 = 800;
/// Read timeout for one local inference request.
const READ_TIMEOUT_MS: u64 = 180_000;
/// Upper bound for the HTTP header block of a streaming response.
const MAX_HEADER_BYTES: usize = 64 * 1024;

/// One streamed piece of a local completion.
#[derive(Clone, Debug)]
pub enum StreamChunk {
    /// Reasoning emitted before the visible answer.
    Thinking(String),
    /// Visible assistant text.
    Text(String),
}

/// Normalised assistant completion assembled from the stream.
pub struct Completion {
    /// Visible assistant text, including fenced tool-call blocks.
    pub text: String,
    /// Reasoning text emitted before the visible answer.
    pub thinking: String,
    /// Prompt tokens reported by the backend or estimated from the request.
    pub prompt_tokens: u64,
    /// Output tokens reported by the backend or estimated from the reply.
    pub output_tokens: u64,
    /// Decoding speed in tokens per second.
    pub tokens_per_second: f64,
}

/// Streams one chat completion against the selected local backend.
///
/// Every visible or reasoning delta is forwarded through `emit` as soon as it
/// arrives, and the complete response is returned once the backend closes the
/// stream. `system` must already be the final prompt for the active mode.
pub fn stream_chat<F>(
    model: &ModelConfig,
    messages: &[ChatMessage],
    system: &str,
    max_tokens: u64,
    mut emit: F,
) -> Result<Completion, String>
where
    F: FnMut(StreamChunk),
{
    let endpoint = Endpoint::parse(&model.endpoint)?;
    let path = match model.backend {
        BackendKind::Ollama => "/api/chat",
        BackendKind::LlamaCpp => "/v1/chat/completions",
    };

    let mut wire = Vec::new();
    if !system.trim().is_empty() {
        wire.push(json!({ "role": "system", "content": system }));
    }
    for message in messages {
        wire.push(json!({
            "role": message.role,
            "content": message.content,
        }));
    }

    let body = match model.backend {
        BackendKind::Ollama => json!({
            "model": model.name,
            "messages": wire,
            "stream": true,
            "options": {
                "num_predict": max_tokens.max(1),
                "temperature": model.settings.temperature,
            },
        }),
        BackendKind::LlamaCpp => json!({
            "model": model.name,
            "messages": wire,
            "stream": true,
            // Ask OpenAI-compatible servers for the final usage chunk so the
            // prompt and completion token counters are always populated.
            "stream_options": { "include_usage": true },
            "max_tokens": max_tokens.max(1),
            "temperature": model.settings.temperature,
        }),
    };
    let encoded = serde_json::to_string(&body)
        .map_err(|error| format!("Could not encode the completion request: {error}"))?;
    let prompt_estimate = estimate_tokens(
        messages
            .iter()
            .map(|message| message.content.as_str())
            .chain(std::iter::once(system))
            .collect::<String>()
            .as_str(),
    );

    let started = Instant::now();
    let mut state = StreamState::default();
    match model.backend {
        BackendKind::Ollama => {
            endpoint.post_stream(
                path,
                &encoded,
                "application/x-ndjson",
                |line| apply_ollama_line(line, &mut state, &mut emit),
            )?;
        }
        BackendKind::LlamaCpp => {
            endpoint.post_stream(path, &encoded, "text/event-stream", |line| {
                apply_llamacpp_line(line, &mut state, &mut emit)
            })?;
        }
    }
    let elapsed = started.elapsed().as_secs_f64().max(0.001);

    if state.text.trim().is_empty() && state.thinking.trim().is_empty() {
        return Err(format!(
            "{} returned an empty completion.",
            model.backend.label()
        ));
    }

    let output_tokens = if state.output_tokens > 0 {
        // Ollama reports `eval_count` as output plus reasoning tokens.
        state.output_tokens
    } else {
        // Some local servers omit usage entirely: estimate from the streamed
        // characters so the recorded completion never collapses to zero.
        estimate_tokens(&state.text)
            .saturating_add(estimate_tokens(&state.thinking))
            .max(1)
    };
    let tokens_per_second = if state.eval_duration > 0 {
        output_tokens as f64 / (state.eval_duration as f64 / 1_000_000_000.0)
    } else if state.predicted_per_second > 0.0 {
        state.predicted_per_second
    } else {
        output_tokens as f64 / elapsed
    };
    let prompt_tokens = if state.prompt_tokens > 0 {
        state.prompt_tokens
    } else {
        prompt_estimate
    };

    Ok(Completion {
        text: state.text,
        thinking: state.thinking,
        prompt_tokens,
        output_tokens,
        tokens_per_second,
    })
}

/// Accumulated state for one streaming completion.
#[derive(Default)]
struct StreamState {
    text: String,
    thinking: String,
    prompt_tokens: u64,
    output_tokens: u64,
    eval_duration: u64,
    predicted_per_second: f64,
    done: bool,
}

/// Applies one NDJSON line from Ollama's native `/api/chat` stream.
fn apply_ollama_line<F>(
    line: &str,
    state: &mut StreamState,
    emit: &mut F,
) -> Result<bool, String>
where
    F: FnMut(StreamChunk),
{
    let value: Value = serde_json::from_str(line)
        .map_err(|error| format!("Ollama returned invalid JSON: {error}"))?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Err(format!("Ollama: {error}"));
    }

    if let Some(message) = value.get("message") {
        if let Some(thinking) = message.get("thinking").and_then(Value::as_str) {
            if !thinking.is_empty() {
                state.thinking.push_str(thinking);
                emit(StreamChunk::Thinking(thinking.to_owned()));
            }
        }
        if let Some(content) = message.get("content").and_then(Value::as_str) {
            if !content.is_empty() {
                state.text.push_str(content);
                emit(StreamChunk::Text(content.to_owned()));
            }
        }
        if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
            let before = state.text.len();
            append_tool_calls(&mut state.text, calls);
            let appended = state.text.get(before..).unwrap_or("").to_owned();
            if !appended.is_empty() {
                emit(StreamChunk::Text(appended));
            }
        }
    }

    if let Some(count) = value.get("prompt_eval_count").and_then(Value::as_u64) {
        state.prompt_tokens = count;
    }
    if let Some(count) = value.get("eval_count").and_then(Value::as_u64) {
        state.output_tokens = count;
    }
    if let Some(duration) = value.get("eval_duration").and_then(Value::as_u64) {
        state.eval_duration = duration;
    }
    if value.get("done").and_then(Value::as_bool).unwrap_or(false) {
        state.done = true;
    }
    Ok(state.done)
}

/// Applies one SSE line from an OpenAI-compatible `/v1/chat/completions` stream.
fn apply_llamacpp_line<F>(
    line: &str,
    state: &mut StreamState,
    emit: &mut F,
) -> Result<bool, String>
where
    F: FnMut(StreamChunk),
{
    let payload = line.trim();
    let payload = payload.strip_prefix("data:").map(str::trim).unwrap_or(payload);
    if payload.is_empty() {
        return Ok(false);
    }
    if payload == "[DONE]" {
        state.done = true;
        return Ok(true);
    }
    if !payload.starts_with('{') && !payload.starts_with('[') {
        // Ignore SSE comments, `event:` lines and keep-alive pings.
        return Ok(false);
    }

    let value: Value = serde_json::from_str(payload)
        .map_err(|error| format!("llama.cpp returned invalid JSON: {error}"))?;
    if let Some(error) = value.get("error").and_then(|error| {
        error
            .get("message")
            .or_else(|| error.as_str().map(|_| error))
            .and_then(Value::as_str)
    }) {
        return Err(format!("llama.cpp: {error}"));
    }

    if let Some(choice) = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|choices| choices.first())
    {
        if let Some(delta) = choice.get("delta") {
            if let Some(thinking) = delta.get("reasoning_content").and_then(Value::as_str) {
                if !thinking.is_empty() {
                    state.thinking.push_str(thinking);
                    emit(StreamChunk::Thinking(thinking.to_owned()));
                }
            }
            if let Some(content) = delta.get("content").and_then(Value::as_str) {
                if !content.is_empty() {
                    state.text.push_str(content);
                    emit(StreamChunk::Text(content.to_owned()));
                }
            }
        }
        // Servers or proxies that answer without streaming still send `message`.
        if let Some(message) = choice.get("message") {
            if let Some(content) = message.get("content").and_then(Value::as_str) {
                if !content.is_empty() {
                    state.text.push_str(content);
                    emit(StreamChunk::Text(content.to_owned()));
                }
            }
            if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
                let before = state.text.len();
                append_tool_calls(&mut state.text, calls);
                let appended = state.text.get(before..).unwrap_or("").to_owned();
                if !appended.is_empty() {
                    emit(StreamChunk::Text(appended));
                }
            }
        }
    }

    if let Some(usage) = value.get("usage") {
        if let Some(count) = usage.get("prompt_tokens").and_then(Value::as_u64) {
            state.prompt_tokens = count;
        }
        if let Some(count) = usage.get("completion_tokens").and_then(Value::as_u64) {
            state.output_tokens = count;
        }
    }
    if let Some(speed) = value
        .pointer("/timings/predicted_per_second")
        .and_then(Value::as_f64)
        .filter(|speed| *speed > 0.0)
    {
        state.predicted_per_second = speed;
    }
    if value.get("done").and_then(Value::as_bool).unwrap_or(false) {
        state.done = true;
    }
    Ok(state.done)
}

/// Appends every backend tool call as a fenced JSON block the tool parser reads.
fn append_tool_calls(text: &mut String, calls: &[Value]) {
    for call in calls {
        text.push_str("\n```json\n");
        text.push_str(&call.to_string());
        text.push_str("\n```\n");
    }
}

/// Rough byte-independent token estimate used when a backend omits usage.
fn estimate_tokens(text: &str) -> u64 {
    (text.chars().count() / 4).max(1) as u64
}

/// Minimal `http://host:port` endpoint.
struct Endpoint {
    host: String,
    port: u16,
}

impl Endpoint {
    fn parse(raw: &str) -> Result<Self, String> {
        let rest = raw
            .strip_prefix("http://")
            .or_else(|| raw.strip_prefix("https://"))
            .ok_or_else(|| format!("Unsupported backend endpoint: {raw}"))?;
        let authority = rest.split('/').next().unwrap_or(rest);
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !host.is_empty() => (
                host.to_owned(),
                port.parse::<u16>()
                    .map_err(|error| format!("Invalid backend port: {error}"))?,
            ),
            _ => (authority.to_owned(), 80),
        };
        if host.is_empty() {
            return Err(format!("Invalid backend endpoint: {raw}"));
        }
        Ok(Self { host, port })
    }

    /// Sends one streaming POST request and forwards every finished line.
    ///
    /// The line callback returns `true` to end the stream, which is how
    /// Ollama's `"done": true` and SSE's `[DONE]` stop the request early.
    fn post_stream<F>(
        &self,
        path: &str,
        body: &str,
        accept: &str,
        mut on_line: F,
    ) -> Result<(), String>
    where
        F: FnMut(&str) -> Result<bool, String>,
    {
        let address = format!("{}:{}", self.host, self.port);
        let socket = address
            .to_socket_addrs()
            .map_err(|error| format!("Could not resolve {address}: {error}"))?
            .next()
            .ok_or_else(|| format!("Could not resolve {address}"))?;
        let mut stream =
            TcpStream::connect_timeout(&socket, Duration::from_millis(CONNECT_TIMEOUT_MS))
                .map_err(|error| format!("Could not connect to {address}: {error}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(READ_TIMEOUT_MS)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(READ_TIMEOUT_MS)));

        let request = format!(
            "POST {path} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nAccept: {accept}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            self.host,
            body.len(),
            body
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|error| format!("Could not send the completion request: {error}"))?;

        let mut scratch = [0u8; 8192];
        let mut header_bytes = Vec::new();
        let header_end = loop {
            let read = stream
                .read(&mut scratch)
                .map_err(|error| format!("Could not read the completion stream: {error}"))?;
            if read == 0 {
                return Err(
                    "The backend closed the stream before sending HTTP headers.".to_owned()
                );
            }
            header_bytes.extend_from_slice(&scratch[..read]);
            if let Some(position) = find_bytes(&header_bytes, b"\r\n\r\n") {
                break position;
            }
            if header_bytes.len() > MAX_HEADER_BYTES {
                return Err("The backend sent an invalid HTTP header block.".to_owned());
            }
        };

        let headers = String::from_utf8_lossy(&header_bytes[..header_end]).into_owned();
        let status = headers
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .unwrap_or("000");
        if status != "200" && status != "201" {
            return Err(format!("Backend returned HTTP {status}."));
        }
        let chunked = headers
            .to_ascii_lowercase()
            .contains("transfer-encoding: chunked");

        let mut decoder = ChunkedBody::new();
        let mut line_buffer = String::new();
        if decode_body_stream(
            chunked,
            &mut decoder,
            &mut line_buffer,
            &header_bytes[header_end + 4..],
            &mut on_line,
        )? {
            return Ok(());
        }

        if !(chunked && decoder.finished) {
            loop {
                let read = stream
                    .read(&mut scratch)
                    .map_err(|error| format!("Could not read the completion stream: {error}"))?;
                if read == 0 {
                    break;
                }
                if decode_body_stream(
                    chunked,
                    &mut decoder,
                    &mut line_buffer,
                    &scratch[..read],
                    &mut on_line,
                )? {
                    break;
                }
                if chunked && decoder.finished {
                    break;
                }
            }
        }
        let tail = line_buffer.trim();
        if !tail.is_empty() && on_line(tail)? {
            return Ok(());
        }
        Ok(())
    }
}

/// Decodes one raw body slice, then forwards every completed newline-terminated
/// line. Chunked framing is removed on the fly so long streams stay incremental.
/// Returns `true` when the line callback asked to stop the stream.
fn decode_body_stream<F>(
    chunked: bool,
    decoder: &mut ChunkedBody,
    line_buffer: &mut String,
    bytes: &[u8],
    on_line: &mut F,
) -> Result<bool, String>
where
    F: FnMut(&str) -> Result<bool, String>,
{
    let decoded = if chunked {
        let mut decoded = Vec::new();
        decoder.push(bytes, &mut decoded);
        decoded
    } else {
        bytes.to_vec()
    };
    line_buffer.push_str(&String::from_utf8_lossy(&decoded));
    while let Some(position) = line_buffer.find('\n') {
        let line = line_buffer[..position]
            .trim_end_matches('\r')
            .to_owned();
        line_buffer.drain(..position + 1);
        if line.trim().is_empty() {
            continue;
        }
        if on_line(&line)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Incremental HTTP `Transfer-Encoding: chunked` decoder.
struct ChunkedBody {
    raw: Vec<u8>,
    remaining: usize,
    finished: bool,
}

impl ChunkedBody {
    fn new() -> Self {
        Self {
            raw: Vec::new(),
            remaining: 0,
            finished: false,
        }
    }

    /// Feeds raw chunked bytes and appends the decoded payload to `output`.
    fn push(&mut self, bytes: &[u8], output: &mut Vec<u8>) {
        if self.finished {
            return;
        }
        self.raw.extend_from_slice(bytes);
        loop {
            if self.remaining == 0 {
                // A chunk terminator can arrive split across reads: wait for it.
                if self.raw == b"\r" {
                    break;
                }
                while self.raw.starts_with(b"\r\n") {
                    self.raw.drain(..2);
                }
                let Some(position) = find_bytes(&self.raw, b"\r\n") else {
                    break;
                };
                let header = String::from_utf8_lossy(&self.raw[..position]).into_owned();
                let size_field = header.split(';').next().unwrap_or("").trim().to_owned();
                let Ok(size) = usize::from_str_radix(&size_field, 16) else {
                    self.finished = true;
                    self.raw.clear();
                    break;
                };
                self.raw.drain(..position + 2);
                if size == 0 {
                    self.finished = true;
                    self.raw.clear();
                    break;
                }
                self.remaining = size;
                continue;
            }

            if self.raw.is_empty() {
                break;
            }
            let take = self.remaining.min(self.raw.len());
            output.extend_from_slice(&self.raw[..take]);
            self.raw.drain(..take);
            self.remaining -= take;
            if self.remaining == 0 && self.raw.len() >= 2 && &self.raw[..2] == b"\r\n" {
                self.raw.drain(..2);
            }
        }
    }
}

/// Finds the first occurrence of `needle` inside `haystack`.
fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}
