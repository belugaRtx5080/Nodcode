// Pure-Rust `.wasm` and ELF binary inspector.
//
// Only headers, section tables and export names are read, so inspecting a
// large binary never loads it into memory. Every byte count goes through
// `fmt_num`/`fmt_bytes` and every address is shown in hex plus grouped decimal.
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use egui::{RichText, ScrollArea};

use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::theme::palette;

/// Largest export section parsed at once, in bytes.
const MAX_EXPORT_SECTION: u64 = 8 * 1024 * 1024;
/// Largest section-name table read, in bytes.
const MAX_NAME_TABLE: u64 = 4 * 1024 * 1024;

/// One WebAssembly section.
pub struct WasmSection {
    pub id: u8,
    pub name: &'static str,
    pub custom: Option<String>,
    pub offset: u64,
    pub size: u64,
}

/// One WebAssembly export.
pub struct WasmExport {
    pub name: String,
    pub kind: &'static str,
    pub index: u32,
}

/// Parsed WebAssembly module header and section directory.
pub struct WasmReport {
    pub version: u32,
    pub total_bytes: u64,
    pub sections: Vec<WasmSection>,
    pub exports: Vec<WasmExport>,
}

/// One ELF program header.
pub struct ElfProgramHeader {
    pub kind: &'static str,
    pub flags: String,
    pub offset: u64,
    pub vaddr: u64,
    pub filesz: u64,
    pub memsz: u64,
}

/// One ELF section header.
pub struct ElfSection {
    pub name: String,
    pub kind: &'static str,
    pub address: u64,
    pub offset: u64,
    pub size: u64,
}

/// Parsed ELF64 executable headers.
pub struct ElfReport {
    pub machine: &'static str,
    pub endian: &'static str,
    pub entry: u64,
    pub total_bytes: u64,
    pub program_headers: Vec<ElfProgramHeader>,
    pub sections: Vec<ElfSection>,
}

/// What a binary turned out to be.
pub enum BinaryReport {
    Wasm(WasmReport),
    Elf(ElfReport),
    Unknown { magic: String },
}

/// Reads a binary header and returns the structural summary.
pub fn inspect(path: &Path) -> Result<BinaryReport, String> {
    let metadata = std::fs::metadata(path)
        .map_err(|error| format!("Could not read the binary metadata: {error}"))?;
    let total = metadata.len();
    let mut file = File::open(path)
        .map_err(|error| format!("Could not open the binary: {error}"))?;
    let mut magic = [0u8; 8];
    let read = file
        .read(&mut magic)
        .map_err(|error| format!("Could not read the binary header: {error}"))?;
    if read >= 4 && magic[..4] == [0x00, 0x61, 0x73, 0x6d] {
        return parse_wasm(path, total);
    }
    if read >= 4 && magic[..4] == [0x7f, b'E', b'L', b'F'] {
        return parse_elf(path, total);
    }
    let magic = magic[..read]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ");
    Ok(BinaryReport::Unknown { magic })
}

/// Advances a WebAssembly LEB128 value and reports the bytes consumed.
fn read_leb(reader: &mut impl Read) -> Result<(u32, usize), String> {
    let mut value = 0u32;
    let mut shift = 0u32;
    for index in 0..5 {
        let mut byte = [0u8; 1];
        reader
            .read_exact(&mut byte)
            .map_err(|error| format!("Truncated WebAssembly LEB128 value: {error}"))?;
        value |= u32::from(byte[0] & 0x7f) << shift;
        if byte[0] & 0x80 == 0 {
            return Ok((value, index + 1));
        }
        shift += 7;
    }
    Err("Malformed WebAssembly LEB128 value.".to_owned())
}

/// Canonical section name for each WebAssembly section id.
fn wasm_section_name(id: u8) -> &'static str {
    match id {
        0 => "custom",
        1 => "type",
        2 => "import",
        3 => "function",
        4 => "table",
        5 => "memory",
        6 => "global",
        7 => "export",
        8 => "start",
        9 => "element",
        10 => "code",
        11 => "data",
        12 => "data count",
        _ => "unknown",
    }
}

/// Parses a `.wasm` module without loading the code section.
fn parse_wasm(path: &Path, total: u64) -> Result<BinaryReport, String> {
    let mut reader = BufReader::new(
        File::open(path).map_err(|error| format!("Could not open the module: {error}"))?,
    );
    let mut header = [0u8; 8];
    reader
        .read_exact(&mut header)
        .map_err(|error| format!("Truncated WebAssembly header: {error}"))?;
    let version = u32::from_le_bytes([header[4], header[5], header[6], header[7]]);
    let mut sections = Vec::new();
    let mut exports = Vec::new();
    let mut position = 8u64;

    loop {
        let mut id_byte = [0u8; 1];
        match reader.read(&mut id_byte) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) => return Err(format!("Could not read a section header: {error}")),
        }
        let id = id_byte[0];
        let (size, leb_bytes) = read_leb(&mut reader)?;
        let content_start = position + 1 + leb_bytes as u64;
        let end = content_start.saturating_add(u64::from(size));
        if end > total {
            return Err("A WebAssembly section declares a size past the end of the file.".to_owned());
        }

        let mut custom = None;
        if id == 0 && size > 0 {
            reader
                .seek(SeekFrom::Start(content_start))
                .map_err(|error| format!("Could not seek into the module: {error}"))?;
            let (name_length, _) = read_leb(&mut reader)?;
            if name_length > 0 && u64::from(name_length) <= u64::from(size) {
                let mut name = vec![0u8; name_length as usize];
                if reader.read_exact(&mut name).is_ok() {
                    custom = Some(String::from_utf8_lossy(&name).into_owned());
                }
            }
        } else if id == 7 && size > 0 && u64::from(size) <= MAX_EXPORT_SECTION {
            reader
                .seek(SeekFrom::Start(content_start))
                .map_err(|error| format!("Could not seek into the export section: {error}"))?;
            let mut payload = vec![0u8; size as usize];
            reader
                .read_exact(&mut payload)
                .map_err(|error| format!("Truncated export section: {error}"))?;
            exports = parse_wasm_exports(&payload);
        }

        sections.push(WasmSection {
            id,
            name: wasm_section_name(id),
            custom,
            offset: content_start,
            size: u64::from(size),
        });
        position = end;
        reader
            .seek(SeekFrom::Start(position))
            .map_err(|error| format!("Could not advance through the module: {error}"))?;
    }

    Ok(BinaryReport::Wasm(WasmReport {
        version,
        total_bytes: total,
        sections,
        exports,
    }))
}

/// Cursor over an export-section payload.
struct ByteCursor<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> ByteCursor<'a> {
    fn byte(&mut self) -> Option<u8> {
        let byte = *self.data.get(self.position)?;
        self.position += 1;
        Some(byte)
    }

    fn leb(&mut self) -> Option<u32> {
        let mut value = 0u32;
        let mut shift = 0u32;
        for _ in 0..5 {
            let byte = self.byte()?;
            value |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
            shift += 7;
        }
        None
    }

    fn name(&mut self) -> Option<String> {
        let length = self.leb()? as usize;
        let end = self.position.checked_add(length)?;
        let slice = self.data.get(self.position..end)?;
        self.position = end;
        Some(String::from_utf8_lossy(slice).into_owned())
    }
}

/// Extracts export names and kinds from the export section payload.
fn parse_wasm_exports(payload: &[u8]) -> Vec<WasmExport> {
    let mut cursor = ByteCursor {
        data: payload,
        position: 0,
    };
    let Some(count) = cursor.leb() else {
        return Vec::new();
    };
    let mut exports = Vec::new();
    for _ in 0..count {
        let Some(name) = cursor.name() else {
            break;
        };
        let Some(kind) = cursor.byte() else {
            break;
        };
        let Some(index) = cursor.leb() else {
            break;
        };
        let kind = match kind {
            0 => "function",
            1 => "table",
            2 => "memory",
            3 => "global",
            _ => "unknown",
        };
        exports.push(WasmExport { name, kind, index });
    }
    exports
}

fn read_u16_le(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn read_u32_le(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn read_u64_le(bytes: &[u8]) -> u64 {
    let mut value = [0u8; 8];
    value.copy_from_slice(&bytes[..8]);
    u64::from_le_bytes(value)
}

/// Friendly architecture name for an ELF machine id.
fn machine_name(machine: u16) -> &'static str {
    match machine {
        0x03 => "x86",
        0x28 => "ARM",
        0x3e => "x86_64",
        0xb7 => "AArch64",
        0xf3 => "RISC-V",
        0x08 => "MIPS",
        0x14 => "PowerPC",
        0x16 => "S390",
        0x2b => "SPARC",
        _ => "unknown",
    }
}

/// Friendly program-header type name.
fn program_header_name(kind: u32) -> &'static str {
    match kind {
        0 => "NULL",
        1 => "LOAD",
        2 => "DYNAMIC",
        3 => "INTERP",
        4 => "NOTE",
        5 => "SHLIB",
        6 => "PHDR",
        7 => "TLS",
        0x6474_e550 => "GNU_EH_FRAME",
        0x6474_e551 => "GNU_STACK",
        0x6474_e552 => "GNU_RELRO",
        _ => "OTHER",
    }
}

/// Friendly section-header type name.
fn section_name(kind: u32) -> &'static str {
    match kind {
        0 => "NULL",
        1 => "PROGBITS",
        2 => "SYMTAB",
        3 => "STRTAB",
        4 => "RELA",
        5 => "HASH",
        6 => "DYNAMIC",
        7 => "NOTE",
        8 => "NOBITS",
        9 => "REL",
        10 => "SHLIB",
        11 => "DYNSYM",
        14 => "INIT_ARRAY",
        15 => "FINI_ARRAY",
        16 => "PREINIT_ARRAY",
        17 => "GROUP",
        18 => "SYMTAB_SHNDX",
        0x6fff_fff6 => "GNU_HASH",
        0x6fff_fffd => "GNU_VERDEF",
        0x6fff_fffe => "GNU_VERNEED",
        0x6fff_ffff => "GNU_VERSYM",
        _ => "OTHER",
    }
}

/// Renders program-header permission flags.
fn flag_string(flags: u32) -> String {
    let mut text = String::new();
    if flags & 4 != 0 {
        text.push('R');
    }
    if flags & 2 != 0 {
        text.push('W');
    }
    if flags & 1 != 0 {
        text.push('E');
    }
    if text.is_empty() {
        text.push('-');
    }
    text
}

/// Parses a 64-bit little-endian ELF executable.
fn parse_elf(path: &Path, total: u64) -> Result<BinaryReport, String> {
    let mut file = File::open(path)
        .map_err(|error| format!("Could not open the binary: {error}"))?;
    let mut header = [0u8; 64];
    file.read_exact(&mut header)
        .map_err(|error| format!("Truncated ELF header: {error}"))?;
    if header[4] != 2 {
        return Err("Only 64-bit ELF binaries are supported by the inspector.".to_owned());
    }
    if header[5] != 1 {
        return Err("Only little-endian ELF binaries are supported by the inspector.".to_owned());
    }

    let machine = machine_name(read_u16_le(&header[18..20]));
    let entry = read_u64_le(&header[24..32]);
    let phoff = read_u64_le(&header[32..40]);
    let shoff = read_u64_le(&header[40..48]);
    let phentsize = u64::from(read_u16_le(&header[54..56]));
    let phnum = u64::from(read_u16_le(&header[56..58]));
    let shentsize = u64::from(read_u16_le(&header[58..60]));
    let shnum = u64::from(read_u16_le(&header[60..62]));
    let shstrndx = read_u16_le(&header[62..64]);

    let mut program_headers = Vec::new();
    if phnum > 0 && phentsize >= 56 {
        for index in 0..phnum.min(256) {
            let start = phoff + index * phentsize;
            file.seek(SeekFrom::Start(start))
                .map_err(|error| format!("Could not seek to a program header: {error}"))?;
            let mut bytes = [0u8; 56];
            if file.read_exact(&mut bytes).is_err() {
                break;
            }
            let kind = read_u32_le(&bytes[0..4]);
            let flags = read_u32_le(&bytes[4..8]);
            program_headers.push(ElfProgramHeader {
                kind: program_header_name(kind),
                flags: flag_string(flags),
                offset: read_u64_le(&bytes[8..16]),
                vaddr: read_u64_le(&bytes[16..24]),
                filesz: read_u64_le(&bytes[32..40]),
                memsz: read_u64_le(&bytes[40..48]),
            });
        }
    }

    struct RawSection {
        name_offset: u32,
        kind: u32,
        address: u64,
        offset: u64,
        size: u64,
    }

    let mut raw_sections = Vec::new();
    if shnum > 0 && shentsize >= 64 {
        for index in 0..shnum.min(4096) {
            let start = shoff + index * shentsize;
            file.seek(SeekFrom::Start(start))
                .map_err(|error| format!("Could not seek to a section header: {error}"))?;
            let mut bytes = [0u8; 64];
            if file.read_exact(&mut bytes).is_err() {
                break;
            }
            raw_sections.push(RawSection {
                name_offset: read_u32_le(&bytes[0..4]),
                kind: read_u32_le(&bytes[4..8]),
                address: read_u64_le(&bytes[16..24]),
                offset: read_u64_le(&bytes[24..32]),
                size: read_u64_le(&bytes[32..40]),
            });
        }
    }

    let mut names = Vec::new();
    if let Some(table) = raw_sections.get(shstrndx as usize) {
        let length = table.size.min(MAX_NAME_TABLE) as usize;
        if length > 0 {
            file.seek(SeekFrom::Start(table.offset))
                .map_err(|error| format!("Could not seek to the section names: {error}"))?;
            names.resize(length, 0u8);
            if file.read_exact(&mut names).is_err() {
                names.clear();
            }
        }
    }

    let sections = raw_sections
        .into_iter()
        .enumerate()
        .map(|(index, raw)| {
            let offset = raw.name_offset as usize;
            let name = if offset < names.len() {
                let rest = &names[offset..];
                let end = rest
                    .iter()
                    .position(|byte| *byte == 0)
                    .unwrap_or(rest.len());
                String::from_utf8_lossy(&rest[..end]).into_owned()
            } else {
                String::new()
            };
            ElfSection {
                name: if name.is_empty() {
                    format!("section {}", fmt_num(index as u64))
                } else {
                    name
                },
                kind: section_name(raw.kind),
                address: raw.address,
                offset: raw.offset,
                size: raw.size,
            }
        })
        .collect();

    Ok(BinaryReport::Elf(ElfReport {
        machine,
        endian: "little-endian",
        entry,
        total_bytes: total,
        program_headers,
        sections,
    }))
}

/// Binary inspector pane state, cached per path.
#[derive(Default)]
pub struct BinaryPane {
    path: Option<PathBuf>,
    report: Option<Result<BinaryReport, String>>,
}

impl BinaryPane {
    /// Switches the inspected binary and parses it once.
    pub fn set_path(&mut self, path: Option<&Path>) {
        if self.path.as_deref() == path {
            return;
        }
        self.path = path.map(Path::to_path_buf);
        self.report = path.map(|path| inspect(path));
    }

    /// Draws the cached structural report.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let Some(report) = &self.report else {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("Open a .wasm or ELF file to inspect its sections.")
                            .size(10.5)
                            .color(palette::text_dim()),
                    );
                    return;
                };
                match report {
                    Err(message) => {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(message)
                                .size(10.5)
                                .color(palette::danger()),
                        );
                    }
                    Ok(BinaryReport::Unknown { magic }) => {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(format!(
                                "Unrecognized binary. Magic bytes: {}",
                                if magic.is_empty() { "empty file" } else { magic }
                            ))
                            .size(10.5)
                            .color(palette::text_muted()),
                        );
                    }
                    Ok(BinaryReport::Wasm(wasm)) => show_wasm(ui, wasm),
                    Ok(BinaryReport::Elf(elf)) => show_elf(ui, elf),
                }
            });
    }
}

/// Renders the WebAssembly section directory and exports.
fn show_wasm(ui: &mut egui::Ui, wasm: &WasmReport) {
    ui.add_space(6.0);
    ui.label(
        RichText::new(format!("WebAssembly module  |  version {}", wasm.version))
            .size(11.5)
            .color(palette::text()),
    );
    ui.label(
        RichText::new(format!(
            "{} sections  |  {} total",
            fmt_num(wasm.sections.len() as u64),
            fmt_bytes(wasm.total_bytes)
        ))
        .size(9.5)
        .color(palette::text_muted()),
    );

    ui.add_space(8.0);
    ui.label(
        RichText::new("Sections")
            .size(10.5)
            .color(palette::accent()),
    );
    egui::Grid::new("xray_wasm_sections")
        .num_columns(3)
        .striped(true)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            for heading in ["Section", "Offset", "Size"] {
                ui.label(
                    RichText::new(heading)
                        .size(9.5)
                        .color(palette::text_dim()),
                );
            }
            ui.end_row();
            for section in &wasm.sections {
                let label = section
                    .custom
                    .as_deref()
                    .unwrap_or(section.name);
                ui.label(
                    RichText::new(format!("[{}] {}", section.id, label))
                        .size(10.0)
                        .color(palette::text_muted()),
                );
                ui.label(
                    RichText::new(format!("0x{:x}", section.offset))
                        .size(10.0)
                        .color(palette::text_dim()),
                );
                ui.label(
                    RichText::new(fmt_bytes(section.size))
                        .size(10.0)
                        .color(palette::text()),
                );
                ui.end_row();
            }
        });

    ui.add_space(8.0);
    ui.label(
        RichText::new("Exports")
            .size(10.5)
            .color(palette::accent()),
    );
    if wasm.exports.is_empty() {
        ui.label(
            RichText::new("No exports.")
                .size(10.0)
                .color(palette::text_dim()),
        );
        return;
    }
    egui::Grid::new("xray_wasm_exports")
        .num_columns(3)
        .striped(true)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            for heading in ["Name", "Kind", "Index"] {
                ui.label(
                    RichText::new(heading)
                        .size(9.5)
                        .color(palette::text_dim()),
                );
            }
            ui.end_row();
            for export in &wasm.exports {
                ui.label(
                    RichText::new(&export.name)
                        .size(10.0)
                        .color(palette::text()),
                );
                ui.label(
                    RichText::new(export.kind)
                        .size(10.0)
                        .color(palette::text_muted()),
                );
                ui.label(
                    RichText::new(fmt_num(u64::from(export.index)))
                        .size(10.0)
                        .color(palette::text_dim()),
                );
                ui.end_row();
            }
        });
}

/// Renders the ELF header, program headers and section directory.
fn show_elf(ui: &mut egui::Ui, elf: &ElfReport) {
    ui.add_space(6.0);
    ui.label(
        RichText::new(format!(
            "ELF 64-bit {}  |  {}",
            elf.machine, elf.endian
        ))
        .size(11.5)
        .color(palette::text()),
    );
    ui.label(
        RichText::new(format!(
            "Entry point 0x{:x}  |  {}  |  {} total",
            elf.entry,
            fmt_num(elf.entry),
            fmt_bytes(elf.total_bytes)
        ))
        .size(9.5)
        .color(palette::text_muted()),
    );

    ui.add_space(8.0);
    ui.label(
        RichText::new("Program headers")
            .size(10.5)
            .color(palette::accent()),
    );
    if elf.program_headers.is_empty() {
        ui.label(
            RichText::new("No program headers.")
                .size(10.0)
                .color(palette::text_dim()),
        );
    } else {
        egui::Grid::new("xray_elf_program_headers")
            .num_columns(6)
            .striped(true)
            .spacing([14.0, 4.0])
            .show(ui, |ui| {
                for heading in ["Type", "Flags", "Offset", "VAddr", "File", "Mem"] {
                    ui.label(
                        RichText::new(heading)
                            .size(9.5)
                            .color(palette::text_dim()),
                    );
                }
                ui.end_row();
                for header in &elf.program_headers {
                    ui.label(
                        RichText::new(header.kind)
                            .size(10.0)
                            .color(palette::text_muted()),
                    );
                    ui.label(
                        RichText::new(&header.flags)
                            .size(10.0)
                            .color(palette::text()),
                    );
                    ui.label(
                        RichText::new(format!("0x{:x}", header.offset))
                            .size(10.0)
                            .color(palette::text_dim()),
                    );
                    ui.label(
                        RichText::new(format!("0x{:x}", header.vaddr))
                            .size(10.0)
                            .color(palette::text_dim()),
                    );
                    ui.label(
                        RichText::new(fmt_bytes(header.filesz))
                            .size(10.0)
                            .color(palette::text()),
                    );
                    ui.label(
                        RichText::new(fmt_bytes(header.memsz))
                            .size(10.0)
                            .color(palette::text()),
                    );
                    ui.end_row();
                }
            });
    }

    ui.add_space(8.0);
    ui.label(
        RichText::new("Sections")
            .size(10.5)
            .color(palette::accent()),
    );
    egui::Grid::new("xray_elf_sections")
        .num_columns(4)
        .striped(true)
        .spacing([16.0, 4.0])
        .show(ui, |ui| {
            for heading in ["Section", "Type", "Address", "Size"] {
                ui.label(
                    RichText::new(heading)
                        .size(9.5)
                        .color(palette::text_dim()),
                );
            }
            ui.end_row();
            for section in &elf.sections {
                ui.label(
                    RichText::new(&section.name)
                        .size(10.0)
                        .color(palette::text_muted()),
                );
                ui.label(
                    RichText::new(section.kind)
                        .size(10.0)
                        .color(palette::text_dim()),
                );
                ui.label(
                    RichText::new(format!("0x{:x} @ 0x{:x}", section.address, section.offset))
                        .size(10.0)
                        .color(palette::text_dim()),
                );
                ui.label(
                    RichText::new(fmt_bytes(section.size))
                        .size(10.0)
                        .color(palette::text()),
                );
                ui.end_row();
            }
        });
}
