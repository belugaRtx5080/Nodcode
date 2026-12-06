#![allow(dead_code)]

// Pure-Rust GGUF v2/v3 metadata reader.
//
// The parser only advances through the metadata block: tensor descriptors and
// tensor data are skipped by offset, so even multi-gigabyte model files load in
// a few milliseconds. Both a file picker and drag-and-drop entry points launch
// `llama-server` on port 8095 when a model is chosen.
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::modules::fmt_num::{fmt_bytes, fmt_num};

/// Port used by the managed `llama-server` instance.
pub const LLAMA_PORT: u16 = 8095;
/// GGUF magic bytes.
const MAGIC: &[u8; 4] = b"GGUF";
/// Longest accepted metadata string.
const MAX_STRING: u64 = 8 * 1024 * 1024;
/// Largest accepted array or metadata entry count.
const MAX_COUNT: u64 = 32_000_000;

/// Condensed metadata rendered by the harness model card.
#[derive(Clone, Debug, Default)]
pub struct GgufMeta {
    pub version: u32,
    pub model_name: String,
    pub architecture: String,
    pub context_length: u64,
    pub vocab_size: u64,
    pub quantization: String,
    pub tensor_count: u64,
    pub metadata_count: u64,
    pub byte_size: u64,
}

impl GgufMeta {
    /// Card rows in display order, with every number formatted for the UI.
    pub fn rows(&self) -> Vec<(String, String)> {
        vec![
            ("Model".to_owned(), self.model_name.clone()),
            ("Architecture".to_owned(), self.architecture.clone()),
            ("Context".to_owned(), fmt_num(self.context_length)),
            ("Vocabulary".to_owned(), fmt_num(self.vocab_size)),
            ("Quantization".to_owned(), self.quantization.clone()),
            ("Tensors".to_owned(), fmt_num(self.tensor_count)),
            ("Metadata".to_owned(), fmt_num(self.metadata_count)),
            ("Size".to_owned(), fmt_bytes(self.byte_size)),
            ("GGUF".to_owned(), format!("v{}", self.version)),
        ]
    }

    /// One-line summary used in status bars.
    pub fn summary(&self) -> String {
        format!(
            "{} - {} - {} context - {}",
            self.model_name,
            self.quantization,
            fmt_num(self.context_length),
            fmt_bytes(self.byte_size)
        )
    }
}

/// A parsed GGUF file plus its path.
#[derive(Clone, Debug)]
pub struct GgufFile {
    pub path: PathBuf,
    pub meta: GgufMeta,
}

/// Bounds-checked little-endian reader over any byte source.
struct Cursor<R> {
    reader: R,
}

impl<R: Read> Cursor<R> {
    fn new(reader: R) -> Self {
        Self { reader }
    }

    fn read_exact(&mut self, buffer: &mut [u8]) -> Result<(), String> {
        self.reader
            .read_exact(buffer)
            .map_err(|error| format!("Unexpected end of GGUF data: {error}"))
    }

    fn u8(&mut self) -> Result<u8, String> {
        let mut buffer = [0u8; 1];
        self.read_exact(&mut buffer)?;
        Ok(buffer[0])
    }

    fn i8(&mut self) -> Result<i8, String> {
        Ok(self.u8()? as i8)
    }

    fn u16(&mut self) -> Result<u16, String> {
        let mut buffer = [0u8; 2];
        self.read_exact(&mut buffer)?;
        Ok(u16::from_le_bytes(buffer))
    }

    fn i16(&mut self) -> Result<i16, String> {
        Ok(self.u16()? as i16)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let mut buffer = [0u8; 4];
        self.read_exact(&mut buffer)?;
        Ok(u32::from_le_bytes(buffer))
    }

    fn i32(&mut self) -> Result<i32, String> {
        Ok(self.u32()? as i32)
    }

    fn u64(&mut self) -> Result<u64, String> {
        let mut buffer = [0u8; 8];
        self.read_exact(&mut buffer)?;
        Ok(u64::from_le_bytes(buffer))
    }

    fn i64(&mut self) -> Result<i64, String> {
        Ok(self.u64()? as i64)
    }

    fn f32(&mut self) -> Result<f32, String> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn f64(&mut self) -> Result<f64, String> {
        Ok(f64::from_bits(self.u64()?))
    }

    fn boolean(&mut self) -> Result<bool, String> {
        Ok(self.u8()? != 0)
    }

    fn string(&mut self) -> Result<String, String> {
        let length = self.u64()?;
        if length > MAX_STRING {
            return Err(format!("GGUF string is too large ({length} bytes)"));
        }
        let mut bytes = vec![0u8; length as usize];
        self.read_exact(&mut bytes)?;
        String::from_utf8(bytes).map_err(|_| "GGUF string is not valid UTF-8".to_owned())
    }

    fn skip(&mut self, length: u64) -> Result<(), String> {
        let mut remaining = length;
        let mut buffer = [0u8; 8192];
        while remaining > 0 {
            let chunk = remaining.min(buffer.len() as u64) as usize;
            self.read_exact(&mut buffer[..chunk])?;
            remaining -= chunk as u64;
        }
        Ok(())
    }

    /// Consumes a value of the given GGUF metadata type.
    fn skip_value(&mut self, value_type: u32, depth: u8) -> Result<(), String> {
        if depth > 8 {
            return Err("GGUF metadata nesting is too deep".to_owned());
        }
        match value_type {
            0 | 1 | 7 => self.skip(1),
            2 | 3 => self.skip(2),
            4 | 5 | 6 => self.skip(4),
            8 => {
                let length = self.u64()?;
                if length > MAX_STRING {
                    return Err(format!("GGUF string is too large ({length} bytes)"));
                }
                self.skip(length)
            }
            9 => {
                let element_type = self.u32()?;
                let count = self.u64()?;
                if count > MAX_COUNT {
                    return Err(format!("GGUF array is too large ({count} entries)"));
                }
                for _ in 0..count {
                    self.skip_value(element_type, depth + 1)?;
                }
                Ok(())
            }
            10 | 11 | 12 => self.skip(8),
            other => Err(format!("Unknown GGUF metadata type {other}")),
        }
    }
}

/// Reads only the metadata block of a GGUF file.
pub fn parse_file(path: &Path) -> Result<GgufFile, String> {
    let file = File::open(path).map_err(|error| format!("Could not open {}: {error}", path.display()))?;
    let byte_size = file
        .metadata()
        .map(|meta| meta.len())
        .unwrap_or_default();
    let reader = BufReader::new(file);
    let mut meta = parse_reader(Cursor::new(reader), byte_size)?;
    if meta.model_name.is_empty() {
        meta.model_name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Unknown model".to_owned());
    }
    Ok(GgufFile {
        path: path.to_path_buf(),
        meta,
    })
}

/// Parses a GGUF header from an in-memory buffer.
pub fn parse_bytes(bytes: &[u8]) -> Result<GgufMeta, String> {
    parse_reader(Cursor::new(bytes), bytes.len() as u64)
}

fn parse_reader<R: Read>(mut cursor: Cursor<R>, byte_size: u64) -> Result<GgufMeta, String> {
    let mut magic = [0u8; 4];
    cursor.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err("Not a GGUF file: missing GGUF magic".to_owned());
    }

    let version = cursor.u32()?;
    if version != 2 && version != 3 {
        return Err(format!("Unsupported GGUF version {version}; expected 2 or 3"));
    }
    let tensor_count = cursor.u64()?;
    let metadata_count = cursor.u64()?;
    if metadata_count > MAX_COUNT {
        return Err(format!("GGUF metadata count is too large ({metadata_count})"));
    }

    let mut meta = GgufMeta {
        version,
        model_name: String::new(),
        architecture: String::new(),
        context_length: 0,
        vocab_size: 0,
        quantization: "Unknown".to_owned(),
        tensor_count,
        metadata_count,
        byte_size,
    };

    for _ in 0..metadata_count {
        let key = cursor.string()?;
        let value_type = cursor.u32()?;

        if key == "tokenizer.ggml.tokens" && value_type == 9 {
            let element_type = cursor.u32()?;
            let count = cursor.u64()?;
            if count > MAX_COUNT {
                return Err(format!("GGUF token array is too large ({count})"));
            }
            meta.vocab_size = count;
            for _ in 0..count {
                cursor.skip_value(element_type, 1)?;
            }
            continue;
        }

        match key.as_str() {
            "general.name" => {
                meta.model_name = read_string_or_skip(&mut cursor, value_type)?.unwrap_or_default();
            }
            "general.architecture" => {
                meta.architecture =
                    read_string_or_skip(&mut cursor, value_type)?.unwrap_or_default();
            }
            "general.file_type" => {
                if let Some(value) = read_unsigned_or_skip(&mut cursor, value_type)? {
                    meta.quantization = quantization_label(value);
                }
            }
            _ => {
                let value = read_unsigned_or_skip(&mut cursor, value_type)?;
                if key.ends_with(".context_length") {
                    if let Some(value) = value {
                        meta.context_length = meta.context_length.max(value);
                    }
                } else if key.ends_with(".embedding_length") && meta.context_length == 0 {
                    // Embedding length is not context length; it is ignored but
                    // keeping the branch documents the key family explicitly.
                }
            }
        }
    }

    if meta.architecture.is_empty() {
        meta.architecture = "unknown".to_owned();
    }
    Ok(meta)
}

fn read_string_or_skip<R: Read>(
    cursor: &mut Cursor<R>,
    value_type: u32,
) -> Result<Option<String>, String> {
    if value_type == 8 {
        Ok(Some(cursor.string()?))
    } else {
        cursor.skip_value(value_type, 0)?;
        Ok(None)
    }
}

fn read_unsigned_or_skip<R: Read>(
    cursor: &mut Cursor<R>,
    value_type: u32,
) -> Result<Option<u64>, String> {
    let value = match value_type {
        0 => cursor.u8()? as u64,
        1 => cursor.i8()?.max(0) as u64,
        2 => cursor.u16()? as u64,
        3 => cursor.i16()?.max(0) as u64,
        4 => cursor.u32()? as u64,
        5 => cursor.i32()?.max(0) as u64,
        7 => cursor.boolean()? as u64,
        10 => cursor.u64()?,
        11 => cursor.i64()?.max(0) as u64,
        6 => cursor.f32()?.max(0.0) as u64,
        12 => cursor.f64()?.max(0.0) as u64,
        other => {
            cursor.skip_value(other, 0)?;
            return Ok(None);
        }
    };
    Ok(Some(value))
}

/// Maps the standard GGUF `general.file_type` enum to a quantization label.
fn quantization_label(value: u64) -> String {
    let label = match value {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        36 => "TQ1_0",
        37 => "TQ2_0",
        38 => "MXFP4",
        other => return format!("type {other}"),
    };
    label.to_owned()
}

/// Returns the first drag-and-dropped `.gguf` path.
pub fn dropped_gguf(paths: &[PathBuf]) -> Option<PathBuf> {
    paths
        .iter()
        .find(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .map(|extension| extension.eq_ignore_ascii_case("gguf"))
                .unwrap_or(false)
        })
        .cloned()
}

/// Parses a dropped GGUF model and starts the managed server on a best-effort basis.
pub fn load_dropped(paths: &[PathBuf]) -> Result<Option<GgufFile>, String> {
    let Some(path) = dropped_gguf(paths) else {
        return Ok(None);
    };
    let file = parse_file(&path)?;
    let _ = spawn_llama_server(&path);
    Ok(Some(file))
}

/// Opens the file picker, parses the chosen GGUF file and starts `llama-server`.
pub fn pick_and_load() -> Result<Option<GgufFile>, String> {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("GGUF models", &["gguf"])
        .pick_file()
    else {
        return Ok(None);
    };
    let file = parse_file(&path)?;
    let _ = spawn_llama_server(&path);
    Ok(Some(file))
}

/// Starts `llama-server -m <path> --port 8095` and returns its process id.
pub fn spawn_llama_server(path: &Path) -> Result<u32, String> {
    let child = Command::new("llama-server")
        .arg("-m")
        .arg(path)
        .arg("--port")
        .arg(LLAMA_PORT.to_string())
        .spawn()
        .map_err(|error| format!("Could not start llama-server: {error}"))?;
    Ok(child.id())
}
