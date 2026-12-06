#![allow(dead_code)]

// Rich Markdown renderer for NodHarness assistant messages.
//
// The renderer targets a spacious deep-obsidian reading column: generous body
// copy with a comfortable 1.45 line height, 18-22 px headings, bordered tables,
// inline code pills, syntax-highlighted fenced code blocks with Copy and Apply
// to Editor, blockquotes and rules. A single inline tokenizer powers paragraphs,
// list items, table cells, quotes and headings, so `**bold**` inside a bullet or
// an ordered item can never fall through as raw asterisks. The parser stays
// tolerant of partial Markdown so it can render while a model is streaming.
use egui::text::{LayoutJob, TextFormat};
use egui::{
    Align, Color32, CornerRadius, FontId, Id, Layout, RichText, Sense, Stroke, StrokeKind, Vec2,
};

use crate::modules::highlight;
use crate::modules::storage::Language;
use crate::modules::theme::palette;

// ---------------------------------------------------------------------------
// Deep obsidian reading palette
// ---------------------------------------------------------------------------

/// Main conversation canvas behind the document.
const CANVAS: Color32 = Color32::from_rgb(0x0B, 0x0B, 0x0E);
/// Quiet panel used by blockquotes.
const PANEL: Color32 = Color32::from_rgb(0x13, 0x13, 0x18);
/// Cards, tables and code frames.
const CARD: Color32 = Color32::from_rgb(0x18, 0x18, 0x1F);
/// Header strips and inline code fills.
const TILE: Color32 = Color32::from_rgb(0x1E, 0x1E, 0x26);
/// Subtle structural border.
const BORDER: Color32 = Color32::from_rgb(0x26, 0x26, 0x30);
/// Crisp primary text.
const TEXT: Color32 = Color32::from_rgb(0xF4, 0xF4, 0xF6);
/// Pure white used for emphasized runs and headings.
const EMPHASIS: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
/// Muted secondary text.
const TEXT_MUTED: Color32 = Color32::from_rgb(0xA1, 0xA1, 0xAA);
/// Tertiary text and quiet metadata.
const TEXT_DIM: Color32 = Color32::from_rgb(0x6E, 0x6E, 0x7A);

/// Conversation body size.
const BODY_SIZE: f32 = 15.5;
/// Comfortable body line height (1.45 of the font size).
const BODY_LINE: f32 = BODY_SIZE * 1.45;

/// Actions requested by the Markdown renderer.
#[derive(Default)]
pub struct MarkdownActions {
    /// Code the user asked to append to the open editor buffer.
    pub apply_code: Option<String>,
}

/// Renders one Markdown document into the current layout.
pub fn render(ui: &mut egui::Ui, text: &str, actions: &mut MarkdownActions) {
    let lines: Vec<&str> = text.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let trimmed = line.trim_start();

        if let Some(info) = trimmed.strip_prefix("```") {
            let language = info.trim().to_owned();
            let mut code = String::new();
            index += 1;
            while index < lines.len() {
                if lines[index].trim_start().starts_with("```") {
                    index += 1;
                    break;
                }
                code.push_str(lines[index]);
                code.push('\n');
                index += 1;
            }
            code_block(ui, &language, &code, actions);
            ui.add_space(14.0);
            continue;
        }

        if trimmed.starts_with('|') {
            let start = index;
            let mut rows: Vec<Vec<String>> = Vec::new();
            while index < lines.len() && lines[index].trim_start().starts_with('|') {
                let cells = split_row(lines[index]);
                if !is_separator_row(&cells) {
                    rows.push(cells);
                }
                index += 1;
            }
            if !rows.is_empty() {
                table(ui, start, &rows);
                ui.add_space(12.0);
            }
            continue;
        }

        if let Some((level, title)) = heading(trimmed) {
            let size = match level {
                1 => 22.0,
                2 => 20.0,
                _ => 18.0,
            };
            ui.add_space(if level == 1 { 16.0 } else { 12.0 });
            heading_label(ui, title, size);
            ui.add_space(6.0);
            index += 1;
            continue;
        }

        if is_rule(trimmed) {
            rule(ui);
            index += 1;
            continue;
        }

        if let Some(quote) = trimmed.strip_prefix('>') {
            egui::Frame::new()
                .fill(PANEL)
                .corner_radius(CornerRadius::same(10))
                .stroke(Stroke::new(1.0_f32, BORDER))
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    rich_label(ui, quote.trim(), 15.0);
                });
            ui.add_space(8.0);
            index += 1;
            continue;
        }

        if let Some((marker, indent, content)) = list_item(line) {
            list_line(ui, &marker, indent, content);
            index += 1;
            continue;
        }

        if trimmed.is_empty() {
            ui.add_space(6.0);
            index += 1;
            continue;
        }

        // Paragraph: merge consecutive plain lines into one wrapped flow.
        let mut paragraph = String::new();
        while index < lines.len() {
            let candidate = lines[index].trim();
            if candidate.is_empty() || starts_block(candidate) {
                break;
            }
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(candidate);
            index += 1;
        }
        if paragraph.is_empty() {
            paragraph.push_str(trimmed);
            index += 1;
        }
        rich_label(ui, &paragraph, BODY_SIZE);
        ui.add_space(8.0);
    }
}

/// True when a line starts a block the paragraph collector must not swallow.
fn starts_block(line: &str) -> bool {
    let trimmed = line.trim_start();
    trimmed.starts_with("```")
        || trimmed.starts_with('|')
        || trimmed.starts_with('>')
        || heading(trimmed).is_some()
        || is_rule(trimmed)
        || list_item(line).is_some()
}

/// Parses `#`, `##`, `###` headings. The space after the hashes is required.
fn heading(line: &str) -> Option<(usize, &str)> {
    let hashes = line.chars().take_while(|c| *c == '#').count();
    if hashes == 0 || hashes > 6 {
        return None;
    }
    let rest = line.get(hashes..)?.strip_prefix(' ')?;
    Some((hashes, rest.trim()))
}

/// True for a `---`, `***` or `___` horizontal rule.
fn is_rule(line: &str) -> bool {
    let compact: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    compact.len() >= 3 && compact.chars().all(|c| c == '-' || c == '*' || c == '_')
}

/// Parses a bullet or ordered list item, returning marker, indent and content.
fn list_item(line: &str) -> Option<(String, f32, &str)> {
    let trimmed = line.trim_start();
    let indent = ((line.len() - trimmed.len()) / 2) as f32 * 12.0;
    for marker in ["- ", "* ", "+ "] {
        if let Some(content) = trimmed.strip_prefix(marker) {
            return Some(("•".to_owned(), indent, content));
        }
    }
    let digits = trimmed.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        let rest = trimmed.get(digits..)?;
        for separator in [". ", ") "] {
            if let Some(content) = rest.strip_prefix(separator) {
                let marker = format!("{}.", trimmed.get(..digits).unwrap_or("1"));
                return Some((marker, indent, content));
            }
        }
    }
    None
}

/// Splits one `| a | b |` table row into trimmed cells.
fn split_row(line: &str) -> Vec<String> {
    let trimmed = line.trim().trim_matches('|');
    trimmed
        .split('|')
        .map(|cell| cell.trim().to_owned())
        .collect()
}

/// True for a `|---|---|` alignment row that is not rendered as data.
fn is_separator_row(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let trimmed = cell.trim();
            !trimmed.is_empty()
                && trimmed.chars().all(|c| c == '-' || c == ':')
                && trimmed.contains('-')
        })
}

/// Bordered table with a lifted header row and aligned, rich cells.
fn table(ui: &mut egui::Ui, index: usize, rows: &[Vec<String>]) {
    let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let id = Id::new(("nod_markdown_table", index));
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(14))
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::same(1))
        .show(ui, |ui| {
            egui::Grid::new(id)
                .num_columns(columns)
                .spacing([1.0, 1.0])
                .show(ui, |ui| {
                    for (row_index, row) in rows.iter().enumerate() {
                        let header = row_index == 0;
                        for column in 0..columns {
                            let text = row.get(column).map(String::as_str).unwrap_or("");
                            egui::Frame::new()
                                .fill(if header { TILE } else { CARD })
                                .inner_margin(egui::Margin::symmetric(12, 8))
                                .show(ui, |ui| {
                                    ui.set_min_size(Vec2::new(88.0, 20.0));
                                    ui.set_max_width(260.0);
                                    if header {
                                        heading_cell(ui, text);
                                    } else {
                                        rich_label(ui, text, 13.5);
                                    }
                                });
                        }
                        ui.end_row();
                    }
                });
        });
}

/// Fenced code block with a language header, Copy and Apply to Editor.
fn code_block(
    ui: &mut egui::Ui,
    language: &str,
    code: &str,
    actions: &mut MarkdownActions,
) {
    let body = code.trim_end_matches('\n');
    egui::Frame::new()
        .fill(CANVAS)
        .corner_radius(CornerRadius::same(14))
        .stroke(Stroke::new(1.0_f32, BORDER))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::Frame::new()
                .fill(TILE)
                .corner_radius(CornerRadius {
                    nw: 14,
                    ne: 14,
                    sw: 0,
                    se: 0,
                })
                .inner_margin(egui::Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let tag = if language.trim().is_empty() {
                            "text"
                        } else {
                            language.trim()
                        };
                        egui::Frame::new()
                            .fill(CARD)
                            .corner_radius(CornerRadius::same(palette::RADIUS_PILL))
                            .stroke(Stroke::new(1.0_f32, BORDER))
                            .inner_margin(egui::Margin::symmetric(10, 3))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(tag.to_ascii_lowercase())
                                        .color(palette::accent())
                                        .size(11.0)
                                        .monospace(),
                                );
                            });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if action_button(ui, "Apply to Editor").clicked() {
                                actions.apply_code = Some(body.to_owned());
                            }
                            if action_button(ui, "Copy").clicked() {
                                ui.ctx().copy_text(body.to_owned());
                            }
                        });
                    });
                });

            let font = FontId::monospace(13.0);
            let wrap_width = (ui.available_width() - 32.0).max(0.0);
            let job = highlight::layout_job(
                body,
                language_from_tag(language),
                font,
                wrap_width,
            );
            egui::Frame::new()
                .inner_margin(egui::Margin::symmetric(16, 14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(egui::Label::new(job).wrap());
                });
        });
}

/// Maps a fence tag such as `rust` or `tsx` to a highlighter language.
fn language_from_tag(tag: &str) -> Language {
    match tag.trim().to_ascii_lowercase().as_str() {
        "rust" | "rs" => Language::Rust,
        "cpp" | "c++" | "cc" | "cxx" | "hpp" | "hh" => Language::Cpp,
        "c" | "h" => Language::C,
        "go" | "golang" => Language::Go,
        "kotlin" | "kt" | "kts" => Language::Kotlin,
        "basic" | "bas" => Language::Basic,
        "python" | "py" => Language::Python,
        "html" | "htm" | "xml" => Language::Html,
        "css" | "scss" | "sass" => Language::Css,
        "js" | "javascript" | "jsx" => Language::Js,
        "ts" | "typescript" | "tsx" | "mts" | "cts" => Language::TypeScript,
        "wat" | "wast" | "wasm" => Language::WebAssembly,
        "asm" | "assembly" | "nasm" | "s" => Language::Assembly,
        "zig" => Language::Zig,
        "lua" => Language::Lua,
        "sql" | "postgresql" | "mysql" | "sqlite" => Language::Sql,
        "sh" | "bash" | "shell" | "zsh" => Language::Shell,
        "json" | "jsonc" => Language::Json,
        "markdown" | "md" => Language::Markdown,
        _ => Language::Other,
    }
}

// ---------------------------------------------------------------------------
// Inline rendering
// ---------------------------------------------------------------------------

/// Builds a base proportional text format with the comfortable line height.
fn base_format(size: f32, color: Color32) -> TextFormat {
    TextFormat {
        font_id: FontId::proportional(size),
        color,
        line_height: Some((size * 1.45 * 2.0).round() / 2.0),
        ..Default::default()
    }
}

/// Emphasized run: pure white with a hint of tracking so bold stays visible.
fn bold_format(size: f32) -> TextFormat {
    let mut format = base_format(size, EMPHASIS);
    format.extra_letter_spacing = 0.12;
    format
}

/// Appends one inline run, ignoring empty bodies.
fn append_run(job: &mut LayoutJob, text: &str, format: TextFormat) {
    if !text.is_empty() {
        job.append(text, 0.0, format);
    }
}

/// Tokenizes inline Markdown into a single wrapping `LayoutJob`.
///
/// Supports `**bold**`, `__bold__`, `*italic*`, `~~strike~~`, `` `code` `` and
/// `[label](url)`. Unclosed markers at the end of a streamed line are rendered
/// without their delimiter characters so the user never sees raw asterisks.
fn inline_job(text: &str, size: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let mut rest = text;

    while !rest.is_empty() {
        if rest.starts_with("**") {
            if let Some((body, tail)) = delimited(rest, "**") {
                append_run(&mut job, body, bold_format(size));
                rest = tail;
            } else {
                append_run(&mut job, &rest[2..], bold_format(size));
                rest = "";
            }
            continue;
        }

        if rest.starts_with("__") {
            if let Some((body, tail)) = delimited(rest, "__") {
                append_run(&mut job, body, bold_format(size));
                rest = tail;
                continue;
            }
        }

        if rest.starts_with("~~") {
            if let Some((body, tail)) = delimited(rest, "~~") {
                let mut format = base_format(size, TEXT_MUTED);
                format.strikethrough = Stroke::new(1.0_f32, TEXT_MUTED);
                append_run(&mut job, body, format);
                rest = tail;
                continue;
            }
        }

        if let Some(after) = rest.strip_prefix('`') {
            let mut format = base_format(size - 1.5, TEXT);
            format.font_id = FontId::monospace(size - 1.5);
            format.background = TILE;
            if let Some(offset) = after.find('`') {
                append_run(&mut job, &after[..offset], format);
                rest = &after[offset + 1..];
            } else {
                append_run(&mut job, after, format);
                rest = "";
            }
            continue;
        }

        if rest.starts_with('*') {
            if let Some((body, tail)) = italic_span(rest) {
                let mut format = base_format(size, TEXT);
                format.italics = true;
                append_run(&mut job, body, format);
                rest = tail;
                continue;
            }
        }

        if rest.starts_with('[') {
            if let Some((label, tail)) = link_span(rest) {
                let mut format = base_format(size, EMPHASIS);
                format.underline = Stroke::new(1.0_f32, TEXT_MUTED);
                append_run(&mut job, label, format);
                rest = tail;
                continue;
            }
        }

        // Plain text up to the next inline marker.
        let cut = next_marker(rest);
        append_run(&mut job, &rest[..cut], base_format(size, TEXT));
        rest = &rest[cut..];
    }

    job
}

/// Returns the first emphasis delimiter boundary after the current character.
fn next_marker(text: &str) -> usize {
    for (index, ch) in text.char_indices().skip(1) {
        if matches!(ch, '*' | '`' | '[' | '~' | '_') {
            return index;
        }
    }
    text.len()
}

/// Splits `marker body marker tail` without treating an empty body as emphasis.
fn delimited<'a>(text: &'a str, marker: &str) -> Option<(&'a str, &'a str)> {
    let after = text.strip_prefix(marker)?;
    let offset = after.find(marker)?;
    Some((&after[..offset], &after[offset + marker.len()..]))
}

/// Parses a single `*italic*` span, rejecting multiplication and bullets.
fn italic_span(text: &str) -> Option<(&str, &str)> {
    let after = text.strip_prefix('*')?;
    let first = after.chars().next()?;
    if first.is_whitespace() || after.starts_with('*') {
        return None;
    }
    let mut search = 0;
    while let Some(offset) = after[search..].find('*') {
        let position = search + offset;
        if position > 0 {
            let before = after[..position].chars().last();
            if before.map(|ch| !ch.is_whitespace()).unwrap_or(false) {
                return Some((&after[..position], &after[position + 1..]));
            }
        }
        search = position + 1;
        if search >= after.len() {
            break;
        }
    }
    None
}

/// Parses a `[label](target)` link, returning the visible label.
fn link_span(text: &str) -> Option<(&str, &str)> {
    let after = text.strip_prefix('[')?;
    let close = after.find("](")?;
    let end = after[close + 2..].find(')')?;
    let label = &after[..close];
    let tail = &after[close + 2 + end + 1..];
    Some((label, tail))
}

/// Adds one rich inline line with the renderer's wrapping rules.
fn rich_label(ui: &mut egui::Ui, text: &str, size: f32) {
    let job = inline_job(text, size);
    ui.add(egui::Label::new(job).wrap());
}

/// Headings keep their inline emphasis but use the display type ramp.
fn heading_label(ui: &mut egui::Ui, text: &str, size: f32) {
    let mut job = inline_job(text, size);
    for section in &mut job.sections {
        section.format.color = EMPHASIS;
    }
    ui.add(egui::Label::new(job).wrap());
}

/// Lifted header cell of a table.
fn heading_cell(ui: &mut egui::Ui, text: &str) {
    let mut job = inline_job(text, 13.5);
    for section in &mut job.sections {
        section.format.color = EMPHASIS;
    }
    ui.add(egui::Label::new(job).wrap());
}

/// One bullet or ordered list row with a rich, wrapping content column.
fn list_line(ui: &mut egui::Ui, marker: &str, indent: f32, content: &str) {
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if indent > 0.0 {
            ui.add_space(indent);
        }
        let marker_width = if marker == "•" { 16.0 } else { 28.0 };
        let (rect, _) = ui.allocate_exact_size(Vec2::new(marker_width, BODY_LINE), Sense::hover());
        if marker == "•" {
            ui.painter().circle_filled(
                egui::Pos2::new(rect.left() + 5.0, rect.center().y + 1.0),
                2.6,
                palette::accent(),
            );
        } else {
            ui.painter().text(
                egui::Pos2::new(rect.right() - 4.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                marker,
                FontId::monospace(13.0),
                TEXT_MUTED,
            );
        }
        rich_label(ui, content, BODY_SIZE);
    });
    ui.add_space(4.0);
}

/// Compact pill button used in the code block header.
fn action_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let font = FontId::proportional(11.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), TEXT_MUTED);
    let size = Vec2::new(galley.size().x + 26.0, 28.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = response.hovered();
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(palette::RADIUS_PILL),
        if hovered { TILE } else { CARD },
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(palette::RADIUS_PILL),
        Stroke::new(1.0_f32, BORDER),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        if hovered { TEXT } else { TEXT_MUTED },
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Thin horizontal rule.
fn rule(ui: &mut egui::Ui) {
    ui.add_space(6.0);
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 9.0), egui::Sense::hover());
    ui.painter().line_segment(
        [
            egui::pos2(rect.left(), rect.center().y),
            egui::pos2(rect.right(), rect.center().y),
        ],
        Stroke::new(1.0_f32, BORDER),
    );
    ui.add_space(6.0);
}
