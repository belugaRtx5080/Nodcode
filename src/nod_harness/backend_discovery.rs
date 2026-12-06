#![allow(dead_code)]

// Non-blocking discovery of local inference backends.
//
// A single worker thread probes Ollama and the usual llama.cpp ports while the
// UI keeps rendering. Results arrive through a channel and are merged into the
// model list on the next `poll`. No HTTP crate is required: the probes are plain
// HTTP/1.1 requests to loopback addresses.
use std::collections::HashSet;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::modules::fmt_num::fmt_bytes;
use super::gguf_meta::LLAMA_PORT;

/// Ollama API host.
const OLLAMA_HOST: &str = "127.0.0.1";
/// Ollama API port.
const OLLAMA_PORT: u16 = 11434;
/// llama.cpp ports probed when Ollama is not running.
const LLAMA_PORTS: [u16; 2] = [8080, LLAMA_PORT];
/// Connect timeout per probe.
const CONNECT_TIMEOUT_MS: u64 = 450;
/// Read timeout per probe.
const READ_TIMEOUT_MS: u64 = 700;

/// Local backend family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackendKind {
    Ollama,
    LlamaCpp,
}

impl BackendKind {
    pub fn label(self) -> &'static str {
        match self {
            BackendKind::Ollama => "Ollama",
            BackendKind::LlamaCpp => "llama.cpp",
        }
    }
}

/// Per-model editor state, persisted by the caller when needed.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelSettings {
    pub system_prompt: String,
    pub temperature: f32,
    /// Maximum number of tokens generated per completion.
    pub max_tokens: u64,
    pub context_limit: u64,
    /// Virtual input price per 1M tokens.
    pub input_price_per_million: f64,
    /// Virtual cached-input price per 1M tokens.
    pub cached_price_per_million: f64,
    /// Virtual output price per 1M tokens.
    pub output_price_per_million: f64,
}

impl Default for ModelSettings {
    fn default() -> Self {
        Self {
            system_prompt: "You are NodHarness, a concise coding assistant inside NodCode.".to_owned(),
            temperature: 0.4,
            max_tokens: 4_096,
            context_limit: 16_384,
            input_price_per_million: 0.0,
            cached_price_per_million: 0.0,
            output_price_per_million: 0.0,
        }
    }
}

impl ModelSettings {
    /// Simulated cost for one completion, using virtual per-1M pricing.
    pub fn estimate_cost(&self, prompt_tokens: u64, cached_tokens: u64, output_tokens: u64) -> f64 {
        let cached = cached_tokens.min(prompt_tokens);
        let fresh = prompt_tokens.saturating_sub(cached);
        let input = fresh as f64 * self.input_price_per_million;
        let reuse = cached as f64 * self.cached_price_per_million;
        let output = output_tokens as f64 * self.output_price_per_million;
        (input + reuse + output) / 1_000_000.0
    }
}

/// One model exposed by a local backend.
#[derive(Clone, Debug)]
pub struct ModelConfig {
    pub name: String,
    pub backend: BackendKind,
    pub endpoint: String,
    pub size_bytes: u64,
    pub settings: ModelSettings,
}

impl ModelConfig {
    /// Secondary line for model lists.
    pub fn subtitle(&self) -> String {
        if self.size_bytes == 0 {
            self.backend.label().to_owned()
        } else {
            format!("{} - {}", self.backend.label(), fmt_bytes(self.size_bytes))
        }
    }
}

/// Background discovery handle owned by the harness.
pub struct Discovery {
    pub models: Vec<ModelConfig>,
    pub finished: bool,
    receiver: Option<Receiver<Vec<ModelConfig>>>,
}

impl Discovery {
    /// Starts probing in the background and returns immediately.
    pub fn start() -> Self {
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let mut models = discover_ollama();
            for port in LLAMA_PORTS {
                models.extend(discover_llamacpp(port));
            }
            let _ = sender.send(models);
        });
        Self {
            models: Vec::new(),
            finished: false,
            receiver: Some(receiver),
        }
    }

    /// True while the worker thread is still probing.
    pub fn busy(&self) -> bool {
        self.receiver.is_some()
    }

    /// Non-blocking poll. Returns true when a fresh result was merged.
    pub fn poll(&mut self) -> bool {
        let Some(receiver) = self.receiver.as_ref() else {
            return false;
        };
        match receiver.try_recv() {
            Ok(models) => {
                self.models = models;
                self.finished = true;
                self.receiver = None;
                true
            }
            Err(TryRecvError::Empty) => false,
            Err(TryRecvError::Disconnected) => {
                self.finished = true;
                self.receiver = None;
                true
            }
        }
    }
}

fn discover_ollama() -> Vec<ModelConfig> {
    let Some(body) = http_get(OLLAMA_HOST, OLLAMA_PORT, "/api/tags") else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&body) else {
        return Vec::new();
    };
    let Some(entries) = value.get("models").and_then(Value::as_array) else {
        return Vec::new();
    };
    let endpoint = format!("http://{OLLAMA_HOST}:{OLLAMA_PORT}");
    let mut models = Vec::new();
    for entry in entries {
        let Some(name) = entry
            .get("name")
            .or_else(|| entry.get("model"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let size_bytes = entry.get("size").and_then(Value::as_u64).unwrap_or(0);
        models.push(ModelConfig {
            name: name.to_owned(),
            backend: BackendKind::Ollama,
            endpoint: endpoint.clone(),
            size_bytes,
            settings: ModelSettings::default(),
        });
    }
    models
}

fn discover_llamacpp(port: u16) -> Vec<ModelConfig> {
    let Some(body) = http_get("127.0.0.1", port, "/v1/models") else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&body) else {
        return Vec::new();
    };
    let entries = value
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| value.get("models").and_then(Value::as_array));
    let Some(entries) = entries else {
        return Vec::new();
    };
    let endpoint = format!("http://127.0.0.1:{port}");
    let mut models = Vec::new();
    let mut seen = HashSet::new();
    for entry in entries {
        let Some(name) = entry
            .get("id")
            .or_else(|| entry.get("name"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        if !seen.insert(name.to_owned()) {
            continue;
        }
        models.push(ModelConfig {
            name: name.to_owned(),
            backend: BackendKind::LlamaCpp,
            endpoint: endpoint.clone(),
            size_bytes: 0,
            settings: ModelSettings::default(),
        });
    }
    models
}

fn http_get(host: &str, port: u16, path: &str) -> Option<String> {
    let address = format!("{host}:{port}");
    let socket = address.to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&socket, Duration::from_millis(CONNECT_TIMEOUT_MS))
        .ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(READ_TIMEOUT_MS)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(CONNECT_TIMEOUT_MS)));

    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}:{port}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).ok()?;

    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let (headers, body) = text.split_once("\r\n\r\n")?;
    let status = headers.lines().next()?.split_whitespace().nth(1)?;
    if status != "200" && status != "201" {
        return None;
    }

    let lower = headers.to_ascii_lowercase();
    if lower.contains("transfer-encoding: chunked") {
        return decode_chunked(body);
    }
    if let Some(length) = content_length(headers) {
        let limit = length.min(body.len());
        return Some(body[..limit].to_owned());
    }
    Some(body.to_owned())
}

fn content_length(headers: &str) -> Option<usize> {
    for line in headers.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("content-length") {
            return value.trim().parse().ok();
        }
    }
    None
}

fn decode_chunked(body: &str) -> Option<String> {
    let mut decoded = String::new();
    let mut rest = body;
    loop {
        let (size_line, after_size) = rest.split_once("\r\n")?;
        let size = usize::from_str_radix(size_line.trim(), 16).ok()?;
        if size == 0 {
            break;
        }
        if after_size.len() < size {
            return None;
        }
        decoded.push_str(&after_size[..size]);
        rest = after_size
            .get(size..)?
            .strip_prefix("\r\n")
            .unwrap_or_else(|| after_size.get(size..).unwrap_or(""));
    }
    Some(decoded)
}
