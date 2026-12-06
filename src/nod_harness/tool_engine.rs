#![allow(dead_code)]

// Streaming reasoning parser and file tool engine.
//
// `<think>...</think>` reasoning is separated from visible text while chunks
// arrive. Tool calls are accepted as JSON or XML and executed directly against
// the editor buffer when the target file is open.
use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};
use walkdir::WalkDir;

use crate::modules::code_editor::CodeEditor;
use super::harness_db::{now_seconds, ToolTrace};

/// Supported tool names.
const TOOL_NAMES: [&str; 4] = ["read_file", "edit_file", "create_file", "list_files"];
/// Tool-call schema appended to the system prompt of Build and Goal modes only.
///
/// Chat and Plan deliberately run without this block so small local models
/// answer conversationally instead of truncating into a tool-call JSON shell.
const TOOL_SCHEMA_PROMPT: &str = "File tools are available in this mode. Use them only when a file change is required, emit at most one call per reply, and place it in a fenced json block:\n```json\n{\"tool\":\"read_file\",\"arguments\":{\"path\":\"src/main.rs\"}}\n```\nAvailable tools:\n- read_file {\"path\": string} reads one project file.\n- list_files {\"path\": string} lists project files.\n- edit_file {\"path\": string, \"old_string\": string, \"new_string\": string} replaces exact text.\n- create_file {\"path\": string, \"content\": string} creates or overwrites a file.\nPaths are relative to the project root. Never invent file contents you have not read.";

/// System-prompt fragment that teaches the file-call schema.
///
/// The harness appends it strictly for Build and Goal modes; Chat and Plan keep
/// a clean conversational prompt without forced tool-call JSON.
pub fn tool_schema_prompt() -> &'static str {
    TOOL_SCHEMA_PROMPT
}
/// Maximum tool output returned to the model.
const MAX_TOOL_OUTPUT: usize = 64 * 1024;
/// Maximum number of listed files.
const MAX_LISTED_FILES: usize = 400;

/// One parsed tool invocation.
#[derive(Clone, Debug)]
pub struct ToolCall {
    pub name: String,
    pub arguments: Value,
}

impl ToolCall {
    pub fn arg_str(&self, key: &str) -> Option<&str> {
        self.arguments.get(key).and_then(Value::as_str)
    }
}

/// In-memory snapshot of one file before a tool call modified it.
///
/// The snapshot travels with the executed `ToolTrace`, so every file-editing
/// tool card can offer a one-click rollback without a version database.
#[derive(Clone, Debug)]
pub struct FileBackup {
    /// Absolute path of the file that was touched.
    pub path: PathBuf,
    /// Exact content before the edit, or `None` when the file did not exist.
    pub previous_content: Option<String>,
    /// Unix timestamp of the snapshot in seconds.
    pub timestamp: u64,
}

/// Rough added / removed line counts between two file contents.
///
/// A shared prefix and suffix are skipped, so a one-line edit inside a large
/// file reports `1 / 1` instead of the whole file. Used by the goal pipeline.
pub fn line_delta(before: Option<&str>, after: &str) -> (u64, u64) {
    let new_lines: Vec<&str> = after.lines().collect();
    let Some(before) = before else {
        return (new_lines.len() as u64, 0);
    };
    let old_lines: Vec<&str> = before.lines().collect();
    let mut prefix = 0;
    while prefix < old_lines.len()
        && prefix < new_lines.len()
        && old_lines[prefix] == new_lines[prefix]
    {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old_lines.len().saturating_sub(prefix)
        && suffix < new_lines.len().saturating_sub(prefix)
        && old_lines[old_lines.len() - 1 - suffix] == new_lines[new_lines.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let removed = old_lines.len().saturating_sub(prefix + suffix);
    let added = new_lines.len().saturating_sub(prefix + suffix);
    (added as u64, removed as u64)
}

/// Parser event emitted while streaming.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StreamEvent {
    Thinking(String),
    Text(String),
}

/// Incremental `<think>` splitter for streamed completions.
pub struct StreamParser {
    pending: String,
    in_think: bool,
    finished: bool,
}

impl StreamParser {
    pub fn new() -> Self {
        Self {
            pending: String::new(),
            in_think: false,
            finished: false,
        }
    }

    pub fn is_thinking(&self) -> bool {
        self.in_think
    }

    pub fn push(&mut self, chunk: &str) -> Vec<StreamEvent> {
        if self.finished {
            return Vec::new();
        }
        self.pending.push_str(chunk);
        self.drain(false)
    }

    pub fn finish(&mut self) -> Vec<StreamEvent> {
        let events = self.drain(true);
        self.finished = true;
        events
    }

    fn drain(&mut self, final_chunk: bool) -> Vec<StreamEvent> {
        let mut events = Vec::new();
        loop {
            if self.pending.is_empty() {
                break;
            }
            if self.in_think {
                if let Some(position) = self.pending.find("</think") {
                    let content = self.pending[..position].to_owned();
                    let consumed = self.pending[position..]
                        .find('>')
                        .map(|offset| position + offset + 1)
                        .unwrap_or(self.pending.len());
                    self.pending.drain(..consumed);
                    self.in_think = false;
                    if !content.is_empty() {
                        events.push(StreamEvent::Thinking(content));
                    }
                    continue;
                }
                if final_chunk {
                    let content = std::mem::take(&mut self.pending);
                    if !content.is_empty() {
                        events.push(StreamEvent::Thinking(content));
                    }
                    break;
                }
                let keep = tag_tail(&self.pending, "</think");
                let split = self.pending.len().saturating_sub(keep);
                if split > 0 {
                    let content = self.pending[..split].to_owned();
                    self.pending.drain(..split);
                    if !content.is_empty() {
                        events.push(StreamEvent::Thinking(content));
                    }
                }
                break;
            }

            if let Some(position) = self.pending.find("<think") {
                match self.pending[position..].find('>') {
                    Some(offset) => {
                        let before = self.pending[..position].to_owned();
                        let consumed = position + offset + 1;
                        self.pending.drain(..consumed);
                        self.in_think = true;
                        if !before.is_empty() {
                            events.push(StreamEvent::Text(before));
                        }
                        continue;
                    }
                    None => {
                        let before = self.pending[..position].to_owned();
                        self.pending.drain(..position);
                        if !before.is_empty() {
                            events.push(StreamEvent::Text(before));
                        }
                        break;
                    }
                }
            }

            if final_chunk {
                let content = std::mem::take(&mut self.pending);
                if !content.is_empty() {
                    events.push(StreamEvent::Text(content));
                }
                break;
            }
            let keep = tag_tail(&self.pending, "<think");
            let split = self.pending.len().saturating_sub(keep);
            if split == 0 {
                break;
            }
            let content = self.pending[..split].to_owned();
            self.pending.drain(..split);
            if !content.is_empty() {
                events.push(StreamEvent::Text(content));
            }
            break;
        }
        events
    }
}

impl Default for StreamParser {
    fn default() -> Self {
        Self::new()
    }
}

fn tag_tail(haystack: &str, needle: &str) -> usize {
    for length in (1..needle.len()).rev() {
        if haystack.ends_with(&needle[..length]) {
            return length;
        }
    }
    0
}

/// Extracts every tool call from a completed assistant message.
pub fn extract_tool_calls(text: &str) -> Vec<ToolCall> {
    let mut calls = Vec::new();
    if let Some(call) = parse_tool_payload(text) {
        push_unique(&mut calls, call);
    }
    for block in fenced_blocks(text) {
        if let Some(call) = parse_tool_payload(block) {
            push_unique(&mut calls, call);
        }
    }
    for tag in [
        "tool_call",
        "tool",
        "read_file",
        "edit_file",
        "create_file",
        "list_files",
    ] {
        scan_tag(text, tag, &mut calls);
    }
    calls
}

fn push_unique(calls: &mut Vec<ToolCall>, call: ToolCall) {
    let key = format!("{}:{}", call.name, call.arguments);
    if calls
        .iter()
        .any(|existing| format!("{}:{}", existing.name, existing.arguments) == key)
    {
        return;
    }
    calls.push(call);
}

fn fenced_blocks(text: &str) -> Vec<&str> {
    let mut blocks = Vec::new();
    let mut cursor = 0;
    while let Some(relative) = text[cursor..].find("```") {
        let start = cursor + relative + 3;
        let Some(close_relative) = text[start..].find("```") else {
            break;
        };
        let block = &text[start..start + close_relative];
        let block = block
            .strip_prefix("json")
            .or_else(|| block.strip_prefix("tool"))
            .unwrap_or(block)
            .trim();
        if !block.is_empty() {
            blocks.push(block);
        }
        cursor = start + close_relative + 3;
    }
    blocks
}

fn scan_tag(text: &str, tag: &str, calls: &mut Vec<ToolCall>) {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut cursor = 0;
    while let Some(relative) = text[cursor..].find(&open) {
        let start = cursor + relative;
        let after = start + open.len();
        let next = text[after..].chars().next();
        let valid_boundary = matches!(next, Some(c) if c.is_whitespace() || c == '/' || c == '>');
        if !valid_boundary {
            cursor = after;
            continue;
        }
        let Some(close_relative) = text[after..].find('>') else {
            break;
        };
        let open_end = after + close_relative;
        let self_closing = text[after..open_end].trim_end().ends_with('/');
        let end = if self_closing {
            open_end + 1
        } else {
            text[open_end + 1..]
                .find(&close)
                .map(|offset| open_end + 1 + offset + close.len())
                .unwrap_or(open_end + 1)
        };
        let fragment = &text[start..end];
        if let Some(call) = parse_xml_tool(fragment) {
            push_unique(calls, call);
        }
        cursor = end.max(start + 1).min(text.len());
    }
}

fn parse_tool_payload(payload: &str) -> Option<ToolCall> {
    let trimmed = payload.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
            if let Some(call) = tool_from_json(&value) {
                return Some(call);
            }
        }
    }
    parse_xml_tool(trimmed)
}

fn tool_from_json(value: &Value) -> Option<ToolCall> {
    let object = value.as_object()?;
    let (name, arguments) = if let Some(function) = object.get("function").and_then(Value::as_object) {
        let name = function.get("name").and_then(Value::as_str)?;
        let arguments = function
            .get("arguments")
            .map(value_to_arguments)
            .unwrap_or_else(|| json!({}));
        (name, arguments)
    } else if let Some(name) = object
        .get("tool")
        .or_else(|| object.get("name"))
        .and_then(Value::as_str)
    {
        let arguments = object
            .get("arguments")
            .or_else(|| object.get("args"))
            .map(value_to_arguments)
            .unwrap_or_else(|| json!({}));
        (name, arguments)
    } else if object.len() == 1 {
        let (name, value) = object.iter().next()?;
        (name.as_str(), value_to_arguments(value))
    } else {
        return None;
    };
    if !is_tool_name(name) {
        return None;
    }
    Some(ToolCall {
        name: name.to_owned(),
        arguments,
    })
}

fn value_to_arguments(value: &Value) -> Value {
    match value {
        Value::Object(_) => value.clone(),
        Value::String(text) => serde_json::from_str(text).unwrap_or_else(|_| json!({ "content": text })),
        Value::Null => json!({}),
        other => json!({ "value": other.clone() }),
    }
}

fn parse_xml_tool(payload: &str) -> Option<ToolCall> {
    let trimmed = payload.trim();
    let inner = trimmed.strip_prefix('<')?;
    let name_end = inner
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')?;
    let tag = &inner[..name_end];
    let rest = &inner[name_end..];
    let open_end = rest.find('>')?;
    let attributes = &rest[..open_end];
    let self_closing = attributes.trim_end().ends_with('/');
    let body_start = name_end + open_end + 1;
    let body_and_close = &inner[body_start..];
    let body = if self_closing {
        ""
    } else {
        let close = format!("</{tag}>");
        match body_and_close.find(&close) {
            Some(index) => &body_and_close[..index],
            None => body_and_close,
        }
    };

    if tag == "tool" || tag == "tool_call" {
        let attributes = parse_attributes(attributes);
        let name = attributes.get("name").map(String::as_str)?;
        if !is_tool_name(name) {
            return None;
        }
        let mut arguments = json!({});
        if !body.trim().is_empty() {
            if let Ok(value) = serde_json::from_str::<Value>(body.trim()) {
                arguments = value_to_arguments(&value);
            }
        }
        if let Value::Object(map) = &mut arguments {
            for (key, value) in &attributes {
                if key != "name" {
                    map.insert(key.clone(), Value::String(value.clone()));
                }
            }
        }
        return Some(ToolCall {
            name: name.to_owned(),
            arguments,
        });
    }

    if !is_tool_name(tag) {
        return None;
    }
    let mut arguments = if body.trim().is_empty() {
        json!({})
    } else {
        serde_json::from_str::<Value>(body.trim())
            .ok()
            .map(|value| value_to_arguments(&value))
            .unwrap_or_else(|| json!({ "content": body.trim() }))
    };
    if let Value::Object(map) = &mut arguments {
        for (key, value) in parse_attributes(attributes) {
            map.insert(key, Value::String(value));
        }
    }
    Some(ToolCall {
        name: tag.to_owned(),
        arguments,
    })
}

fn parse_attributes(source: &str) -> HashMap<String, String> {
    let mut attributes = HashMap::new();
    let bytes = source.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        while index < bytes.len()
            && (bytes[index].is_ascii_whitespace() || bytes[index] == b'/')
        {
            index += 1;
        }
        let start = index;
        while index < bytes.len()
            && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_' || bytes[index] == b'-')
        {
            index += 1;
        }
        if start == index {
            index += 1;
            continue;
        }
        let key = source[start..index].to_owned();
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index < bytes.len() && bytes[index] == b'=' {
            index += 1;
            while index < bytes.len() && bytes[index].is_ascii_whitespace() {
                index += 1;
            }
            if index < bytes.len() && (bytes[index] == b'"' || bytes[index] == b'\'') {
                let quote = bytes[index];
                index += 1;
                let value_start = index;
                while index < bytes.len() && bytes[index] != quote {
                    index += 1;
                }
                attributes.insert(key, source[value_start..index].to_owned());
                if index < bytes.len() {
                    index += 1;
                }
            } else {
                let value_start = index;
                while index < bytes.len()
                    && !bytes[index].is_ascii_whitespace()
                    && bytes[index] != b'/'
                {
                    index += 1;
                }
                attributes.insert(key, source[value_start..index].to_owned());
            }
        } else {
            attributes.insert(key, String::new());
        }
    }
    attributes
}

fn is_tool_name(name: &str) -> bool {
    TOOL_NAMES.contains(&name)
}

/// Executes file tools inside one project root.
pub struct ToolEngine {
    pub root: PathBuf,
}

impl ToolEngine {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    /// Executes one tool call. Edits to the open file update the editor buffer.
    pub fn execute(&self, call: &ToolCall, editor: &mut CodeEditor) -> ToolTrace {
        let arguments = call.arguments.to_string();
        let outcome = match call.name.as_str() {
            "read_file" => self
                .read_file(call, editor)
                .map(|text| (text, false, None)),
            "edit_file" => self.edit_file(call, editor),
            "create_file" => self.create_file(call, editor),
            "list_files" => self
                .list_files(call)
                .map(|text| (text, false, None)),
            other => Err(format!("Unknown tool: {other}")),
        };
        match outcome {
            Ok((result, touched_editor, backup)) => {
                if touched_editor {
                    editor.dirty = true;
                }
                ToolTrace {
                    name: call.name.clone(),
                    arguments,
                    result,
                    ok: true,
                    backup,
                    reverted: false,
                }
            }
            Err(error) => ToolTrace {
                name: call.name.clone(),
                arguments,
                result: error,
                ok: false,
                backup: None,
                reverted: false,
            },
        }
    }

    fn read_file(&self, call: &ToolCall, editor: &CodeEditor) -> Result<String, String> {
        if let Some(path) = call.arg_str("path") {
            let path = self.resolve(path)?;
            let text = fs::read_to_string(&path)
                .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
            return Ok(truncate(text));
        }
        match editor.path.as_ref() {
            Some(_path) => Ok(truncate(editor.text.clone())),
            None => Err("read_file needs a path or an open editor file".to_owned()),
        }
    }

    fn edit_file(
        &self,
        call: &ToolCall,
        editor: &mut CodeEditor,
    ) -> Result<(String, bool, Option<FileBackup>), String> {
        let target = match call.arg_str("path") {
            Some(path) => Some(self.resolve(path)?),
            None => editor.path.clone(),
        };
        let Some(target) = target else {
            return Err("edit_file needs a path or an open editor file".to_owned());
        };

        if editor.path.as_deref() == Some(target.as_path()) {
            let previous = editor.text.clone();
            let next = apply_edit(&editor.text, call)?;
            let bytes = next.len();
            editor.set_text(next);
            let backup = FileBackup {
                path: target.clone(),
                previous_content: Some(previous),
                timestamp: now_seconds(),
            };
            return Ok((
                format!("Edited open file {} ({} bytes)", target.display(), bytes),
                true,
                Some(backup),
            ));
        }

        let before = fs::read_to_string(&target)
            .map_err(|error| format!("Could not read {}: {error}", target.display()))?;
        let next = apply_edit(&before, call)?;
        fs::write(&target, next.as_bytes())
            .map_err(|error| format!("Could not write {}: {error}", target.display()))?;
        let backup = FileBackup {
            path: target.clone(),
            previous_content: Some(before),
            timestamp: now_seconds(),
        };
        Ok((
            format!("Edited {} ({} bytes)", target.display(), next.len()),
            false,
            Some(backup),
        ))
    }

    fn create_file(
        &self,
        call: &ToolCall,
        editor: &mut CodeEditor,
    ) -> Result<(String, bool, Option<FileBackup>), String> {
        let raw = call
            .arg_str("path")
            .ok_or_else(|| "create_file needs a path".to_owned())?;
        let path = self.resolve(raw)?;
        let content = call
            .arg_str("content")
            .or_else(|| call.arg_str("text"))
            .unwrap_or("");
        let previous = fs::read_to_string(&path).ok();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|error| format!("Could not create {}: {error}", parent.display()))?;
        }
        fs::write(&path, content)
            .map_err(|error| format!("Could not write {}: {error}", path.display()))?;
        if editor.path.as_deref() == Some(path.as_path()) {
            editor.set_text(content.to_owned());
            editor.dirty = false;
        } else {
            editor.open(&path)?;
        }
        let backup = FileBackup {
            path: path.clone(),
            previous_content: previous,
            timestamp: now_seconds(),
        };
        Ok((
            format!("Created {} ({} bytes)", path.display(), content.len()),
            false,
            Some(backup),
        ))
    }

    fn list_files(&self, call: &ToolCall) -> Result<String, String> {
        let start = match call.arg_str("path") {
            Some(path) => self.resolve(path)?,
            None => self.root.clone(),
        };
        let mut lines = Vec::new();
        for entry in WalkDir::new(&start)
            .max_depth(4)
            .into_iter()
            .filter_entry(|entry| !is_skipped(entry.path()))
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_file())
            .take(MAX_LISTED_FILES)
        {
            let relative = entry
                .path()
                .strip_prefix(&self.root)
                .unwrap_or_else(|_| entry.path())
                .to_string_lossy()
                .replace('\\', "/");
            lines.push(relative);
        }
        lines.sort();
        if lines.is_empty() {
            Ok("No files found.".to_owned())
        } else {
            Ok(lines.join("\n"))
        }
    }

    fn resolve(&self, raw: &str) -> Result<PathBuf, String> {
        let candidate = Path::new(raw);
        if candidate.is_absolute() {
            if candidate.starts_with(&self.root) {
                return Ok(candidate.to_path_buf());
            }
            return Err("Path escapes the project root".to_owned());
        }
        let mut resolved = self.root.clone();
        for component in candidate.components() {
            match component {
                Component::Normal(part) => resolved.push(part),
                Component::CurDir => {}
                _ => return Err("Path escapes the project root".to_owned()),
            }
        }
        Ok(resolved)
    }
}

fn apply_edit(text: &str, call: &ToolCall) -> Result<String, String> {
    let old = call
        .arg_str("old_string")
        .or_else(|| call.arg_str("old"))
        .or_else(|| call.arg_str("find"));
    if let Some(old) = old {
        let new = call
            .arg_str("new_string")
            .or_else(|| call.arg_str("new"))
            .or_else(|| call.arg_str("replace"))
            .unwrap_or("");
        let Some(position) = text.find(old) else {
            return Err("old_string was not found in the target file".to_owned());
        };
        let mut result = String::with_capacity(text.len() + new.len());
        result.push_str(&text[..position]);
        result.push_str(new);
        result.push_str(&text[position + old.len()..]);
        return Ok(result);
    }
    if let Some(content) = call.arg_str("content").or_else(|| call.arg_str("text")) {
        return Ok(content.to_owned());
    }
    Err("edit_file needs content or old_string/new_string".to_owned())
}

fn is_skipped(path: &Path) -> bool {
    path.components().any(|component| match component {
        Component::Normal(name) => matches!(
            name.to_str(),
            Some(".git" | "target" | ".nodcode" | "node_modules")
        ),
        _ => false,
    })
}

fn truncate(mut text: String) -> String {
    if text.len() <= MAX_TOOL_OUTPUT {
        return text;
    }
    let mut boundary = MAX_TOOL_OUTPUT;
    while boundary > 0 && !text.is_char_boundary(boundary) {
        boundary -= 1;
    }
    text.truncate(boundary);
    text.push_str("\n... output truncated");
    text
}
