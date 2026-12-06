// Live Intel assembly and LLVM IR explorer.
//
// Compilers run on a worker thread and write their listing to `/tmp`; the UI
// only ever renders cached rows. Assembler noise such as `.cfi_*`, `.ident`
// and `.section .note*` is dropped, `.loc` directives become a source line map
// used to highlight the current editor line, and every token is classified
// once at load time for cheap per-frame painting.
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Vec2};

use crate::modules::fmt_num::fmt_num;
use crate::modules::highlight;
use crate::modules::theme::palette;

/// Assembly listing produced by the compiler.
const ASM_OUTPUT: &str = "/tmp/nodcode_xray.s";
/// LLVM IR listing produced by the compiler.
const IR_OUTPUT: &str = "/tmp/nodcode_xray.ll";
/// Object file Zig emits next to the assembly listing.
const ZIG_OBJECT: &str = "/tmp/nodcode_xray.o";
/// Largest listing read back into memory, in bytes.
const MAX_LISTING_BYTES: usize = 8 * 1024 * 1024;

/// Which representation the pane requested.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum AsmMode {
    #[default]
    Assembly,
    Ir,
}

impl AsmMode {
    fn output(self) -> &'static str {
        match self {
            AsmMode::Assembly => ASM_OUTPUT,
            AsmMode::Ir => IR_OUTPUT,
        }
    }
}

/// Source languages the X-Ray knows how to compile.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SourceLang {
    Rust,
    Cpp,
    C,
    Zig,
    Other,
}

impl SourceLang {
    fn detect(path: &Path) -> Self {
        let extension = path
            .extension()
            .map(|value| value.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        match extension.as_str() {
            "rs" => SourceLang::Rust,
            "cpp" | "cxx" | "cc" | "hpp" | "hxx" | "hh" => SourceLang::Cpp,
            "c" => SourceLang::C,
            "zig" => SourceLang::Zig,
            _ => SourceLang::Other,
        }
    }
}

/// Compile lifecycle of the assembly pane.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum CompileStatus {
    #[default]
    Idle,
    Running,
    Ready,
    Failed,
}

/// One syntax-classified token in a listing line.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TokenKind {
    Text,
    Mnemonic,
    Register,
    Label,
    Number,
    Comment,
    Directive,
}

/// One painted listing line with its optional source line mapping.
struct AsmRow {
    spans: Vec<(String, TokenKind)>,
    source_line: Option<u32>,
}

/// Assembly/IR pane state.
pub struct AsmPane {
    mode: AsmMode,
    source: Option<PathBuf>,
    status: CompileStatus,
    rows: Vec<AsmRow>,
    error: Option<String>,
    receiver: Option<Receiver<Result<String, String>>>,
    /// A save or mode switch arrived while a compile was in flight.
    needs: bool,
}

impl Default for AsmPane {
    fn default() -> Self {
        Self {
            mode: AsmMode::Assembly,
            source: None,
            status: CompileStatus::Idle,
            rows: Vec::new(),
            error: None,
            receiver: None,
            needs: false,
        }
    }
}

impl AsmPane {
    /// Marks the same source dirty so the next frame recompiles it.
    pub fn invalidate(&mut self, path: &Path) {
        if self.source.as_deref() == Some(path) {
            self.needs = true;
        }
    }

    /// Requests a compile when the source or representation changed.
    pub fn ensure(&mut self, path: &Path, mode: AsmMode) {
        if self.source.as_deref() != Some(path) {
            self.source = Some(path.to_path_buf());
            self.mode = mode;
            self.rows.clear();
            self.error = None;
            self.status = CompileStatus::Idle;
            self.needs = true;
        } else if self.mode != mode {
            self.mode = mode;
            self.needs = true;
        }
        if self.needs && self.receiver.is_none() {
            self.spawn();
        }
    }

    /// Forces a fresh compile, used by the Recompile button.
    pub fn force(&mut self, path: &Path, mode: AsmMode) {
        self.source = Some(path.to_path_buf());
        self.mode = mode;
        self.needs = true;
        if self.receiver.is_none() {
            self.spawn();
        }
    }

    /// Advances a finished background compile.
    pub fn poll(&mut self) -> bool {
        let received = self.receiver.as_ref().map(Receiver::try_recv);
        match received {
            Some(Ok(Ok(listing))) => {
                self.receiver = None;
                self.rows = parse_rows(&listing);
                self.status = CompileStatus::Ready;
                self.error = None;
                if self.needs {
                    self.spawn();
                }
                true
            }
            Some(Ok(Err(message))) => {
                self.receiver = None;
                self.rows.clear();
                self.status = CompileStatus::Failed;
                self.error = Some(message);
                true
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.receiver = None;
                self.status = CompileStatus::Failed;
                self.error = Some("The compiler worker stopped unexpectedly.".to_owned());
                true
            }
            _ => false,
        }
    }

    /// Starts the compiler on a worker thread.
    fn spawn(&mut self) {
        let Some(source) = self.source.clone() else {
            return;
        };
        let mode = self.mode;
        let lang = SourceLang::detect(&source);
        if lang == SourceLang::Other {
            self.status = CompileStatus::Failed;
            self.error = Some(
                "X-Ray compiles .rs, .c, .cpp and .zig files. Open one of those files first."
                    .to_owned(),
            );
            self.needs = false;
            return;
        }
        self.needs = false;
        self.status = CompileStatus::Running;
        self.error = None;
        let (sender, receiver) = mpsc::channel();
        self.receiver = Some(receiver);
        std::thread::spawn(move || {
            let result = run_compile(&source, lang, mode);
            let _ = sender.send(result);
        });
    }

    /// Draws the cached listing, mapping rows to the current editor line.
    pub fn show(&mut self, ui: &mut egui::Ui, current_line: usize) {
        if let Some(message) = &self.error {
            ui.add_space(6.0);
            ui.label(
                RichText::new(message)
                    .size(10.5)
                    .color(palette::danger()),
            );
            ui.add_space(4.0);
        }

        if self.status == CompileStatus::Running {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.spinner();
                ui.label(
                    RichText::new(match self.mode {
                        AsmMode::Assembly => "Compiling assembly ...",
                        AsmMode::Ir => "Compiling LLVM IR ...",
                    })
                    .size(10.0)
                    .color(palette::text_muted()),
                );
            });
        }

        if self.rows.is_empty() {
            if self.status != CompileStatus::Running && self.error.is_none() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(
                        "Open a .rs, .c, .cpp or .zig file to inspect its listing.",
                    )
                    .size(10.5)
                    .color(palette::text_dim()),
                );
            }
            return;
        }

        let mapped = self
            .rows
            .iter()
            .filter(|row| row.source_line == Some(current_line as u32))
            .count();
        if mapped > 0 {
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!(
                        "{} instructions map to line {}",
                        fmt_num(mapped as u64),
                        fmt_num(current_line as u64)
                    ))
                    .size(9.5)
                    .color(palette::accent()),
                );
            });
        }

        let font = FontId::monospace(12.0);
        let row_height = 16.0;
        let char_width = ui
            .fonts(|fonts| fonts.glyph_width(&font, '0'))
            .max(1.0);
        let rows = &self.rows;
        let active = current_line as u32;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show_rows(ui, row_height, rows.len(), |ui, range| {
                let width = ui.available_width().max(320.0);
                for index in range {
                    let row = &rows[index];
                    let (rect, _) = ui.allocate_exact_size(
                        Vec2::new(width, row_height),
                        Sense::hover(),
                    );
                    let painter = ui.painter();
                    let highlight = row.source_line == Some(active);
                    if highlight {
                        painter.rect_filled(
                            rect,
                            CornerRadius::same(2),
                            palette::accent_alpha(34),
                        );
                        painter.rect_filled(
                            Rect::from_min_size(
                                rect.min,
                                Vec2::new(2.0, rect.height()),
                            ),
                            0.0,
                            palette::accent(),
                        );
                    }
                    if let Some(line) = row.source_line {
                        painter.text(
                            Pos2::new(rect.left() + 38.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            fmt_num(line as u64),
                            FontId::monospace(9.5),
                            palette::text_dim(),
                        );
                    }
                    let mut x = rect.left() + 48.0;
                    for (span, kind) in &row.spans {
                        if x > rect.right() {
                            break;
                        }
                        painter.text(
                            Pos2::new(x, rect.center().y),
                            Align2::LEFT_CENTER,
                            span,
                            font.clone(),
                            token_color(*kind),
                        );
                        x += span.chars().count() as f32 * char_width;
                    }
                }
            });
    }
}

/// Resolves a token color at draw time so theme switches stay live.
fn token_color(kind: TokenKind) -> Color32 {
    match kind {
        TokenKind::Mnemonic => palette::accent(),
        TokenKind::Register => highlight::TYPE,
        TokenKind::Label => palette::warn(),
        TokenKind::Number => highlight::NUMBER,
        TokenKind::Comment => highlight::COMMENT,
        TokenKind::Directive => palette::text_dim(),
        TokenKind::Text => palette::text(),
    }
}

/// Builds the platform command line and returns the listing text.
fn run_compile(source: &Path, lang: SourceLang, mode: AsmMode) -> Result<String, String> {
    let output = Path::new(mode.output());
    let mut command = match (lang, mode) {
        (SourceLang::Rust, AsmMode::Assembly) => {
            let mut command = Command::new("rustc");
            command
                .arg("--emit=asm")
                .arg("-C")
                .arg("opt-level=3")
                .arg("-C")
                .arg("llvm-args=-x86-asm-syntax=intel")
                .arg("--crate-type")
                .arg("lib")
                .arg(source)
                .arg("-o")
                .arg(output);
            command
        }
        (SourceLang::Rust, AsmMode::Ir) => {
            let mut command = Command::new("rustc");
            command
                .arg("--emit=llvm-ir")
                .arg("-C")
                .arg("opt-level=3")
                .arg("--crate-type")
                .arg("lib")
                .arg(source)
                .arg("-o")
                .arg(output);
            command
        }
        (SourceLang::Cpp | SourceLang::C, AsmMode::Assembly) => {
            let mut command = Command::new("clang++");
            command
                .arg("-S")
                .arg("-O3")
                .arg("-masm=intel")
                .arg("-fno-asynchronous-unwind-tables")
                .arg(source)
                .arg("-o")
                .arg(output);
            command
        }
        (SourceLang::Cpp | SourceLang::C, AsmMode::Ir) => {
            let mut command = Command::new("clang++");
            command
                .arg("-S")
                .arg("-emit-llvm")
                .arg("-O3")
                .arg("-fno-asynchronous-unwind-tables")
                .arg(source)
                .arg("-o")
                .arg(output);
            command
        }
        (SourceLang::Zig, AsmMode::Assembly) => {
            let mut command = Command::new("zig");
            command
                .arg("build-obj")
                .arg(format!("-femit-asm={ASM_OUTPUT}"))
                .arg(format!("-femit-bin={ZIG_OBJECT}"))
                .arg("-OReleaseFast")
                .arg(source);
            command
        }
        (SourceLang::Zig, AsmMode::Ir) => {
            let mut command = Command::new("zig");
            command
                .arg("build-obj")
                .arg(format!("-femit-llvm-ir={IR_OUTPUT}"))
                .arg(format!("-femit-bin={ZIG_OBJECT}"))
                .arg("-OReleaseFast")
                .arg(source);
            command
        }
        (SourceLang::Other, _) => {
            return Err("This file is not a supported X-Ray source.".to_owned());
        }
    };

    if let Some(parent) = source.parent() {
        command.current_dir(parent);
    }
    let program = command.get_program().to_string_lossy().into_owned();
    let _ = std::fs::remove_file(output);
    let result = command
        .output()
        .map_err(|error| format!("Could not launch {program}: {error}"))?;
    if !result.status.success() {
        let mut message = String::from_utf8_lossy(&result.stderr).trim().to_owned();
        if message.is_empty() {
            message = String::from_utf8_lossy(&result.stdout).trim().to_owned();
        }
        if message.is_empty() {
            message = format!("{program} exited with {}.", result.status);
        }
        return Err(truncate(message, 2000));
    }

    let bytes = std::fs::read(output).map_err(|error| {
        format!(
            "The compiler finished without writing {}: {error}",
            output.display()
        )
    })?;
    let slice = if bytes.len() > MAX_LISTING_BYTES {
        &bytes[..MAX_LISTING_BYTES]
    } else {
        &bytes[..]
    };
    let listing = String::from_utf8_lossy(slice).into_owned();
    if listing.trim().is_empty() {
        return Err("The compiler produced an empty listing.".to_owned());
    }
    Ok(listing)
}

/// Cuts an error message at a character-safe boundary.
fn truncate(mut text: String, limit: usize) -> String {
    if text.len() <= limit {
        return text;
    }
    let mut cut = limit;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text.truncate(cut);
    text.push_str(" ...");
    text
}

/// Drops listing lines that carry no instruction value.
fn is_noise(trimmed: &str) -> bool {
    trimmed.starts_with(".cfi_")
        || trimmed.starts_with(".ident")
        || trimmed.starts_with(".file")
        || trimmed.starts_with(".size")
        || trimmed.starts_with(".type")
        || trimmed.starts_with(".p2align")
        || trimmed.starts_with(".addrsig")
        || (trimmed.starts_with(".section") && trimmed.contains(".note"))
}

/// Parses a listing into painted rows and a `.loc` source map.
fn parse_rows(listing: &str) -> Vec<AsmRow> {
    let mut rows = Vec::new();
    let mut source_line: Option<u32> = None;
    for raw in listing.lines() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with(".loc") {
            let mut parts = trimmed.split_whitespace();
            let _ = parts.next();
            let _ = parts.next();
            if let Some(line) = parts.next().and_then(|value| value.parse::<u32>().ok()) {
                source_line = Some(line);
            }
            continue;
        }
        if is_noise(trimmed) {
            continue;
        }
        rows.push(AsmRow {
            spans: tokenize(trimmed),
            source_line,
        });
    }
    rows
}

/// Returns the byte index where a trailing assembly comment starts.
fn comment_start(line: &str) -> Option<usize> {
    if let Some(index) = line.find("//") {
        return Some(index);
    }
    if let Some(index) = line.find(';') {
        return Some(index);
    }
    // `#` introduces a comment unless it prefixes an immediate such as `#42`.
    let bytes = line.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'#' {
            let next = bytes.get(index + 1).copied().unwrap_or(b' ');
            if !next.is_ascii_digit() {
                return Some(index);
            }
        }
    }
    None
}

/// Splits one line into syntax-classified spans.
fn tokenize(line: &str) -> Vec<(String, TokenKind)> {
    let split = comment_start(line);
    let (code, comment) = match split {
        Some(index) => (&line[..index], Some(&line[index..])),
        None => (line, None),
    };

    let mut spans: Vec<(String, TokenKind)> = Vec::new();
    let mut word = String::new();
    let mut first = true;
    for character in code.chars() {
        if character.is_alphanumeric()
            || matches!(
                character,
                '_' | '.' | '$' | '%' | '@' | '!' | ':' | '\''
            )
        {
            word.push(character);
        } else {
            flush_word(&mut word, &mut first, &mut spans);
            push_text(&mut spans, character);
        }
    }
    flush_word(&mut word, &mut first, &mut spans);

    if let Some(comment) = comment {
        let comment = comment.trim_end();
        if !comment.is_empty() {
            spans.push((comment.to_owned(), TokenKind::Comment));
        }
    }
    spans
}

/// Classifies and pushes the pending word, if any.
fn flush_word(
    word: &mut String,
    first: &mut bool,
    spans: &mut Vec<(String, TokenKind)>,
) {
    if word.is_empty() {
        return;
    }
    let kind = classify(word, *first);
    *first = false;
    spans.push((std::mem::take(word), kind));
}

/// Appends punctuation or whitespace, merging with the previous text span.
fn push_text(spans: &mut Vec<(String, TokenKind)>, character: char) {
    if let Some((last, TokenKind::Text)) = spans.last_mut() {
        last.push(character);
    } else {
        spans.push((character.to_string(), TokenKind::Text));
    }
}

/// Classifies one word of a listing line.
fn classify(word: &str, first: bool) -> TokenKind {
    if word.ends_with(':') {
        return TokenKind::Label;
    }
    if word.starts_with('.')
        && word
            .chars()
            .nth(1)
            .is_some_and(|character| character.is_alphabetic())
    {
        return TokenKind::Directive;
    }
    if is_register(word) {
        return TokenKind::Register;
    }
    if starts_number(word) {
        return TokenKind::Number;
    }
    if first
        && word.len() > 1
        && word.chars().all(|character| character.is_alphabetic())
    {
        return TokenKind::Mnemonic;
    }
    TokenKind::Text
}

/// True when a word looks like a numeric literal or immediate.
fn starts_number(word: &str) -> bool {
    let stripped = word.strip_prefix('-').or_else(|| word.strip_prefix('+'));
    let value = stripped.unwrap_or(word);
    value
        .chars()
        .next()
        .is_some_and(|character| character.is_ascii_digit())
}

/// Matches x86, AArch64 and RISC-V register spellings.
fn is_register(word: &str) -> bool {
    let lower = word.trim_start_matches('%').to_ascii_lowercase();
    if is_named_register(&lower) {
        return true;
    }
    if numbered_register(&lower, "r", 15)
        || numbered_register(&lower, "xmm", 31)
        || numbered_register(&lower, "ymm", 31)
        || numbered_register(&lower, "zmm", 31)
        || numbered_register(&lower, "k", 7)
        || numbered_register(&lower, "mm", 7)
        || numbered_register(&lower, "st", 7)
        || numbered_register(&lower, "cr", 15)
        || numbered_register(&lower, "dr", 15)
    {
        return true;
    }
    // x86 r8b / r8w / r8d forms.
    for suffix in ["b", "w", "d"] {
        if let Some(stem) = lower.strip_suffix(suffix) {
            if numbered_register(stem, "r", 15) {
                return true;
            }
        }
    }
    register_family(&lower, "x", 30)
        || register_family(&lower, "w", 30)
        || register_family(&lower, "v", 31)
        || register_family(&lower, "q", 31)
        || register_family(&lower, "d", 31)
        || register_family(&lower, "s", 31)
        || register_family(&lower, "h", 31)
        || register_family(&lower, "b", 31)
        || register_family(&lower, "f", 31)
        || register_family(&lower, "a", 7)
        || register_family(&lower, "t", 6)
}

/// Exact register names shared by the supported instruction sets.
fn is_named_register(word: &str) -> bool {
    const NAMES: &[&str] = &[
        "rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rsp", "rbp", "rip", "eip", "esp", "ebp",
        "eax", "ebx", "ecx", "edx", "esi", "edi", "ax", "bx", "cx", "dx", "si", "di", "sp",
        "bp", "al", "bl", "cl", "dl", "ah", "bh", "ch", "dh", "rflags", "eflags", "cs", "ds",
        "es", "fs", "gs", "ss", "xmm", "ymm", "zmm", "xzr", "wzr", "wsp", "pc", "lr", "fp",
        "ra", "gp", "tp", "zero",
    ];
    NAMES.contains(&word)
}

/// Matches `<prefix><digits>` up to an inclusive bound.
fn numbered_register(word: &str, prefix: &str, max: u32) -> bool {
    word.strip_prefix(prefix)
        .and_then(|digits| digits.parse::<u32>().ok())
        .is_some_and(|value| value <= max)
}

/// Matches `<prefix><digits>` while rejecting the bare prefix.
fn register_family(word: &str, prefix: &str, max: u32) -> bool {
    word.strip_prefix(prefix)
        .and_then(|digits| digits.parse::<u32>().ok())
        .is_some_and(|value| value <= max)
}
