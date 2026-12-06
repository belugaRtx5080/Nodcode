// Android WebView runner adapter and the pure-Rust WebAssembly fallback.
//
// On desktop every preview starts a native compiler or a local host server.
// Android has neither `clang++` nor `rustc`, so a `.wasm` artifact becomes the
// portable execution lane. The bridge below normalizes the JavaScript
// `console.log` / `alert()` callbacks posted by the WebView, and the fallback
// parser executes a small, dependency-free WebAssembly subset in process.
use std::path::Path;
use std::process::Command;

use crate::modules::storage::Language;

/// One event posted by the Android WebView JavaScript bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BridgeEvent {
    /// A `console.log` / `info` / `warn` / `error` call.
    Console { level: String, message: String },
    /// A blocking `alert()` call intercepted by the bridge.
    Alert(String),
}

/// Adapter that turns WebView callbacks into typed console events.
#[derive(Default)]
pub struct WebviewBridge {
    events: Vec<BridgeEvent>,
}

impl WebviewBridge {
    /// Creates an empty bridge.
    pub fn new() -> Self {
        Self::default()
    }

    /// Parses one `window.nodcodeBridge.postMessage` JSON payload.
    pub fn ingest(&mut self, payload: &str) -> bool {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(payload) else {
            return false;
        };
        let kind = value
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        match kind {
            "console" => {
                let level = value
                    .get("level")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("log")
                    .to_owned();
                let message = value
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                self.events.push(BridgeEvent::Console { level, message });
                true
            }
            "alert" => {
                let message = value
                    .get("message")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                self.events.push(BridgeEvent::Alert(message));
                true
            }
            _ => false,
        }
    }

    /// Drains every queued event into the caller's console panel.
    pub fn drain(&mut self) -> Vec<BridgeEvent> {
        std::mem::take(&mut self.events)
    }

    /// Number of events waiting to be drained.
    pub fn pending(&self) -> usize {
        self.events.len()
    }
}

/// JavaScript injected into every Android WebView preview.
pub const BRIDGE_SCRIPT: &str = r#"
(function () {
  if (window.nodcodeBridge) { return; }
  function post(payload) {
    try { window.nodcodeBridge.postMessage(JSON.stringify(payload)); } catch (error) {}
  }
  var nativeLog = console.log.bind(console);
  ["log", "info", "warn", "error"].forEach(function (level) {
    console[level] = function () {
      var parts = Array.prototype.slice.call(arguments).map(String);
      post({ type: "console", level: level, message: parts.join(" ") });
      nativeLog.apply(console, arguments);
    };
  });
  window.alert = function (message) {
    post({ type: "alert", message: String(message) });
  };
})();
"#;

/// Which execution lane a preview can use on the current target.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewEngine {
    /// Native compiler or local interpreter available.
    Native,
    /// Fall back to the in-process Wasm subset.
    Wasm,
    /// Nothing can run the artifact.
    Unavailable,
}

/// Chooses the preview lane for one source file.
pub fn preview_engine(language: Language) -> PreviewEngine {
    if native_compiler_available(language) {
        PreviewEngine::Native
    } else if matches!(
        language,
        Language::Rust | Language::Cpp | Language::C | Language::WebAssembly
    ) {
        PreviewEngine::Wasm
    } else {
        PreviewEngine::Unavailable
    }
}

/// True when the host can compile the language natively.
pub fn native_compiler_available(language: Language) -> bool {
    if cfg!(target_os = "android") {
        return false;
    }
    let probes: &[&str] = match language {
        Language::Rust => &["rustc"],
        Language::Cpp | Language::C => &["clang++", "clang", "g++", "gcc"],
        Language::Go => &["go"],
        _ => &[],
    };
    probes.iter().any(|program| command_exists(program))
}

fn command_exists(program: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {program} >/dev/null 2>&1"))
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Result of one pure-Rust fallback run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmRun {
    /// Exported function that was invoked.
    pub entry: String,
    /// Every exported symbol name in declaration order.
    pub exports: Vec<String>,
    /// The first result value, if the entry function returns one.
    pub result: Option<u64>,
}

/// Executes a `.wasm` module with the pure-Rust fallback.
pub fn run_wasm_fallback(path: &Path) -> Result<WasmRun, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("Could not read {}: {error}", path.display()))?;
    let module = WasmModule::parse(&bytes)?;
    let entry = module
        .exports
        .iter()
        .find(|export| export.kind == 0 && matches!(export.name.as_str(), "_start" | "main" | "run"))
        .or_else(|| module.exports.iter().find(|export| export.kind == 0))
        .ok_or_else(|| "The module exports no function to execute".to_owned())?;
    let args = vec![0u64; module.func_params(entry.index)];
    let result = module.invoke(entry.index, &args, 0)?;
    Ok(WasmRun {
        entry: entry.name.clone(),
        exports: module.exports.iter().map(|export| export.name.clone()).collect(),
        result,
    })
}

/// One function signature in the type section.
struct FuncType {
    params: Vec<u8>,
    results: Vec<u8>,
}

/// One export entry.
struct Export {
    name: String,
    kind: u8,
    index: u32,
}

/// One defined function body.
struct Function {
    type_index: u32,
    local_count: usize,
    code: Vec<u8>,
}

/// Minimal WebAssembly module: type, function, export and code sections.
struct WasmModule {
    types: Vec<FuncType>,
    funcs: Vec<Function>,
    exports: Vec<Export>,
}

impl WasmModule {
    fn parse(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 8 || &bytes[..4] != b"\0asm" {
            return Err("Not a WebAssembly module".to_owned());
        }
        let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
        if version != 1 {
            return Err(format!("Unsupported WebAssembly version {version}"));
        }

        let mut module = Self {
            types: Vec::new(),
            funcs: Vec::new(),
            exports: Vec::new(),
        };
        let mut function_types: Vec<u32> = Vec::new();
        let mut cursor = 8usize;
        while cursor < bytes.len() {
            let id = read_u8(bytes, &mut cursor)?;
            let size = read_u32(bytes, &mut cursor)? as usize;
            let end = cursor
                .checked_add(size)
                .filter(|end| *end <= bytes.len())
                .ok_or_else(|| "Truncated WebAssembly section".to_owned())?;
            let section = &bytes[cursor..end];
            let mut local = 0usize;
            match id {
                1 => parse_types(section, &mut local, &mut module.types)?,
                2 => {
                    let count = read_u32(section, &mut local)?;
                    if count > 0 {
                        return Err(
                            "Imported functions are not supported by the pure-Rust fallback"
                                .to_owned(),
                        );
                    }
                }
                3 => {
                    let count = read_u32(section, &mut local)?;
                    for _ in 0..count {
                        function_types.push(read_u32(section, &mut local)?);
                    }
                }
                7 => parse_exports(section, &mut local, &mut module.exports)?,
                10 => parse_code(section, &mut local, &function_types, &mut module.funcs)?,
                _ => {}
            }
            cursor = end;
        }
        Ok(module)
    }

    fn func_params(&self, index: u32) -> usize {
        self.funcs
            .get(index as usize)
            .and_then(|function| self.types.get(function.type_index as usize))
            .map(|ty| ty.params.len())
            .unwrap_or(0)
    }

    fn invoke(&self, func_index: u32, args: &[u64], depth: usize) -> Result<Option<u64>, String> {
        if depth > 64 {
            return Err("Wasm call depth exceeded".to_owned());
        }
        let function = self
            .funcs
            .get(func_index as usize)
            .ok_or_else(|| format!("Unknown function index {func_index}"))?;
        let ty = self
            .types
            .get(function.type_index as usize)
            .ok_or_else(|| format!("Unknown type index {}", function.type_index))?;
        if args.len() != ty.params.len() {
            return Err(format!(
                "Function expects {} arguments, received {}",
                ty.params.len(),
                args.len()
            ));
        }

        let mut locals = Vec::with_capacity(ty.params.len() + function.local_count);
        locals.extend_from_slice(args);
        locals.extend(std::iter::repeat(0u64).take(function.local_count));
        let mut stack: Vec<u64> = Vec::new();
        let mut cursor = 0usize;
        while cursor < function.code.len() {
            let opcode = read_u8(&function.code, &mut cursor)?;
            match opcode {
                0x00 => return Err("Wasm `unreachable` executed".to_owned()),
                0x01 => {}
                0x0b => break,
                0x0f => {
                    return Ok(if ty.results.is_empty() {
                        None
                    } else {
                        Some(pop(&mut stack)?)
                    });
                }
                0x10 => {
                    let index = read_u32(&function.code, &mut cursor)?;
                    let callee = self
                        .funcs
                        .get(index as usize)
                        .and_then(|callee| self.types.get(callee.type_index as usize))
                        .ok_or_else(|| format!("Unknown call target {index}"))?;
                    let mut call_args = Vec::with_capacity(callee.params.len());
                    for _ in 0..callee.params.len() {
                        call_args.push(pop(&mut stack)?);
                    }
                    call_args.reverse();
                    let params = callee.params.len();
                    let returns = !callee.results.is_empty();
                    let result = self.invoke(index, &call_args, depth + 1)?;
                    debug_assert_eq!(call_args.len(), params);
                    if returns {
                        stack.push(result.unwrap_or(0));
                    }
                }
                0x1a => {
                    pop(&mut stack)?;
                }
                0x20 => {
                    let index = read_u32(&function.code, &mut cursor)? as usize;
                    stack.push(
                        *locals
                            .get(index)
                            .ok_or_else(|| format!("Unknown local {index}"))?,
                    );
                }
                0x21 => {
                    let index = read_u32(&function.code, &mut cursor)? as usize;
                    let value = pop(&mut stack)?;
                    *locals
                        .get_mut(index)
                        .ok_or_else(|| format!("Unknown local {index}"))? = value;
                }
                0x22 => {
                    let index = read_u32(&function.code, &mut cursor)? as usize;
                    let value = *stack
                        .last()
                        .ok_or_else(|| "Wasm operand stack underflow".to_owned())?;
                    *locals
                        .get_mut(index)
                        .ok_or_else(|| format!("Unknown local {index}"))? = value;
                }
                0x41 => {
                    let value = read_i32(&function.code, &mut cursor)?;
                    stack.push(value as i64 as u64);
                }
                0x42 => {
                    let value = read_i64(&function.code, &mut cursor)?;
                    stack.push(value as u64);
                }
                0x43 => {
                    let raw = read_bytes(&function.code, &mut cursor, 4)?;
                    let value = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
                    stack.push(value as u64);
                }
                0x44 => {
                    let raw = read_bytes(&function.code, &mut cursor, 8)?;
                    let value = u64::from_le_bytes([
                        raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
                    ]);
                    stack.push(value);
                }
                0x45 => {
                    let value = pop(&mut stack)? as u32;
                    stack.push((value == 0) as u64);
                }
                0x46 => compare_i32(&mut stack, |a, b| a == b)?,
                0x47 => compare_i32(&mut stack, |a, b| a != b)?,
                0x48 => compare_i32(&mut stack, |a, b| a < b)?,
                0x49 => compare_i32(&mut stack, |a, b| (a as u32) < (b as u32))?,
                0x4a => compare_i32(&mut stack, |a, b| a > b)?,
                0x4b => compare_i32(&mut stack, |a, b| (a as u32) > (b as u32))?,
                0x4c => compare_i32(&mut stack, |a, b| a <= b)?,
                0x4d => compare_i32(&mut stack, |a, b| (a as u32) <= (b as u32))?,
                0x4e => compare_i32(&mut stack, |a, b| a >= b)?,
                0x4f => compare_i32(&mut stack, |a, b| (a as u32) >= (b as u32))?,
                0x50 => {
                    let value = pop(&mut stack)?;
                    stack.push((value == 0) as u64);
                }
                0x51 => compare_i64(&mut stack, |a, b| a == b)?,
                0x52 => compare_i64(&mut stack, |a, b| a != b)?,
                0x53 => compare_i64(&mut stack, |a, b| a < b)?,
                0x54 => compare_i64(&mut stack, |a, b| (a as u64) < (b as u64))?,
                0x55 => compare_i64(&mut stack, |a, b| a > b)?,
                0x56 => compare_i64(&mut stack, |a, b| (a as u64) > (b as u64))?,
                0x57 => compare_i64(&mut stack, |a, b| a <= b)?,
                0x58 => compare_i64(&mut stack, |a, b| (a as u64) <= (b as u64))?,
                0x59 => compare_i64(&mut stack, |a, b| a >= b)?,
                0x5a => compare_i64(&mut stack, |a, b| (a as u64) >= (b as u64))?,
                0x6a..=0x78 => i32_arithmetic(&mut stack, opcode)?,
                0x7c..=0x8a => i64_arithmetic(&mut stack, opcode)?,
                0x92..=0x95 => f32_arithmetic(&mut stack, opcode)?,
                0xa0..=0xa3 => f64_arithmetic(&mut stack, opcode)?,
                _ => {
                    return Err(format!(
                        "Unsupported opcode 0x{opcode:02x} in the pure-Rust Wasm fallback"
                    ));
                }
            }
        }
        Ok(if ty.results.is_empty() {
            None
        } else {
            stack.pop()
        })
    }
}

fn parse_types(
    section: &[u8],
    cursor: &mut usize,
    types: &mut Vec<FuncType>,
) -> Result<(), String> {
    let count = read_u32(section, cursor)?;
    for _ in 0..count {
        let form = read_u8(section, cursor)?;
        if form != 0x60 {
            return Err(format!("Unsupported function type form 0x{form:02x}"));
        }
        let params = read_valtypes(section, cursor)?;
        let results = read_valtypes(section, cursor)?;
        types.push(FuncType { params, results });
    }
    Ok(())
}

fn parse_exports(
    section: &[u8],
    cursor: &mut usize,
    exports: &mut Vec<Export>,
) -> Result<(), String> {
    let count = read_u32(section, cursor)?;
    for _ in 0..count {
        let name = read_name(section, cursor)?;
        let kind = read_u8(section, cursor)?;
        let index = read_u32(section, cursor)?;
        exports.push(Export { name, kind, index });
    }
    Ok(())
}

fn parse_code(
    section: &[u8],
    cursor: &mut usize,
    function_types: &[u32],
    funcs: &mut Vec<Function>,
) -> Result<(), String> {
    let count = read_u32(section, cursor)? as usize;
    for _ in 0..count {
        let size = read_u32(section, cursor)? as usize;
        let end = cursor
            .checked_add(size)
            .filter(|end| *end <= section.len())
            .ok_or_else(|| "Truncated WebAssembly function body".to_owned())?;
        let body = &section[*cursor..end];
        let mut body_cursor = 0usize;
        let declarations = read_u32(body, &mut body_cursor)?;
        let mut local_count = 0usize;
        for _ in 0..declarations {
            let repeated = read_u32(body, &mut body_cursor)? as usize;
            let _value_type = read_u8(body, &mut body_cursor)?;
            local_count = local_count.saturating_add(repeated);
        }
        if local_count > 4_096 {
            return Err("Wasm function declares too many locals".to_owned());
        }
        let type_index = function_types
            .get(funcs.len())
            .copied()
            .ok_or_else(|| "Function body without a function declaration".to_owned())?;
        funcs.push(Function {
            type_index,
            local_count,
            code: body[body_cursor..].to_vec(),
        });
        *cursor = end;
    }
    Ok(())
}

fn read_valtypes(section: &[u8], cursor: &mut usize) -> Result<Vec<u8>, String> {
    let count = read_u32(section, cursor)? as usize;
    let mut types = Vec::with_capacity(count.min(64));
    for _ in 0..count {
        types.push(read_u8(section, cursor)?);
    }
    Ok(types)
}

fn read_name(section: &[u8], cursor: &mut usize) -> Result<String, String> {
    let length = read_u32(section, cursor)? as usize;
    let raw = read_bytes(section, cursor, length)?;
    String::from_utf8(raw.to_vec()).map_err(|_| "Invalid UTF-8 export name".to_owned())
}

fn read_bytes<'a>(bytes: &'a [u8], cursor: &mut usize, count: usize) -> Result<&'a [u8], String> {
    let end = cursor
        .checked_add(count)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| "Truncated WebAssembly payload".to_owned())?;
    let slice = &bytes[*cursor..end];
    *cursor = end;
    Ok(slice)
}

fn read_u8(bytes: &[u8], cursor: &mut usize) -> Result<u8, String> {
    let value = *bytes
        .get(*cursor)
        .ok_or_else(|| "Unexpected end of WebAssembly payload".to_owned())?;
    *cursor += 1;
    Ok(value)
}

fn read_u32(bytes: &[u8], cursor: &mut usize) -> Result<u32, String> {
    let mut result = 0u32;
    let mut shift = 0u32;
    loop {
        let byte = read_u8(bytes, cursor)?;
        result |= ((byte & 0x7f) as u32) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
        shift += 7;
        if shift >= 35 {
            return Err("Invalid WebAssembly LEB128 value".to_owned());
        }
    }
}

fn read_i32(bytes: &[u8], cursor: &mut usize) -> Result<i32, String> {
    let mut result = 0i64;
    let mut shift = 0u32;
    loop {
        let byte = read_u8(bytes, cursor)?;
        result |= ((byte & 0x7f) as i64) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            if shift < 64 && byte & 0x40 != 0 {
                result |= !0i64 << shift;
            }
            return Ok(result as i32);
        }
        if shift >= 35 {
            return Err("Invalid WebAssembly i32 LEB128 value".to_owned());
        }
    }
}

fn read_i64(bytes: &[u8], cursor: &mut usize) -> Result<i64, String> {
    let mut result = 0i64;
    let mut shift = 0u32;
    loop {
        let byte = read_u8(bytes, cursor)?;
        result |= ((byte & 0x7f) as i64) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            if shift < 64 && byte & 0x40 != 0 {
                result |= !0i64 << shift;
            }
            return Ok(result);
        }
        if shift >= 70 {
            return Err("Invalid WebAssembly i64 LEB128 value".to_owned());
        }
    }
}

fn pop(stack: &mut Vec<u64>) -> Result<u64, String> {
    stack
        .pop()
        .ok_or_else(|| "Wasm operand stack underflow".to_owned())
}

fn compare_i32(
    stack: &mut Vec<u64>,
    compare: impl FnOnce(i32, i32) -> bool,
) -> Result<(), String> {
    let right = pop(stack)? as u32 as i32;
    let left = pop(stack)? as u32 as i32;
    stack.push(compare(left, right) as u64);
    Ok(())
}

fn compare_i64(
    stack: &mut Vec<u64>,
    compare: impl FnOnce(i64, i64) -> bool,
) -> Result<(), String> {
    let right = pop(stack)? as i64;
    let left = pop(stack)? as i64;
    stack.push(compare(left, right) as u64);
    Ok(())
}

fn i32_arithmetic(stack: &mut Vec<u64>, opcode: u8) -> Result<(), String> {
    let right = pop(stack)? as u32;
    let left = pop(stack)? as u32;
    let value = match opcode {
        0x6a => left.wrapping_add(right),
        0x6b => left.wrapping_sub(right),
        0x6c => left.wrapping_mul(right),
        0x6d => (left as i32)
            .checked_div(right as i32)
            .ok_or_else(|| "i32 division by zero".to_owned())? as u32,
        0x6e => left.checked_div(right).ok_or_else(|| "i32 division by zero".to_owned())?,
        0x6f => (left as i32)
            .checked_rem(right as i32)
            .ok_or_else(|| "i32 remainder by zero".to_owned())? as u32,
        0x70 => left.checked_rem(right).ok_or_else(|| "i32 remainder by zero".to_owned())?,
        0x71 => left & right,
        0x72 => left | right,
        0x73 => left ^ right,
        0x74 => left.wrapping_shl(right & 31),
        0x75 => (left as i32).wrapping_shr(right & 31) as u32,
        0x76 => left.wrapping_shr(right & 31),
        0x77 => left.rotate_left(right & 31),
        0x78 => left.rotate_right(right & 31),
        _ => return Err(format!("Unsupported i32 opcode 0x{opcode:02x}")),
    };
    stack.push(value as u64);
    Ok(())
}

fn i64_arithmetic(stack: &mut Vec<u64>, opcode: u8) -> Result<(), String> {
    let right = pop(stack)?;
    let left = pop(stack)?;
    let value = match opcode {
        0x7c => left.wrapping_add(right),
        0x7d => left.wrapping_sub(right),
        0x7e => left.wrapping_mul(right),
        0x7f => (left as i64)
            .checked_div(right as i64)
            .ok_or_else(|| "i64 division by zero".to_owned())? as u64,
        0x80 => left.checked_div(right).ok_or_else(|| "i64 division by zero".to_owned())?,
        0x81 => (left as i64)
            .checked_rem(right as i64)
            .ok_or_else(|| "i64 remainder by zero".to_owned())? as u64,
        0x82 => left.checked_rem(right).ok_or_else(|| "i64 remainder by zero".to_owned())?,
        0x83 => left & right,
        0x84 => left | right,
        0x85 => left ^ right,
        0x86 => left.wrapping_shl((right & 63) as u32),
        0x87 => (left as i64).wrapping_shr((right & 63) as u32) as u64,
        0x88 => left.wrapping_shr((right & 63) as u32),
        0x89 => left.rotate_left((right & 63) as u32),
        0x8a => left.rotate_right((right & 63) as u32),
        _ => return Err(format!("Unsupported i64 opcode 0x{opcode:02x}")),
    };
    stack.push(value);
    Ok(())
}

fn f32_arithmetic(stack: &mut Vec<u64>, opcode: u8) -> Result<(), String> {
    let right = f32::from_bits(pop(stack)? as u32);
    let left = f32::from_bits(pop(stack)? as u32);
    let value = match opcode {
        0x92 => left + right,
        0x93 => left - right,
        0x94 => left * right,
        0x95 => left / right,
        _ => return Err(format!("Unsupported f32 opcode 0x{opcode:02x}")),
    };
    stack.push(value.to_bits() as u64);
    Ok(())
}

fn f64_arithmetic(stack: &mut Vec<u64>, opcode: u8) -> Result<(), String> {
    let right = f64::from_bits(pop(stack)?);
    let left = f64::from_bits(pop(stack)?);
    let value = match opcode {
        0xa0 => left + right,
        0xa1 => left - right,
        0xa2 => left * right,
        0xa3 => left / right,
        _ => return Err(format!("Unsupported f64 opcode 0x{opcode:02x}")),
    };
    stack.push(value.to_bits());
    Ok(())
}
