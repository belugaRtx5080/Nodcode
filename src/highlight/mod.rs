// Syntax highlighting and text helpers.
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId};

use crate::modules::storage::Language;
use crate::modules::theme::palette;

/// Slightly deeper accent used for capitalized identifiers and types.
fn type_color() -> Color32 {
    palette::ACCENT.linear_multiply(0.82)
}

/// Accent used for callable names followed by a parenthesis.
fn function_color() -> Color32 {
    palette::TEXT
}

const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else", "enum",
    "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move",
    "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super", "trait", "true",
    "type", "unsafe", "use", "where", "while", "yield",
];

const CPP_KEYWORDS: &[&str] = &[
    "auto", "bool", "break", "case", "catch", "char", "class", "const", "constexpr", "continue",
    "default", "delete", "do", "double", "else", "enum", "explicit", "extern", "false", "float",
    "for", "friend", "if", "include", "inline", "int", "long", "namespace", "new", "noexcept",
    "nullptr", "operator", "override", "private", "protected", "public", "return", "short",
    "sizeof", "static", "struct", "switch", "template", "this", "throw", "true", "try",
    "typedef", "typename", "union", "unsigned", "using", "virtual", "void", "volatile", "while",
];

const JS_KEYWORDS: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "constructor", "continue",
    "debugger", "default", "delete", "do", "else", "export", "extends", "false", "finally", "for",
    "from", "function", "get", "if", "import", "in", "instanceof", "let", "new", "null", "of",
    "return", "set", "static", "super", "switch", "this", "throw", "true", "try", "typeof",
    "undefined", "var", "void", "while", "with", "yield",
];

const JSON_KEYWORDS: &[&str] = &["true", "false", "null"];

fn keywords(language: Language) -> &'static [&'static str] {
    match language {
        Language::Rust => RUST_KEYWORDS,
        Language::Cpp => CPP_KEYWORDS,
        Language::Js => JS_KEYWORDS,
        Language::Json => JSON_KEYWORDS,
        _ => &[],
    }
}

/// A run of source bytes painted with one color.
struct Spans {
    spans: Vec<(usize, usize, Color32)>,
}

impl Spans {
    fn new() -> Self {
        Self {
            spans: Vec::with_capacity(64),
        }
    }

    fn push(&mut self, start: usize, end: usize, color: Color32) {
        if start >= end {
            return;
        }
        if let Some(last) = self.spans.last_mut() {
            if last.1 == start && last.2 == color {
                last.1 = end;
                return;
            }
        }
        self.spans.push((start, end, color));
    }
}

fn char_at(text: &str, index: usize) -> Option<char> {
    text.get(index..)?.chars().next()
}

fn is_word_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '$'
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

fn is_punctuation(c: char) -> bool {
    matches!(
        c,
        '{' | '}'
            | '('
            | ')'
            | '['
            | ']'
            | '<'
            | '>'
            | ';'
            | ':'
            | ','
            | '.'
            | '='
            | '+'
            | '-'
            | '*'
            | '/'
            | '%'
            | '&'
            | '|'
            | '!'
            | '?'
            | '^'
            | '~'
            | '@'
            | '#'
            | '\\'
    )
}

fn line_end(text: &str, from: usize) -> usize {
    let mut i = from;
    while let Some(c) = char_at(text, i) {
        if c == '\n' {
            break;
        }
        i += c.len_utf8();
    }
    i
}

fn block_comment_end(text: &str, from: usize) -> usize {
    let mut i = from + 2;
    while i < text.len() {
        if text[i..].starts_with("*/") {
            return i + 2;
        }
        let Some(c) = char_at(text, i) else {
            break;
        };
        i += c.len_utf8();
    }
    text.len()
}

fn string_end(text: &str, from: usize, quote: char) -> usize {
    let mut i = from + quote.len_utf8();
    while let Some(c) = char_at(text, i) {
        if c == '\\' {
            i += c.len_utf8();
            if let Some(next) = char_at(text, i) {
                i += next.len_utf8();
            }
            continue;
        }
        if c == quote {
            return i + c.len_utf8();
        }
        if c == '\n' && quote != '`' {
            return i;
        }
        i += c.len_utf8();
    }
    text.len()
}

fn number_end(text: &str, from: usize) -> usize {
    let mut i = from;
    while let Some(c) = char_at(text, i) {
        if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
            i += c.len_utf8();
        } else {
            break;
        }
    }
    i
}

fn word_end(text: &str, from: usize) -> usize {
    let mut i = from;
    while let Some(c) = char_at(text, i) {
        if is_word_char(c) {
            i += c.len_utf8();
        } else {
            break;
        }
    }
    i
}

fn css_word_end(text: &str, from: usize) -> usize {
    let mut i = from;
    while let Some(c) = char_at(text, i) {
        if is_word_char(c) || c == '-' {
            i += c.len_utf8();
        } else {
            break;
        }
    }
    i
}

/// True when a Rust quote starts a character literal instead of a lifetime.
fn rust_char_literal(text: &str, from: usize) -> bool {
    let after = from + 1;
    match char_at(text, after) {
        Some('\\') => true,
        Some(c) => char_at(text, after + c.len_utf8()) == Some('\''),
        None => false,
    }
}

fn next_non_space(text: &str, from: usize) -> Option<char> {
    let mut i = from;
    while let Some(c) = char_at(text, i) {
        if c.is_whitespace() {
            i += c.len_utf8();
        } else {
            return Some(c);
        }
    }
    None
}

/// Paints comments, strings, numbers, keywords, types and function names.
fn scan_code(text: &str, language: Language, spans: &mut Spans) {
    let n = text.len();
    let mut i = 0;
    while i < n {
        let Some(c) = char_at(text, i) else {
            break;
        };

        if text[i..].starts_with("//") {
            let end = line_end(text, i);
            spans.push(i, end, palette::TEXT_MUTED);
            i = end;
            continue;
        }
        if text[i..].starts_with("/*") {
            let end = block_comment_end(text, i);
            spans.push(i, end, palette::TEXT_MUTED);
            i = end;
            continue;
        }

        if c == '"' || c == '\'' || (language == Language::Js && c == '`') {
            // A Rust lifetime starts with a quote but is not a character literal.
            let lifetime = language == Language::Rust
                && c == '\''
                && !rust_char_literal(text, i);
            if lifetime {
                spans.push(i, i + 1, palette::TEXT_MUTED);
                i += 1;
                continue;
            }
            let end = string_end(text, i, c);
            spans.push(i, end, palette::OK);
            i = end;
            continue;
        }

        if c.is_ascii_digit() {
            let end = number_end(text, i);
            spans.push(i, end, palette::WARN);
            i = end;
            continue;
        }

        if is_word_start(c) {
            let end = word_end(text, i);
            let word = &text[i..end];
            let color = if keywords(language).contains(&word) {
                palette::ACCENT
            } else if next_non_space(text, end) == Some('(') {
                function_color()
            } else if c.is_uppercase() {
                type_color()
            } else {
                palette::TEXT
            };
            spans.push(i, end, color);
            i = end;
            continue;
        }

        if is_punctuation(c) {
            spans.push(i, i + c.len_utf8(), palette::TEXT_MUTED);
        }
        i += c.len_utf8();
    }
}

/// Paints HTML comments, tags, attribute names and quoted values.
fn scan_html(text: &str, spans: &mut Spans) {
    let n = text.len();
    let mut i = 0;
    while i < n {
        if text[i..].starts_with("<!--") {
            let mut end = i + 4;
            while end < n && !text[end..].starts_with("-->") {
                end += char_at(text, end).map_or(1, |c| c.len_utf8());
            }
            let end = (end + 3).min(n);
            spans.push(i, end, palette::TEXT_MUTED);
            i = end;
            continue;
        }

        let Some(c) = char_at(text, i) else {
            break;
        };

        if c == '<' {
            let tag_start = i;
            spans.push(i, i + 1, palette::TEXT_MUTED);
            let mut j = i + 1;

            let starts_tag = matches!(
                char_at(text, j),
                Some(ch) if ch.is_alphabetic() || ch == '/' || ch == '!' || ch == '?'
            );
            if !starts_tag {
                i = j;
                continue;
            }

            if char_at(text, j) == Some('/') {
                spans.push(j, j + 1, palette::TEXT_MUTED);
                j += 1;
            }

            let mut name_start = j;
            while matches!(char_at(text, name_start), Some(ch) if ch.is_whitespace()) {
                let ch = char_at(text, name_start).unwrap_or(' ');
                name_start += ch.len_utf8();
            }
            if let Some(ch) = char_at(text, name_start) {
                if is_word_start(ch) {
                    let end = word_end(text, name_start);
                    spans.push(name_start, end, palette::ACCENT);
                    j = end;
                }
            }

            while j < n {
                let Some(ch) = char_at(text, j) else {
                    break;
                };
                if ch == '>' {
                    spans.push(j, j + 1, palette::TEXT_MUTED);
                    j += 1;
                    break;
                }
                if ch == '"' || ch == '\'' {
                    let end = string_end(text, j, ch);
                    spans.push(j, end, palette::OK);
                    j = end.max(j + ch.len_utf8());
                    continue;
                }
                if ch == '=' || ch == '/' {
                    spans.push(j, j + 1, palette::TEXT_MUTED);
                    j += 1;
                    continue;
                }
                if is_word_start(ch) {
                    let end = word_end(text, j);
                    spans.push(j, end, palette::TEXT);
                    j = end;
                    continue;
                }
                j += ch.len_utf8();
            }

            i = j.max(tag_start + 1);
            continue;
        }

        i += c.len_utf8();
    }
}

/// Paints CSS comments, selectors, properties, values and numbers.
fn scan_css(text: &str, spans: &mut Spans) {
    let n = text.len();
    let mut i = 0;
    let mut depth: i32 = 0;
    let mut in_value = false;

    while i < n {
        if text[i..].starts_with("/*") {
            let end = block_comment_end(text, i);
            spans.push(i, end, palette::TEXT_MUTED);
            i = end;
            continue;
        }

        let Some(c) = char_at(text, i) else {
            break;
        };

        if c == '"' || c == '\'' {
            let end = string_end(text, i, c);
            spans.push(i, end, palette::OK);
            i = end;
            continue;
        }

        if c.is_ascii_digit() {
            let end = number_end(text, i);
            spans.push(i, end, palette::WARN);
            i = end;
            continue;
        }

        match c {
            '{' => {
                depth += 1;
                in_value = false;
                spans.push(i, i + 1, palette::TEXT_MUTED);
                i += 1;
                continue;
            }
            '}' => {
                depth = (depth - 1).max(0);
                in_value = false;
                spans.push(i, i + 1, palette::TEXT_MUTED);
                i += 1;
                continue;
            }
            ':' => {
                in_value = true;
                spans.push(i, i + 1, palette::TEXT_MUTED);
                i += 1;
                continue;
            }
            ';' => {
                in_value = false;
                spans.push(i, i + 1, palette::TEXT_MUTED);
                i += 1;
                continue;
            }
            '#' | '.' | '@' => {
                spans.push(i, i + 1, palette::TEXT_MUTED);
                i += 1;
                continue;
            }
            _ => {}
        }

        if is_word_start(c) || (c == '-' && char_at(text, i + 1).is_some()) {
            if c == '-'
                && matches!(char_at(text, i + 1), Some(next) if next.is_ascii_digit())
            {
                spans.push(i, i + 1, palette::TEXT_MUTED);
                i += 1;
                continue;
            }
            let end = css_word_end(text, i);
            let is_property = !in_value && depth > 0 && next_non_space(text, end) == Some(':');
            let is_selector = depth == 0;
            let color = if is_property || is_selector {
                palette::ACCENT
            } else {
                palette::TEXT
            };
            spans.push(i, end, color);
            i = end;
            continue;
        }

        if is_punctuation(c) {
            spans.push(i, i + c.len_utf8(), palette::TEXT_MUTED);
        }
        i += c.len_utf8();
    }
}

/// Paints Markdown headings, inline code and muted markers.
fn scan_markdown(text: &str, spans: &mut Spans) {
    let n = text.len();
    let mut i = 0;
    let mut line_start = true;
    while i < n {
        let Some(c) = char_at(text, i) else {
            break;
        };
        if line_start && c == '#' {
            let end = line_end(text, i);
            spans.push(i, end, palette::ACCENT);
            line_start = false;
            i = end;
            continue;
        }
        line_start = false;

        if c == '`' {
            let mut end = i + 1;
            while end < n {
                if char_at(text, end) == Some('`') {
                    end += 1;
                    break;
                }
                end += char_at(text, end).map_or(1, |ch| ch.len_utf8());
            }
            spans.push(i, end, palette::OK);
            i = end;
            continue;
        }
        if matches!(c, '-' | '*' | '>' | '#') {
            spans.push(i, i + c.len_utf8(), palette::TEXT_MUTED);
            i += c.len_utf8();
            continue;
        }
        if c == '\n' {
            line_start = true;
        }
        i += c.len_utf8();
    }
}

/// Builds a highlighted layout job for the given source text.
pub fn layout_job(text: &str, language: Language, font_id: FontId, wrap_width: f32) -> LayoutJob {
    let mut spans = Spans::new();
    match language {
        Language::Html => scan_html(text, &mut spans),
        Language::Css => scan_css(text, &mut spans),
        Language::Markdown => scan_markdown(text, &mut spans),
        Language::Other => scan_code(text, Language::Other, &mut spans),
        other => scan_code(text, other, &mut spans),
    }

    let mut job = LayoutJob::default();
    job.wrap.max_width = if wrap_width > 0.0 && wrap_width.is_finite() {
        wrap_width
    } else {
        f32::INFINITY
    };

    let mut appended = 0;
    for (start, end, color) in spans.spans {
        if start > appended {
            append_span(&mut job, &text[appended..start], palette::TEXT, &font_id);
        }
        if end > start {
            append_span(&mut job, &text[start..end], color, &font_id);
        }
        appended = end.max(appended);
    }
    if appended < text.len() {
        append_span(&mut job, &text[appended..], palette::TEXT, &font_id);
    }
    job
}

fn append_span(job: &mut LayoutJob, text: &str, color: Color32, font_id: &FontId) {
    if text.is_empty() {
        return;
    }
    job.append(
        text,
        0.0,
        TextFormat {
            font_id: font_id.clone(),
            color,
            ..Default::default()
        },
    );
}

/// Quick-insert symbols available above the editor.
pub fn quick_symbols() -> &'static [&'static str] {
    &[
        "{", "}", "(", ")", "[", "]", ";", "=", "\"", "'", "<", ">", "/",
    ]
}

/// Checks bracket and quote balance for the Valid badge.
pub fn balanced(text: &str) -> bool {
    let mut stack: Vec<char> = Vec::new();
    let mut chars = text.chars().peekable();
    let mut in_line_comment = false;
    let mut in_block_comment = false;
    let mut quote: Option<char> = None;

    while let Some(c) = chars.next() {
        if in_line_comment {
            if c == '\n' {
                in_line_comment = false;
            }
            continue;
        }
        if in_block_comment {
            if c == '*' && chars.peek() == Some(&'/') {
                chars.next();
                in_block_comment = false;
            }
            continue;
        }
        if let Some(q) = quote {
            if c == '\\' {
                chars.next();
            } else if c == q || (c == '\n' && q != '`') {
                quote = None;
            }
            continue;
        }

        if c == '/' && chars.peek() == Some(&'/') {
            chars.next();
            in_line_comment = true;
            continue;
        }
        if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            in_block_comment = true;
            continue;
        }
        match c {
            '"' | '\'' | '`' => quote = Some(c),
            '(' | '[' | '{' => stack.push(c),
            ')' | ']' | '}' => {
                let expected = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if stack.pop() != Some(expected) {
                    return false;
                }
            }
            _ => {}
        }
    }

    stack.is_empty() && !in_block_comment
}

/// Converts a character offset into a 1-based (line, column) pair.
pub fn line_of_offset(text: &str, offset: usize) -> (usize, usize) {
    let mut line = 1;
    let mut column = 1;
    for (index, c) in text.chars().enumerate() {
        if index >= offset {
            break;
        }
        if c == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balanced_accepts_nested_pairs() {
        assert!(balanced("fn main() { let v = [1, (2)]; }"));
        assert!(balanced(""));
        assert!(balanced("{\n  \"a\": [1, 2]\n}"));
    }

    #[test]
    fn balanced_rejects_mismatch() {
        assert!(!balanced("(]"));
        assert!(!balanced("((())"));
        assert!(!balanced("}"));
        assert!(!balanced("/* unterminated"));
    }

    #[test]
    fn balanced_ignores_strings_and_comments() {
        assert!(balanced("let s = \"(]\"; // (\nlet t = '}';"));
        assert!(balanced("/* ( { [ */"));
        assert!(balanced("let s = \"(\"; let t = ')';"));
        assert!(!balanced("let s = \"(\"; )"));
    }

    #[test]
    fn line_of_offset_is_one_based() {
        let text = "one\ntwo\nthree";
        assert_eq!(line_of_offset(text, 0), (1, 1));
        assert_eq!(line_of_offset(text, 2), (1, 3));
        assert_eq!(line_of_offset(text, 3), (1, 4));
        assert_eq!(line_of_offset(text, 4), (2, 1));
        assert_eq!(line_of_offset(text, 7), (2, 4));
        assert_eq!(line_of_offset(text, 8), (3, 1));
        assert_eq!(line_of_offset(text, 9), (3, 2));
        assert_eq!(line_of_offset(text, text.chars().count()), (3, 6));
    }

    #[test]
    fn highlighting_preserves_every_character() {
        let samples = [
            (
                Language::Rust,
                "// comment\nfn main() { println!(\"hi {}\", 42); } /* block */\n",
            ),
            (
                Language::Cpp,
                "#include <vector>\nclass Foo { public: int x = 0x2A; };\n",
            ),
            (
                Language::Js,
                "const f = (x) => { return `v=${x}`; }; // tail\n",
            ),
            (
                Language::Html,
                "<!DOCTYPE html>\n<div class=\"card\" data-x='1'>Text &amp; more</div>\n<!-- note -->\n",
            ),
            (
                Language::Css,
                ".card, #id:hover { color: rgba(255, 255, 255, .5); /* muted */ }\n@media (max-width: 600px) { a { top: -1px; } }\n",
            ),
            (
                Language::Json,
                "{\n  \"name\": \"NodCode\",\n  \"count\": 12,\n  \"ok\": true\n}\n",
            ),
            (
                Language::Markdown,
                "# Title\n\nSome `inline` code and a list:\n- item\n> quote\n",
            ),
            (Language::Other, "plain text with (brackets) and 123 numbers\n"),
            (
                Language::Rust,
                "fn f<'a>(x: &'a str) -> char { let c = 'x'; let q = '\\n'; c }\n",
            ),
            (Language::Rust, "unicode: λ → 42\n"),
            (Language::Js, ""),
        ];

        for (language, text) in samples {
            let job = layout_job(
                text,
                language,
                FontId::monospace(13.0),
                f32::INFINITY,
            );
            assert_eq!(job.text, text, "language {language:?}");

            let mut rebuilt = String::new();
            let mut offset = 0;
            for section in &job.sections {
                assert_eq!(section.byte_range.start, offset);
                rebuilt.push_str(&text[section.byte_range.clone()]);
                offset = section.byte_range.end;
            }
            assert_eq!(offset, text.len());
            assert_eq!(rebuilt, text);
        }
    }
}
