// NodCode purple-black syntax highlighting.
//
// Every language is scanned by a small state machine instead of a naive word
// match. A token only receives its NodCode color when the construct is
// complete: an unclosed quote, a tag without `>`, an unknown CSS property or a
// half-typed keyword stays plain/broken until it is finished.
use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId};

use crate::modules::storage::Language;
use crate::modules::theme::palette;

impl Language {
    /// Detects the most likely language from raw buffer content.
    ///
    /// Used by the instant untitled scratchpad: a tab without a file extension
    /// keeps its highlighter and status badge in sync as the user types.
    pub fn detect_from_content(text: &str) -> Language {
        // Detection only needs the leading signatures, so the scan is bounded:
        // a 100 000-line scratchpad costs the same per keystroke as a snippet.
        let head: String = text.chars().take(8_192).collect();
        let lower = head.to_ascii_lowercase();
        if head.contains("<!DOCTYPE")
            || head.contains("<!doctype")
            || lower.contains("<html")
            || lower.contains("<div")
        {
            return Language::Html;
        }
        if lower.contains("(module") {
            return Language::WebAssembly;
        }
        if head.contains("use std::")
            || head.contains("fn ")
            || head.contains("let mut")
            || head.contains("impl ")
            || head.contains("println!")
            || head.contains("-> Result<")
        {
            return Language::Rust;
        }
        if head.contains("#include") || head.contains("std::") {
            return Language::Cpp;
        }
        if lower.contains("package main") || head.contains("func ") {
            return Language::Go;
        }
        if head.contains("interface ") {
            return Language::TypeScript;
        }
        if head.contains("function ")
            || head.contains("const ")
            || head.contains("=> ")
            || head.contains("console.")
            || (head.contains("import ") && head.contains(" from "))
        {
            return Language::Js;
        }
        if head.contains("def ") || head.contains("import ") {
            return Language::Python;
        }
        if head.contains("section .text")
            || head.contains("section .data")
            || head.contains("mov ")
        {
            return Language::Assembly;
        }
        if lower.trim_start().starts_with("select ")
            || lower.trim_start().starts_with("with ")
        {
            return Language::Sql;
        }
        if lower.trim_start().starts_with("# ")
            || lower.contains("\n## ")
            || lower.contains("\n- ")
        {
            return Language::Markdown;
        }
        Language::Other
    }

    /// Suggested file extension for a freshly saved untitled buffer.
    pub fn suggested_extension(self) -> &'static str {
        match self {
            Language::Rust => "rs",
            Language::Cpp => "cpp",
            Language::C => "c",
            Language::Go => "go",
            Language::Kotlin => "kt",
            Language::Basic => "bas",
            Language::Python => "py",
            Language::Html => "html",
            Language::Css => "css",
            Language::Js => "js",
            Language::TypeScript => "ts",
            Language::WebAssembly => "wat",
            Language::Assembly => "asm",
            Language::Zig => "zig",
            Language::Lua => "lua",
            Language::Sql => "sql",
            Language::Shell => "sh",
            Language::Json => "json",
            Language::Markdown => "md",
            Language::Other => "txt",
        }
    }
}

/// Control-flow keyword color.
pub const KEYWORD_CONTROL: Color32 = Color32::from_rgb(0xF4, 0x72, 0xB6);
/// Declaration and modifier keyword color.
pub const KEYWORD: Color32 = Color32::from_rgb(0xC0, 0x84, 0xFC);
/// Function definition name color.
pub const FUNCTION: Color32 = Color32::from_rgb(0xDD, 0xD6, 0xFE);
/// Function call and macro color.
pub const FUNCTION_CALL: Color32 = Color32::from_rgb(0xFD, 0xE0, 0x47);
/// Type, struct and class name color.
pub const TYPE: Color32 = Color32::from_rgb(0x60, 0xA5, 0xFA);
/// HTML/XML tag color.
pub const TAG: Color32 = TYPE;
/// HTML attribute and CSS property color.
pub const PROPERTY: Color32 = Color32::from_rgb(0x38, 0xBD, 0xF8);
/// String and character literal color.
pub const STRING: Color32 = Color32::from_rgb(0xFB, 0x92, 0x3C);
/// Numeric literal color.
pub const NUMBER: Color32 = Color32::from_rgb(0x4A, 0xDE, 0x80);
/// Comment color.
pub const COMMENT: Color32 = Color32::from_rgb(0x64, 0x5E, 0x82);
/// Incomplete or invalid construct color.
pub const BROKEN: Color32 = Color32::from_rgb(0x9B, 0x6C, 0x86);
/// Background behind a non-active find match.
pub const SEARCH_BG: Color32 = Color32::from_rgb(0x3B, 0x35, 0x1B);
/// Background behind the active find match.
pub const SEARCH_ACTIVE_BG: Color32 = Color32::from_rgb(0x6C, 0x5A, 0x18);

/// Every Rust keyword offered to autocomplete.
pub const RUST_KEYWORDS: &[&str] = &[
    "as", "async", "await", "break", "const", "continue", "crate", "default", "dyn", "else",
    "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "macro", "match",
    "mod", "move", "mut", "pub", "ref", "return", "self", "Self", "static", "struct", "super",
    "trait", "true", "type", "union", "unsafe", "use", "where", "while", "yield",
];

/// Rust control-flow keywords.
const RUST_CONTROL: &[&str] = &[
    "as", "async", "await", "break", "continue", "else", "for", "if", "in", "loop", "match",
    "move", "return", "unsafe", "where", "while", "yield",
];

/// Rust primitive types.
const RUST_TYPES: &[&str] = &[
    "bool", "char", "f32", "f64", "i8", "i16", "i32", "i64", "i128", "isize", "str", "u8",
    "u16", "u32", "u64", "u128", "usize",
];

/// Every C++ keyword offered to autocomplete.
pub const CPP_KEYWORDS: &[&str] = &[
    "alignas", "alignof", "auto", "bool", "break", "case", "catch", "char", "char16_t",
    "char32_t", "char8_t", "class", "co_await", "co_return", "co_yield", "const", "const_cast",
    "consteval", "constexpr", "constinit", "continue", "decltype", "default", "delete", "do",
    "double", "dynamic_cast", "else", "enum", "explicit", "export", "extern", "false", "final",
    "float", "for", "friend", "goto", "if", "inline", "int", "long", "mutable", "namespace",
    "new", "noexcept", "nullptr", "operator", "override", "private", "protected", "public",
    "register", "reinterpret_cast", "return", "short", "signed", "sizeof", "static",
    "static_assert", "static_cast", "struct", "switch", "template", "this", "throw", "true",
    "try", "typedef", "typeid", "typename", "union", "unsigned", "using", "virtual", "void",
    "volatile", "wchar_t", "while",
];

/// C++ control-flow keywords.
const CPP_CONTROL: &[&str] = &[
    "break", "case", "catch", "co_await", "co_return", "co_yield", "continue", "default", "do",
    "else", "for", "goto", "if", "return", "switch", "throw", "try", "while",
];

/// C++ primitive types.
const CPP_TYPES: &[&str] = &[
    "auto", "bool", "char", "char16_t", "char32_t", "char8_t", "double", "float", "int", "long",
    "short", "signed", "size_t", "unsigned", "void", "wchar_t",
];

/// Every JavaScript keyword offered to autocomplete.
pub const JS_KEYWORDS: &[&str] = &[
    "async", "await", "break", "case", "catch", "class", "const", "constructor", "continue",
    "debugger", "default", "delete", "do", "else", "export", "extends", "false", "finally",
    "for", "from", "function", "get", "if", "import", "in", "instanceof", "let", "new", "null",
    "of", "return", "set", "static", "super", "switch", "this", "throw", "true", "try",
    "typeof", "undefined", "var", "void", "while", "with", "yield",
];

/// JavaScript control-flow keywords.
const JS_CONTROL: &[&str] = &[
    "await", "break", "case", "catch", "continue", "default", "delete", "do", "else", "finally",
    "for", "if", "in", "instanceof", "of", "return", "switch", "throw", "try", "typeof", "void",
    "while", "with", "yield",
];

/// JavaScript type-like keywords.
const JS_TYPES: &[&str] = &["boolean", "number", "object", "string", "symbol", "unknown"];

/// Every TypeScript keyword offered to autocomplete.
pub const TYPESCRIPT_KEYWORDS: &[&str] = &[
    "abstract", "any", "as", "asserts", "async", "await", "bigint", "boolean", "break", "case",
    "catch", "class", "const", "constructor", "continue", "debugger", "declare", "default",
    "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for", "from",
    "function", "get", "global", "if", "implements", "import", "in", "infer", "instanceof",
    "interface", "is", "keyof", "let", "namespace", "never", "new", "null", "number", "object",
    "of", "override", "private", "protected", "public", "readonly", "require", "return",
    "satisfies", "set", "static", "string", "super", "switch", "symbol", "this", "throw", "true",
    "try", "type", "typeof", "undefined", "unique", "unknown", "var", "void", "while", "with",
    "yield", "Array", "Partial", "Promise", "Readonly", "Record", "Required",
];

/// TypeScript control-flow keywords.
const TYPESCRIPT_CONTROL: &[&str] = &[
    "as", "asserts", "await", "break", "case", "catch", "continue", "default", "delete", "do",
    "else", "finally", "for", "from", "if", "in", "instanceof", "is", "keyof", "of", "return",
    "satisfies", "throw", "try", "typeof", "while", "with", "yield",
];

/// TypeScript built-in types.
const TYPESCRIPT_TYPES: &[&str] = &[
    "any", "bigint", "boolean", "never", "number", "object", "string", "symbol", "unknown",
    "void", "Array", "Partial", "Promise", "Readonly", "Record", "Required",
];

/// Every WebAssembly text-format token offered to autocomplete.
pub const WASM_KEYWORDS: &[&str] = &[
    "module", "func", "param", "result", "export", "import", "memory", "table", "global",
    "local", "type", "data", "elem", "start", "mut", "block", "loop", "if", "then", "else",
    "end", "br", "br_if", "br_table", "call", "call_indirect", "return", "drop", "select",
    "unreachable", "nop", "i32.const", "i64.const", "f32.const", "f64.const", "i32.add",
    "i32.sub", "i32.mul", "i32.div_s", "i32.div_u", "i32.rem_s", "i32.and", "i32.or", "i32.xor",
    "i32.shl", "i32.shr_s", "i32.shr_u", "i32.eq", "i32.ne", "i32.lt_s", "i32.gt_s", "i32.le_s",
    "i32.ge_s", "i32.load", "i32.store", "i64.add", "i64.sub", "i64.mul", "i64.div_s",
    "i64.div_u", "i64.and", "i64.or", "i64.xor", "i64.eq", "i64.ne", "i64.load", "i64.store",
    "f32.add", "f32.sub", "f32.mul", "f32.div", "f32.load", "f32.store", "f64.add", "f64.sub",
    "f64.mul", "f64.div", "f64.load", "f64.store", "local.get", "local.set", "local.tee",
    "global.get", "global.set", "memory.size", "memory.grow", "data.drop", "table.get",
    "table.set", "elem.drop",
];

/// WebAssembly structural and control tokens.
const WASM_CONTROL: &[&str] = &[
    "module", "func", "param", "result", "export", "import", "memory", "table", "global",
    "local", "type", "data", "elem", "start", "block", "loop", "if", "then", "else", "end",
    "br", "br_if", "br_table", "call", "call_indirect", "return", "drop", "select",
];

/// WebAssembly value and reference types.
const WASM_TYPES: &[&str] = &[
    "i32", "i64", "f32", "f64", "v128", "funcref", "externref", "mut",
];

/// Every Assembly instruction offered to autocomplete (matched case-insensitively).
pub const ASSEMBLY_KEYWORDS: &[&str] = &[
    "mov", "movzx", "movsx", "lea", "push", "pop", "call", "ret", "jmp", "je", "jne", "jz",
    "jnz", "ja", "jb", "jae", "jbe", "jg", "jge", "jl", "jle", "cmp", "test", "add", "adc",
    "sub", "sbb", "mul", "imul", "div", "idiv", "inc", "dec", "xor", "and", "or", "not", "neg",
    "shl", "shr", "sal", "sar", "rol", "ror", "xchg", "syscall", "int", "nop", "leave", "enter",
    "cli", "sti", "hlt", "loop", "rep", "movsb", "movsq", "stosb", "stosq", "lodsb", "lodsq",
    "section", "global", "extern", "default", "bits", "align", "equ", "times", "db", "dw", "dd",
    "dq",
];

/// Assembly directives.
const ASSEMBLY_CONTROL: &[&str] = &[
    "section", "global", "extern", "default", "bits", "align", "equ", "times", "db", "dw", "dd",
    "dq",
];

/// Assembly general-purpose registers.
const ASSEMBLY_TYPES: &[&str] = &[
    "rax", "rbx", "rcx", "rdx", "rsi", "rdi", "rsp", "rbp", "rip", "eax", "ebx", "ecx", "edx",
    "esi", "edi", "esp", "ebp", "eip", "ax", "bx", "cx", "dx", "si", "di", "sp", "bp", "al",
    "bl", "cl", "dl", "ah", "bh", "ch", "dh", "r8", "r9", "r10", "r11", "r12", "r13", "r14",
    "r15", "r8b", "r9b", "r10b", "r11b", "r12b", "r13b", "r14b", "r15b", "r8w", "r9w", "r10w",
    "r11w", "r12w", "r13w", "r14w", "r15w", "r8d", "r9d", "r10d", "r11d", "r12d", "r13d",
    "r14d", "r15d",
];

/// Every Zig keyword offered to autocomplete.
pub const ZIG_KEYWORDS: &[&str] = &[
    "addrspace", "align", "allowzero", "and", "anyframe", "anytype", "asm", "async", "await",
    "break", "callconv", "catch", "comptime", "const", "continue", "defer", "else", "enum",
    "errdefer", "error", "export", "extern", "false", "fn", "for", "if", "inline", "linksection",
    "noalias", "noinline", "nosuspend", "null", "opaque", "or", "orelse", "packed", "pub",
    "resume", "return", "struct", "suspend", "switch", "test", "threadlocal", "true", "try",
    "union", "unreachable", "usingnamespace", "var", "volatile", "while", "@import", "@as",
    "@intCast", "@intFromEnum", "@floatFromInt", "@enumFromInt", "@ptrCast", "@bitCast",
    "@alignCast", "@constCast", "@TypeOf", "@typeInfo", "@sizeOf", "@alignOf", "@offsetOf",
    "@embedFile", "@This",
];

/// Zig control-flow keywords.
const ZIG_CONTROL: &[&str] = &[
    "and", "async", "await", "break", "catch", "continue", "defer", "else", "errdefer", "for",
    "if", "or", "orelse", "resume", "return", "suspend", "switch", "try", "unreachable",
    "while",
];

/// Zig built-in types.
const ZIG_TYPES: &[&str] = &[
    "bool", "void", "noreturn", "type", "anyerror", "anyopaque", "anyframe", "comptime_int",
    "comptime_float", "i8", "i16", "i32", "i64", "i128", "u8", "u16", "u32", "u64", "u128",
    "usize", "isize", "f16", "f32", "f64", "f80", "f128", "null", "true", "false", "c_char",
    "c_short", "c_ushort", "c_int", "c_uint", "c_long", "c_ulong", "c_longlong",
    "c_ulonglong",
];

/// Every Lua keyword offered to autocomplete.
pub const LUA_KEYWORDS: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "goto", "if",
    "in", "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
    "self", "print", "require", "pairs", "ipairs", "type", "tostring", "tonumber", "error",
    "assert", "pcall", "xpcall", "select", "setmetatable", "getmetatable", "rawget", "rawset",
];

/// Lua control-flow keywords.
const LUA_CONTROL: &[&str] = &[
    "and", "break", "do", "else", "elseif", "for", "goto", "if", "in", "not", "or", "repeat",
    "return", "then", "until", "while",
];

/// Lua built-in types and literals.
const LUA_TYPES: &[&str] = &["nil", "true", "false", "self"];

/// Every SQL keyword offered to autocomplete (matched case-insensitively).
pub const SQL_KEYWORDS: &[&str] = &[
    "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "CREATE",
    "TABLE", "ALTER", "DROP", "INDEX", "VIEW", "TRIGGER", "JOIN", "INNER", "LEFT", "RIGHT",
    "FULL", "OUTER", "CROSS", "ON", "GROUP", "BY", "ORDER", "HAVING", "LIMIT", "OFFSET",
    "UNION", "ALL", "DISTINCT", "AS", "AND", "OR", "NOT", "NULL", "IS", "IN", "LIKE",
    "BETWEEN", "EXISTS", "CASE", "WHEN", "THEN", "ELSE", "END", "PRIMARY", "KEY", "FOREIGN",
    "REFERENCES", "UNIQUE", "DEFAULT", "CHECK", "CONSTRAINT", "AUTOINCREMENT", "SERIAL",
    "BEGIN", "COMMIT", "ROLLBACK", "TRANSACTION", "WITH", "RETURNING", "CASCADE", "IF",
    "INTEGER", "INT", "TEXT", "VARCHAR", "CHAR", "BOOLEAN", "REAL", "DOUBLE", "DECIMAL",
    "NUMERIC", "DATE", "TIMESTAMP", "BLOB", "TRUE", "FALSE",
];

/// SQL control-flow and clause keywords.
const SQL_CONTROL: &[&str] = &[
    "SELECT", "FROM", "WHERE", "INSERT", "INTO", "VALUES", "UPDATE", "SET", "DELETE", "CREATE",
    "ALTER", "DROP", "JOIN", "ON", "GROUP", "ORDER", "HAVING", "LIMIT", "OFFSET", "UNION",
    "CASE", "WHEN", "THEN", "ELSE", "END", "BEGIN", "COMMIT", "ROLLBACK", "IF", "AND", "OR",
    "NOT", "IN", "LIKE", "BETWEEN", "EXISTS", "IS",
];

/// SQL types, literals and constraints.
const SQL_TYPES: &[&str] = &[
    "NULL", "TRUE", "FALSE", "INTEGER", "INT", "TEXT", "VARCHAR", "CHAR", "BOOLEAN", "REAL",
    "DOUBLE", "DECIMAL", "NUMERIC", "DATE", "TIMESTAMP", "BLOB", "SERIAL", "PRIMARY", "KEY",
    "FOREIGN", "REFERENCES", "UNIQUE", "DEFAULT", "CHECK", "CONSTRAINT",
];

/// Every Shell keyword and builtin offered to autocomplete.
pub const SHELL_KEYWORDS: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac",
    "in", "function", "select", "time", "break", "continue", "return", "exit", "export",
    "local", "readonly", "declare", "unset", "shift", "source", "alias", "eval", "exec",
    "trap", "set", "echo", "printf", "cd", "pwd", "read", "test", "true", "false", "sudo",
    "grep", "sed", "awk", "cat", "ls", "mkdir", "rm", "cp", "mv", "touch", "chmod", "chown",
    "curl", "wget", "git", "docker", "npm", "cargo", "python3",
];

/// Shell control-flow keywords.
const SHELL_CONTROL: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac",
    "in", "break", "continue", "return", "exit",
];

/// Shell declaration and assignment builtins.
const SHELL_TYPES: &[&str] = &[
    "export", "local", "readonly", "declare", "unset", "function", "true", "false",
];

/// Every C keyword offered to autocomplete.
pub const C_KEYWORDS: &[&str] = &[
    "auto", "break", "case", "char", "const", "continue", "default", "do", "double", "else",
    "enum", "extern", "float", "for", "goto", "if", "inline", "int", "long", "register",
    "restrict", "return", "short", "signed", "sizeof", "static", "struct", "switch", "typedef",
    "union", "unsigned", "void", "volatile", "while", "_Bool", "_Complex", "_Imaginary",
    "_Atomic", "_Static_assert", "_Thread_local",
];

/// C control-flow keywords.
const C_CONTROL: &[&str] = &[
    "break", "case", "continue", "default", "do", "else", "for", "goto", "if", "return",
    "switch", "while",
];

/// C primitive types.
const C_TYPES: &[&str] = &[
    "auto", "char", "double", "float", "int", "long", "short", "signed", "size_t", "unsigned",
    "void", "wchar_t",
];

/// Every Go keyword offered to autocomplete.
pub const GO_KEYWORDS: &[&str] = &[
    "break", "case", "chan", "const", "continue", "default", "defer", "else", "fallthrough",
    "for", "func", "go", "goto", "if", "import", "interface", "map", "package", "range",
    "return", "select", "struct", "switch", "type", "var", "any", "bool", "byte", "complex64",
    "complex128", "error", "float32", "float64", "int", "int8", "int16", "int32", "int64",
    "rune", "string", "uint", "uint8", "uint16", "uint32", "uint64", "uintptr",
];

/// Go control-flow keywords.
const GO_CONTROL: &[&str] = &[
    "break", "case", "continue", "default", "defer", "else", "fallthrough", "for", "go",
    "goto", "if", "range", "return", "select", "switch",
];

/// Go built-in types.
const GO_TYPES: &[&str] = &[
    "any", "bool", "byte", "complex64", "complex128", "error", "float32", "float64", "int",
    "int8", "int16", "int32", "int64", "rune", "string", "uint", "uint8", "uint16", "uint32",
    "uint64", "uintptr",
];

/// Every Kotlin keyword offered to autocomplete.
pub const KOTLIN_KEYWORDS: &[&str] = &[
    "as", "break", "class", "continue", "do", "else", "false", "for", "fun", "if", "in",
    "interface", "is", "null", "object", "package", "return", "super", "this", "throw", "true",
    "try", "typealias", "typeof", "val", "var", "when", "while", "by", "catch", "constructor",
    "delegate", "dynamic", "field", "file", "finally", "get", "import", "init", "param",
    "property", "receiver", "set", "setparam", "where", "actual", "abstract", "annotation",
    "companion", "const", "crossinline", "data", "enum", "expect", "external", "final", "infix",
    "inline", "inner", "internal", "lateinit", "noinline", "open", "operator", "out", "override",
    "private", "protected", "public", "reified", "sealed", "suspend", "tailrec", "vararg",
];

/// Kotlin control-flow keywords.
const KOTLIN_CONTROL: &[&str] = &[
    "as", "break", "continue", "do", "else", "for", "if", "in", "is", "return", "throw", "try",
    "when", "while", "catch", "finally",
];

/// Kotlin standard types.
const KOTLIN_TYPES: &[&str] = &[
    "Any", "Boolean", "Byte", "Char", "Double", "Float", "Int", "Long", "Nothing", "Short",
    "String", "Unit",
];

/// Every BASIC keyword offered to autocomplete (matched case-insensitively).
pub const BASIC_KEYWORDS: &[&str] = &[
    "PRINT", "DIM", "FOR", "NEXT", "SUB", "FUNCTION", "IF", "THEN", "END", "ELSE", "ELSEIF",
    "ENDIF", "WHILE", "WEND", "DO", "LOOP", "UNTIL", "SELECT", "CASE", "AS", "INTEGER",
    "STRING", "DOUBLE", "SINGLE", "LONG", "BOOLEAN", "LET", "REM", "GOSUB", "RETURN", "EXIT",
    "INPUT", "OPEN", "CLOSE", "DECLARE", "CONST", "SHARED", "STATIC", "BYREF", "BYVAL",
];

/// BASIC control-flow keywords.
const BASIC_CONTROL: &[&str] = &[
    "IF", "THEN", "ELSE", "ELSEIF", "ENDIF", "FOR", "NEXT", "WHILE", "WEND", "DO", "LOOP",
    "UNTIL", "SELECT", "CASE", "GOSUB", "RETURN", "EXIT",
];

/// BASIC standard types.
const BASIC_TYPES: &[&str] = &["INTEGER", "STRING", "DOUBLE", "SINGLE", "LONG", "BOOLEAN"];

/// Every Python keyword offered to autocomplete.
pub const PYTHON_KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class",
    "continue", "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if",
    "import", "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try",
    "while", "with", "yield", "match", "case", "self", "cls", "bool", "bytes", "bytearray",
    "complex", "dict", "float", "frozenset", "int", "list", "memoryview", "object", "range",
    "set", "slice", "str", "tuple", "type",
];

/// Python control-flow keywords.
const PYTHON_CONTROL: &[&str] = &[
    "and", "as", "assert", "async", "await", "break", "continue", "del", "elif", "else",
    "except", "finally", "for", "from", "global", "if", "in", "is", "lambda", "not", "or",
    "pass", "raise", "return", "try", "while", "with", "yield", "match", "case",
];

/// Python built-in types.
const PYTHON_TYPES: &[&str] = &[
    "bool", "bytes", "bytearray", "complex", "dict", "float", "frozenset", "int", "list",
    "memoryview", "object", "range", "set", "slice", "str", "tuple", "type",
];

/// Rust snippet completions.
const RUST_SNIPPETS: &[&str] = &[
    "fn main() {}",
    "println!()",
    "struct ",
    "impl ",
    "match ",
    "if let ",
    "for .. in ",
    "Vec::new()",
];

/// C++ snippet completions.
const CPP_SNIPPETS: &[&str] = &[
    "#include <iostream>",
    "std::cout << ",
    "int main()",
    "class ",
    "struct ",
    "std::vector<",
    "for (",
    "while (",
];

/// C snippet completions.
const C_SNIPPETS: &[&str] = &[
    "#include <stdio.h>",
    "int main(void)",
    "printf()",
    "scanf()",
    "struct ",
    "for (",
    "while (",
    "sizeof(",
];

/// Go snippet completions.
const GO_SNIPPETS: &[&str] = &[
    "package main",
    "func main() {}",
    "import \"fmt\"",
    "fmt.Println()",
    "if err != nil {}",
    "for i := range ",
    "go func() {}",
    "defer ",
];

/// Kotlin snippet completions.
const KOTLIN_SNIPPETS: &[&str] = &[
    "fun main() {}",
    "val ",
    "var ",
    "println()",
    "when ()",
    "data class ",
    "object ",
    "suspend fun ",
    "if (x != null) {}",
];

/// BASIC snippet completions.
const BASIC_SNIPPETS: &[&str] = &[
    "PRINT ",
    "DIM ",
    "FOR i = 1 TO ",
    "IF  THEN",
    "SUB ",
    "FUNCTION ",
    "INPUT ",
    "WHILE  WEND",
];

/// Python snippet completions.
const PYTHON_SNIPPETS: &[&str] = &[
    "def ",
    "class ",
    "import ",
    "from  import ",
    "async def ",
    "await ",
    "if __name__ == \"__main__\":",
    "for  in ",
    "with ",
    "try:\n    pass\nexcept Exception:\n    pass",
];

/// JavaScript snippet completions.
const JS_SNIPPETS: &[&str] = &[
    "function ",
    "const ",
    "let ",
    "async function ",
    "await ",
    "console.log()",
    "=> {}",
    "document.querySelector()",
    "try {\n} catch (error) {\n}",
];

/// TypeScript snippet completions.
const TYPESCRIPT_SNIPPETS: &[&str] = &[
    "interface  {\n}",
    "type  = ",
    "enum  {\n}",
    "const : string = ",
    "async function () {\n}",
    "export ",
    "implements ",
    "readonly ",
    "Promise<",
    "Record<string, unknown>",
    "console.log()",
];

/// WebAssembly text-format snippet completions.
const WASM_SNIPPETS: &[&str] = &[
    "(module\n)",
    "(func (param ) (result ))",
    "(export \"\" (func ))",
    "(memory 1)",
    "(local $var i32)",
    "i32.const 0",
    "local.get 0",
    "call ",
    ";; comment",
];

/// Assembly snippet completions.
const ASSEMBLY_SNIPPETS: &[&str] = &[
    "section .text",
    "section .data",
    "global _start",
    "_start:",
    "mov rax, ",
    "lea rdi, [rel ]",
    "push rbp",
    "pop rbp",
    "cmp rax, ",
    "syscall",
    "ret",
];

/// Zig snippet completions.
const ZIG_SNIPPETS: &[&str] = &[
    "const std = @import(\"std\");",
    "pub fn main() void {\n}",
    "pub fn main() !void {\n}",
    "var  = ",
    "const  = ",
    "comptime ",
    "defer ",
    "try ",
    "catch |err| ",
];

/// Lua snippet completions.
const LUA_SNIPPETS: &[&str] = &[
    "local  = ",
    "local function () end",
    "function () end",
    "if  then\nend",
    "for i = 1,  do\nend",
    "print()",
    "require(\"\")",
    "return ",
];

/// SQL snippet completions.
const SQL_SNIPPETS: &[&str] = &[
    "SELECT * FROM ",
    "SELECT  FROM  WHERE ;",
    "INSERT INTO  () VALUES ();",
    "UPDATE  SET  WHERE ;",
    "DELETE FROM  WHERE ;",
    "CREATE TABLE  ();",
    "JOIN  ON ",
    "GROUP BY ",
    "ORDER BY ",
];

/// Shell snippet completions.
const SHELL_SNIPPETS: &[&str] = &[
    "#!/usr/bin/env bash",
    "set -euo pipefail",
    "if [  ]; then\nfi",
    "for  in ; do\ndone",
    "while  do\ndone",
    "echo \"\"",
    "export  = ",
    "local  = ",
    "function () {\n}",
    "$()",
];

/// HTML snippet completions.
const HTML_SNIPPETS: &[&str] = &[
    "<!DOCTYPE html>",
    "<div class=\"\"></div>",
    "<script src=\"\"></script>",
    "<link rel=\"stylesheet\" href=\"\">",
    "<main></main>",
    "<section></section>",
    "<button></button>",
];

/// CSS snippet completions.
const CSS_SNIPPETS: &[&str] = &[
    "display: flex;",
    "color: ;",
    "background: ;",
    "grid-template-columns: ;",
    "@media (max-width: 600px) { }",
    ":root { }",
    "transition: ;",
    "box-shadow: ;",
];

/// JSON snippet completions.
const JSON_SNIPPETS: &[&str] = &["\"key\": ", "{}", "[]", "true", "false", "null"];

/// Markdown snippet completions.
const MARKDOWN_SNIPPETS: &[&str] = &["# ", "## ", "- ", "```", "[text](url)", "**bold**", "> "];

/// Snippet completions offered by the popup for a language.
pub fn snippet_completions(language: Language) -> &'static [&'static str] {
    match language {
        Language::Rust => RUST_SNIPPETS,
        Language::Cpp => CPP_SNIPPETS,
        Language::C => C_SNIPPETS,
        Language::Go => GO_SNIPPETS,
        Language::Kotlin => KOTLIN_SNIPPETS,
        Language::Basic => BASIC_SNIPPETS,
        Language::Python => PYTHON_SNIPPETS,
        Language::Js => JS_SNIPPETS,
        Language::TypeScript => TYPESCRIPT_SNIPPETS,
        Language::WebAssembly => WASM_SNIPPETS,
        Language::Assembly => ASSEMBLY_SNIPPETS,
        Language::Zig => ZIG_SNIPPETS,
        Language::Lua => LUA_SNIPPETS,
        Language::Sql => SQL_SNIPPETS,
        Language::Shell => SHELL_SNIPPETS,
        Language::Html => HTML_SNIPPETS,
        Language::Css => CSS_SNIPPETS,
        Language::Json => JSON_SNIPPETS,
        Language::Markdown => MARKDOWN_SNIPPETS,
        Language::Other => &[],
    }
}

/// JSON literals.
pub const JSON_KEYWORDS: &[&str] = &["false", "null", "true"];

/// Shared empty token set.
const NO_TOKENS: &[&str] = &[];

/// HTML tags offered to autocomplete.
pub const HTML_TAGS: &[&str] = &[
    "a", "abbr", "address", "article", "aside", "audio", "b", "blockquote", "body", "br",
    "button", "canvas", "code", "div", "em", "fieldset", "figcaption", "figure", "footer",
    "form", "h1", "h2", "h3", "h4", "h5", "h6", "head", "header", "hr", "html", "i", "iframe",
    "img", "input", "label", "li", "link", "main", "meta", "nav", "ol", "option", "p", "pre",
    "script", "section", "select", "small", "source", "span", "strong", "style", "svg", "table",
    "tbody", "td", "template", "textarea", "tfoot", "th", "thead", "title", "tr", "ul", "video",
];

/// Common CSS properties. Anything outside this set is treated as broken until
/// it is corrected, which is what makes the highlighter feel like NodCode.
pub const CSS_PROPERTIES: &[&str] = &[
    "align-content", "align-items", "align-self", "animation", "animation-delay",
    "animation-direction", "animation-duration", "animation-fill-mode",
    "animation-iteration-count", "animation-name", "animation-play-state",
    "animation-timing-function", "appearance", "aspect-ratio", "backdrop-filter",
    "background", "background-attachment", "background-clip", "background-color",
    "background-image", "background-position", "background-repeat", "background-size",
    "border", "border-bottom", "border-bottom-color", "border-bottom-left-radius",
    "border-bottom-right-radius", "border-bottom-style", "border-bottom-width",
    "border-collapse", "border-color", "border-left", "border-radius", "border-right",
    "border-spacing", "border-style", "border-top", "border-top-left-radius",
    "border-top-right-radius", "border-top-style", "border-top-width", "border-width",
    "bottom", "box-shadow", "box-sizing", "caption-side", "caret-color", "clear", "clip-path",
    "color", "column-gap", "columns", "content", "cursor", "direction", "display", "filter",
    "flex", "flex-basis", "flex-direction", "flex-flow", "flex-grow", "flex-shrink",
    "flex-wrap", "float", "font", "font-family", "font-feature-settings", "font-size",
    "font-style", "font-variant", "font-weight", "gap", "grid", "grid-area",
    "grid-auto-columns", "grid-auto-flow", "grid-auto-rows", "grid-column", "grid-column-end",
    "grid-column-start", "grid-gap", "grid-row", "grid-row-end", "grid-row-start",
    "grid-template", "grid-template-areas", "grid-template-columns", "grid-template-rows",
    "height", "inset", "isolation", "justify-content", "justify-items", "justify-self", "left",
    "letter-spacing", "line-height", "list-style", "list-style-image", "list-style-position",
    "list-style-type", "margin", "margin-bottom", "margin-left", "margin-right", "margin-top",
    "mask", "max-height", "max-width", "min-height", "min-width", "mix-blend-mode",
    "object-fit", "object-position", "opacity", "order", "outline", "outline-color",
    "outline-offset", "outline-style", "outline-width", "overflow", "overflow-x", "overflow-y",
    "padding", "padding-bottom", "padding-left", "padding-right", "padding-top", "perspective",
    "place-content", "place-items", "place-self", "pointer-events", "position", "resize",
    "right", "rotate", "row-gap", "scale", "scroll-behavior", "scrollbar-color",
    "scrollbar-width", "text-align", "text-decoration", "text-indent", "text-overflow",
    "text-shadow", "text-transform", "top", "transform", "transform-origin", "transition",
    "transition-delay", "transition-duration", "transition-property",
    "transition-timing-function", "translate", "user-select", "vertical-align", "visibility",
    "white-space", "width", "will-change", "word-break", "word-spacing", "z-index", "zoom",
];

/// CSS at-rules offered to autocomplete.
pub const CSS_AT_RULES: &[&str] = &[
    "charset", "container", "font-face", "import", "keyframes", "layer", "media", "namespace",
    "page", "property", "scope", "starting-style", "supports",
];

/// Keywords that are valid CSS values.
const CSS_VALUE_KEYWORDS: &[&str] = &[
    "auto", "block", "bold", "bottom", "center", "column", "contents", "currentColor",
    "dashed", "default", "dotted", "fixed", "flex", "grid", "hidden", "inherit", "initial",
    "inline", "italic", "left", "lowercase", "none", "normal", "nowrap", "pointer", "relative",
    "revert", "right", "row", "scroll", "solid", "space-around", "space-between",
    "space-evenly", "start", "static", "sticky", "stretch", "top", "transparent", "unset",
    "uppercase", "visible", "wrap",
];

/// Keyword completions for a language.
pub fn keyword_completions(language: Language) -> &'static [&'static str] {
    match language {
        Language::Rust => RUST_KEYWORDS,
        Language::Cpp => CPP_KEYWORDS,
        Language::C => C_KEYWORDS,
        Language::Go => GO_KEYWORDS,
        Language::Kotlin => KOTLIN_KEYWORDS,
        Language::Basic => BASIC_KEYWORDS,
        Language::Python => PYTHON_KEYWORDS,
        Language::Js => JS_KEYWORDS,
        Language::TypeScript => TYPESCRIPT_KEYWORDS,
        Language::WebAssembly => WASM_KEYWORDS,
        Language::Assembly => ASSEMBLY_KEYWORDS,
        Language::Zig => ZIG_KEYWORDS,
        Language::Lua => LUA_KEYWORDS,
        Language::Sql => SQL_KEYWORDS,
        Language::Shell => SHELL_KEYWORDS,
        Language::Json => JSON_KEYWORDS,
        _ => &[],
    }
}

/// Resolves a keyword color, or `None` when the word is not a keyword.
fn keyword_color(language: Language, word: &str) -> Option<Color32> {
    let (keywords, control, types) = match language {
        Language::Rust => (RUST_KEYWORDS, RUST_CONTROL, RUST_TYPES),
        Language::Cpp => (CPP_KEYWORDS, CPP_CONTROL, CPP_TYPES),
        Language::C => (C_KEYWORDS, C_CONTROL, C_TYPES),
        Language::Go => (GO_KEYWORDS, GO_CONTROL, GO_TYPES),
        Language::Kotlin => (KOTLIN_KEYWORDS, KOTLIN_CONTROL, KOTLIN_TYPES),
        Language::Basic => (BASIC_KEYWORDS, BASIC_CONTROL, BASIC_TYPES),
        Language::Python => (PYTHON_KEYWORDS, PYTHON_CONTROL, PYTHON_TYPES),
        Language::Js => (JS_KEYWORDS, JS_CONTROL, JS_TYPES),
        Language::TypeScript => (
            TYPESCRIPT_KEYWORDS,
            TYPESCRIPT_CONTROL,
            TYPESCRIPT_TYPES,
        ),
        Language::WebAssembly => (WASM_KEYWORDS, WASM_CONTROL, WASM_TYPES),
        Language::Assembly => (ASSEMBLY_KEYWORDS, ASSEMBLY_CONTROL, ASSEMBLY_TYPES),
        Language::Zig => (ZIG_KEYWORDS, ZIG_CONTROL, ZIG_TYPES),
        Language::Lua => (LUA_KEYWORDS, LUA_CONTROL, LUA_TYPES),
        Language::Sql => (SQL_KEYWORDS, SQL_CONTROL, SQL_TYPES),
        Language::Shell => (SHELL_KEYWORDS, SHELL_CONTROL, SHELL_TYPES),
        Language::Json => (JSON_KEYWORDS, NO_TOKENS, NO_TOKENS),
        _ => return None,
    };
    let case_insensitive = matches!(
        language,
        Language::Basic | Language::Sql | Language::Assembly
    );
    let contains = |list: &[&str]| {
        if case_insensitive {
            list.iter().any(|entry| entry.eq_ignore_ascii_case(word))
        } else {
            list.contains(&word)
        }
    };
    if contains(control) {
        Some(KEYWORD_CONTROL)
    } else if contains(types) {
        Some(TYPE)
    } else if contains(keywords) {
        Some(KEYWORD)
    } else {
        None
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

fn skip_spaces(text: &str, from: usize) -> usize {
    let mut i = from;
    while let Some(c) = char_at(text, i) {
        if c.is_whitespace() {
            i += c.len_utf8();
        } else {
            break;
        }
    }
    i
}

fn next_non_space_index(text: &str, from: usize) -> Option<(usize, char)> {
    let i = skip_spaces(text, from);
    char_at(text, i).map(|c| (i, c))
}

fn next_non_space(text: &str, from: usize) -> Option<char> {
    next_non_space_index(text, from).map(|(_, c)| c)
}

/// Skips whitespace and block comments between two CSS tokens.
fn next_meaningful(text: &str, from: usize) -> Option<(usize, char)> {
    let mut i = from;
    loop {
        let (at, c) = next_non_space_index(text, i)?;
        if text[at..].starts_with("/*") {
            let rest = &text[at + 2..];
            match rest.find("*/") {
                Some(offset) => {
                    i = at + 2 + offset + 2;
                    continue;
                }
                None => return None,
            }
        }
        return Some((at, c));
    }
}

fn block_comment_end(text: &str, from: usize) -> (usize, bool) {
    let mut i = from + 2;
    while i < text.len() {
        if text[i..].starts_with("*/") {
            return (i + 2, true);
        }
        i += char_at(text, i).map_or(1, |c| c.len_utf8());
    }
    (text.len(), false)
}

/// Result of scanning a quoted literal.
struct Quoted {
    end: usize,
    closed: bool,
}

fn scan_string(text: &str, start: usize, quote: char, multiline: bool) -> Quoted {
    let mut i = start + quote.len_utf8();
    while let Some(c) = char_at(text, i) {
        if c == '\\' {
            i += c.len_utf8();
            if let Some(next) = char_at(text, i) {
                i += next.len_utf8();
            }
            continue;
        }
        if c == quote {
            return Quoted {
                end: i + c.len_utf8(),
                closed: true,
            };
        }
        if c == '\n' && !multiline {
            return Quoted { end: i, closed: false };
        }
        i += c.len_utf8();
    }
    Quoted {
        end: text.len(),
        closed: false,
    }
}

fn number_end(text: &str, from: usize) -> usize {
    let mut i = from;
    let mut seen_dot = false;
    while let Some(c) = char_at(text, i) {
        if c.is_ascii_alphanumeric() || c == '_' {
            i += c.len_utf8();
            seen_dot = false;
        } else if c == '.' {
            if text[i..].starts_with("..") || seen_dot {
                break;
            }
            seen_dot = true;
            i += 1;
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
        if c.is_alphanumeric() || c == '_' || c == '-' {
            i += c.len_utf8();
        } else {
            break;
        }
    }
    i
}

fn is_css_word_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == '-'
}

/// Reads the word immediately before `from`, ignoring whitespace.
fn previous_word(text: &str, from: usize) -> Option<&str> {
    let mut end = from;
    loop {
        let c = text[..end].chars().next_back()?;
        if c.is_whitespace() {
            end -= c.len_utf8();
        } else {
            break;
        }
    }
    let mut start = end;
    while start > 0 {
        let c = text[..start].chars().next_back()?;
        if is_word_char(c) {
            start -= c.len_utf8();
        } else {
            break;
        }
    }
    if start == end {
        None
    } else {
        Some(&text[start..end])
    }
}

fn is_type_declaration(previous: Option<&str>) -> bool {
    matches!(
        previous,
        Some(
            "struct"
                | "enum"
                | "trait"
                | "class"
                | "union"
                | "impl"
                | "namespace"
                | "type"
                | "interface"
        )
    )
}

/// Detects a Rust raw string starting at `start`.
fn rust_raw_string(text: &str, start: usize) -> Option<(usize, bool)> {
    let first = char_at(text, start)?;
    let mut i = start;
    if first == 'b' || first == 'c' {
        i += first.len_utf8();
        if char_at(text, i) != Some('r') {
            return None;
        }
    } else if first != 'r' {
        return None;
    }
    i += 1;
    let mut hashes = 0usize;
    while char_at(text, i) == Some('#') {
        hashes += 1;
        i += 1;
    }
    if char_at(text, i) != Some('"') {
        return None;
    }
    i += 1;
    while i < text.len() {
        if char_at(text, i) == Some('"') {
            let mut k = i + 1;
            let mut seen = 0usize;
            while seen < hashes && char_at(text, k) == Some('#') {
                seen += 1;
                k += 1;
            }
            if seen == hashes {
                return Some((k, true));
            }
        }
        i += char_at(text, i).map_or(1, |c| c.len_utf8());
    }
    Some((text.len(), false))
}

/// Paints comments, strings, numbers, keywords, types and function names.
fn scan_code(text: &str, language: Language, spans: &mut Spans) {
    let n = text.len();
    let mut i = 0usize;
    let mut at_line_start = true;

    while i < n {
        let Some(c) = char_at(text, i) else {
            break;
        };

        if c == '\n' {
            at_line_start = true;
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        let was_line_start = at_line_start;
        at_line_start = false;

        // Lua block comments use `--[[ ... ]]` and must be checked before the
        // `--` line comment.
        if language == Language::Lua && text[i..].starts_with("--[[") {
            let from = i + 4;
            let (end, closed) = match text[from..].find("]]") {
                Some(offset) => (from + offset + 2, true),
                None => (n, false),
            };
            spans.push(i, end, if closed { COMMENT } else { BROKEN });
            i = end;
            continue;
        }

        // Line comments differ per language: Python and Shell use `#`, BASIC
        // uses `'`, Lua and SQL use `--`, Assembly uses `;` or `#`, and the
        // C and JavaScript family uses `//`.
        let line_comment = match language {
            Language::Python | Language::Shell => c == '#',
            Language::Basic => c == '\'',
            Language::Lua | Language::Sql => text[i..].starts_with("--"),
            Language::Assembly => c == ';' || c == '#',
            _ => text[i..].starts_with("//"),
        };
        if line_comment {
            let end = line_end(text, i);
            spans.push(i, end, COMMENT);
            i = end;
            continue;
        }
        if language == Language::Basic && was_line_start {
            let end = word_end(text, i);
            if end > i && text[i..end].eq_ignore_ascii_case("rem") {
                let end = line_end(text, i);
                spans.push(i, end, COMMENT);
                i = end;
                continue;
            }
        }
        if matches!(
            language,
            Language::Rust
                | Language::Cpp
                | Language::C
                | Language::Go
                | Language::Kotlin
                | Language::Js
                | Language::TypeScript
                | Language::Sql
        ) && text[i..].starts_with("/*")
        {
            let (end, closed) = block_comment_end(text, i);
            spans.push(i, end, if closed { COMMENT } else { BROKEN });
            i = end;
            continue;
        }

        // C and C++ preprocessor directives only count at the start of a line.
        if matches!(language, Language::Cpp | Language::C) && was_line_start && c == '#' {
            let end = word_end(text, i + 1);
            if end > i + 1 {
                let directive = &text[i + 1..end];
                spans.push(i, end, KEYWORD_CONTROL);
                i = end;
                if directive == "include" || directive == "import" {
                    if let Some((at, open)) = next_non_space_index(text, i) {
                        if open == '<' {
                            match text[at..].find('>') {
                                Some(offset) => {
                                    let close = at + offset + 1;
                                    spans.push(at, close, STRING);
                                    i = close;
                                }
                                None => {
                                    let close = line_end(text, at);
                                    spans.push(at, close, BROKEN);
                                    i = close;
                                }
                            }
                        } else if open == '"' || open == '\'' {
                            let quoted = scan_string(text, at, open, false);
                            spans.push(at, quoted.end, if quoted.closed { STRING } else { BROKEN });
                            i = quoted.end;
                        }
                    }
                }
                continue;
            }
        }

        // Rust attributes: `#[derive(...)]`.
        if language == Language::Rust && c == '#' && char_at(text, i + 1) == Some('[') {
            let mut end = skip_spaces(text, i + 2);
            while let Some(ch) = char_at(text, end) {
                if is_word_char(ch) || ch == ':' || ch == '-' {
                    end += ch.len_utf8();
                } else {
                    break;
                }
            }
            let end = end.max(i + 2);
            spans.push(i, end, PROPERTY);
            i = end;
            continue;
        }

        // Python decorators: `@app.route`.
        if language == Language::Python && c == '@' {
            let mut end = i + 1;
            while let Some(ch) = char_at(text, end) {
                if is_word_char(ch) || ch == '.' {
                    end += ch.len_utf8();
                } else {
                    break;
                }
            }
            if end > i + 1 {
                spans.push(i, end, FUNCTION);
                i = end;
                continue;
            }
        }

        // Triple-quoted docstrings and Kotlin raw strings span lines.
        let triple = match language {
            Language::Python if text[i..].starts_with("\"\"\"") => Some("\"\"\""),
            Language::Python if text[i..].starts_with("'''") => Some("'''"),
            Language::Kotlin if text[i..].starts_with("\"\"\"") => Some("\"\"\""),
            _ => None,
        };
        if let Some(quote) = triple {
            let from = i + 3;
            let (end, closed) = match text[from..].find(quote) {
                Some(offset) => (from + offset + 3, true),
                None => (n, false),
            };
            spans.push(i, end, if closed { STRING } else { BROKEN });
            i = end;
            continue;
        }

        // Rust raw strings can contain quotes and span lines.
        if language == Language::Rust {
            if let Some((end, closed)) = rust_raw_string(text, i) {
                spans.push(i, end, if closed { STRING } else { BROKEN });
                i = end;
                continue;
            }
        }

        // Rust character literals and lifetimes share the same quote.
        if language == Language::Rust && c == '\'' {
            let mut j = i + 1;
            let closed = match char_at(text, j) {
                Some('\\') => {
                    j += 1;
                    match char_at(text, j) {
                        Some('u') => {
                            j += 1;
                            if char_at(text, j) == Some('{') {
                                j += 1;
                                while let Some(ch) = char_at(text, j) {
                                    j += ch.len_utf8();
                                    if ch == '}' {
                                        break;
                                    }
                                }
                            }
                        }
                        Some('x') => {
                            j += 1;
                            for _ in 0..2 {
                                if let Some(ch) = char_at(text, j) {
                                    j += ch.len_utf8();
                                }
                            }
                        }
                        Some(ch) => j += ch.len_utf8(),
                        None => {}
                    }
                    if char_at(text, j) == Some('\'') {
                        Some(j + 1)
                    } else {
                        None
                    }
                }
                Some(ch) if ch != '\n' && ch != '\'' => {
                    let after = j + ch.len_utf8();
                    if char_at(text, after) == Some('\'') {
                        Some(after + 1)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(end) = closed {
                spans.push(i, end, STRING);
                i = end;
            } else if let Some(ch) = char_at(text, i + 1) {
                if is_word_start(ch) {
                    let end = word_end(text, i + 1);
                    spans.push(i, end, TYPE);
                    i = end;
                } else if ch != '\n' {
                    let after = i + 1 + ch.len_utf8();
                    spans.push(i, after, BROKEN);
                    i = after;
                } else {
                    spans.push(i, i + 1, BROKEN);
                    i += 1;
                }
            } else {
                spans.push(i, i + 1, BROKEN);
                i += 1;
            }
            continue;
        }

        // Zig builtins such as `@import` carry a leading `@`.
        if language == Language::Zig && c == '@' {
            let end = word_end(text, i + 1);
            if end > i + 1 {
                spans.push(i, end, FUNCTION_CALL);
                i = end;
                continue;
            }
        }

        // AT&T assembly registers use a `%` prefix.
        if language == Language::Assembly && c == '%' {
            let end = word_end(text, i + 1);
            if end > i + 1 {
                spans.push(i, end, TYPE);
                i = end;
                continue;
            }
        }

        // Assembly directives use a leading dot, as in `.section` and `.data`.
        if language == Language::Assembly && c == '.' {
            let end = word_end(text, i + 1);
            if end > i + 1 {
                let name = &text[i + 1..end];
                let color = if ASSEMBLY_CONTROL
                    .iter()
                    .any(|directive| directive.eq_ignore_ascii_case(name))
                {
                    KEYWORD_CONTROL
                } else {
                    KEYWORD
                };
                spans.push(i, end, color);
                i = end;
                continue;
            }
        }

        // Shell variables are references, so they read as properties.
        if language == Language::Shell && c == '$' {
            let end = word_end(text, i + 1);
            if end > i + 1 {
                spans.push(i, end, PROPERTY);
                i = end;
                continue;
            }
        }

        // Lua long strings use `[[ ... ]]` or `[=[ ... ]=]`.
        if language == Language::Lua && c == '[' {
            let mut level = 0usize;
            let mut j = i + 1;
            while char_at(text, j) == Some('=') {
                level += 1;
                j += 1;
            }
            if char_at(text, j) == Some('[') {
                let close = format!("]{}]", "=".repeat(level));
                let from = j + 1;
                let (end, closed) = match text[from..].find(&close) {
                    Some(offset) => (from + offset + close.len(), true),
                    None => (n, false),
                };
                spans.push(i, end, if closed { STRING } else { BROKEN });
                i = end;
                continue;
            }
        }

        let quote = c == '"'
            || (matches!(
                language,
                Language::Cpp
                    | Language::C
                    | Language::Go
                    | Language::Kotlin
                    | Language::Js
                    | Language::TypeScript
                    | Language::Python
                    | Language::Assembly
                    | Language::Lua
                    | Language::Shell
                    | Language::Sql
                    | Language::Zig
            ) && c == '\'')
            || (matches!(language, Language::Js | Language::TypeScript | Language::Go) && c == '`');
        if quote {
            let multiline = matches!(language, Language::Js | Language::TypeScript | Language::Go)
                && c == '`';
            let quoted = scan_string(text, i, c, multiline);
            let color = if quoted.closed { STRING } else { BROKEN };
            spans.push(i, quoted.end.max(i + c.len_utf8()), color);
            i = quoted.end.max(i + c.len_utf8());
            continue;
        }

        if c.is_ascii_digit() {
            let end = number_end(text, i);
            spans.push(i, end, NUMBER);
            i = end;
            continue;
        }

        if is_word_start(c) {
            let end = word_end(text, i);
            let word = &text[i..end];
            let previous = previous_word(text, i);
            let next = next_non_space(text, end);
            let is_call = next == Some('(')
                || (char_at(text, end) == Some('!')
                    && next_non_space(text, end + 1) == Some('('));
            let is_definition = matches!(next, Some('(' | '<'))
                && previous.map_or(false, |name| {
                    matches!(name, "fn" | "function" | "def" | "func" | "fun")
                        || name.eq_ignore_ascii_case("sub")
                        || name.eq_ignore_ascii_case("function")
                });
            let color = if let Some(color) = keyword_color(language, word) {
                color
            } else if is_definition {
                FUNCTION
            } else if is_type_declaration(previous) {
                TYPE
            } else if is_call {
                FUNCTION_CALL
            } else if word.chars().next().map_or(false, char::is_uppercase) {
                TYPE
            } else {
                palette::text()
            };
            spans.push(i, end, color);
            i = end;
            continue;
        }

        if is_punctuation(c) {
            spans.push(i, i + c.len_utf8(), palette::text_muted());
        }
        i += c.len_utf8();
    }
}

/// A scanned HTML tag.
struct TagScan {
    end: usize,
    closed: bool,
    name_start: usize,
    name_end: usize,
}

/// Finds a complete tag starting at `start`, or a broken one that ends on the
/// current line. `None` means `<` is plain text, not a tag.
fn scan_tag(text: &str, start: usize) -> Option<TagScan> {
    let n = text.len();
    let mut j = start + 1;
    if j >= n {
        return None;
    }
    if char_at(text, j) == Some('/') {
        j += 1;
        if j >= n {
            return None;
        }
    }
    let first = char_at(text, j)?;
    if !(first.is_alphabetic() || first == '!' || first == '?') {
        return None;
    }

    let name_start = j;
    let mut name_end = j;
    if first.is_alphabetic() {
        while let Some(c) = char_at(text, name_end) {
            if c.is_alphanumeric() || c == '-' || c == '_' || c == ':' {
                name_end += c.len_utf8();
            } else {
                break;
            }
        }
    } else {
        name_end += first.len_utf8();
        while let Some(c) = char_at(text, name_end) {
            if c.is_alphanumeric() {
                name_end += c.len_utf8();
            } else {
                break;
            }
        }
    }

    let mut k = name_end;
    let mut quote: Option<char> = None;
    while k < n {
        let c = char_at(text, k)?;
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else if c == '\n' {
                return Some(TagScan {
                    end: line_end(text, start).max(start + 1),
                    closed: false,
                    name_start,
                    name_end,
                });
            }
        } else if c == '"' || c == '\'' {
            quote = Some(c);
        } else if c == '>' {
            return Some(TagScan {
                end: k + 1,
                closed: true,
                name_start,
                name_end,
            });
        } else if c == '<' {
            return Some(TagScan {
                end: k.max(start + 1),
                closed: false,
                name_start,
                name_end,
            });
        }
        k += c.len_utf8();
    }

    Some(TagScan {
        end: line_end(text, start).max(start + 1),
        closed: false,
        name_start,
        name_end,
    })
}

fn is_attribute_start(c: char) -> bool {
    c.is_alphabetic() || c == '_' || c == ':'
}

/// Paints one complete tag: name, attributes and quoted values.
fn paint_tag(text: &str, start: usize, tag: &TagScan, spans: &mut Spans) {
    spans.push(start, start + 1, palette::text_muted());
    let mut j = start + 1;
    if char_at(text, j) == Some('/') {
        spans.push(j, j + 1, palette::text_muted());
    }
    spans.push(tag.name_start, tag.name_end, TAG);
    j = tag.name_end;

    let end = tag.end.saturating_sub(1);
    while j < end {
        let Some(c) = char_at(text, j) else {
            break;
        };
        if c == '"' || c == '\'' {
            let quoted = scan_string(text, j, c, false);
            let color = if quoted.closed { STRING } else { BROKEN };
            spans.push(j, quoted.end.max(j + c.len_utf8()), color);
            j = quoted.end.max(j + c.len_utf8());
        } else if c == '=' || c == '/' {
            spans.push(j, j + 1, palette::text_muted());
            j += 1;
        } else if is_attribute_start(c) {
            let mut attr_end = j;
            while let Some(ch) = char_at(text, attr_end) {
                if ch.is_alphanumeric() || ch == '-' || ch == '_' || ch == ':' || ch == '.' {
                    attr_end += ch.len_utf8();
                } else {
                    break;
                }
            }
            spans.push(j, attr_end.max(j + 1), PROPERTY);
            j = attr_end.max(j + 1);
        } else {
            j += c.len_utf8();
        }
    }
    spans.push(end, tag.end, palette::text_muted());
}

/// Paints HTML comments, complete tags, attribute names and quoted values.
fn scan_html(text: &str, spans: &mut Spans) {
    let n = text.len();
    let mut i = 0usize;
    while i < n {
        if text[i..].starts_with("<!--") {
            match text[i + 4..].find("-->") {
                Some(offset) => {
                    let end = i + 4 + offset + 3;
                    spans.push(i, end, COMMENT);
                    i = end;
                }
                None => {
                    spans.push(i, n, BROKEN);
                    i = n;
                }
            }
            continue;
        }

        let Some(c) = char_at(text, i) else {
            break;
        };
        if c == '<' {
            if let Some(tag) = scan_tag(text, i) {
                if tag.closed {
                    paint_tag(text, i, &tag, spans);
                } else {
                    spans.push(i, tag.end.max(i + 1), BROKEN);
                }
                i = tag.end.max(i + 1);
                continue;
            }
        }
        i += c.len_utf8();
    }
}

/// True for a known CSS property, including custom and vendor-prefixed names.
fn is_css_property(word: &str) -> bool {
    if word.starts_with("--") {
        return true;
    }
    if CSS_PROPERTIES.contains(&word) {
        return true;
    }
    for prefix in ["-webkit-", "-moz-", "-ms-", "-o-"] {
        if let Some(rest) = word.strip_prefix(prefix) {
            if CSS_PROPERTIES.contains(&rest) {
                return true;
            }
        }
    }
    word.starts_with("-webkit-")
        || word.starts_with("-moz-")
        || word.starts_with("-ms-")
        || word.starts_with("-o-")
}

/// Paints CSS comments, selectors, validated properties, values and numbers.
fn scan_css(text: &str, spans: &mut Spans) {
    let n = text.len();
    let mut i = 0usize;
    let mut depth: i32 = 0;
    let mut in_value = false;

    while i < n {
        if text[i..].starts_with("/*") {
            let (end, closed) = block_comment_end(text, i);
            spans.push(i, end, if closed { COMMENT } else { BROKEN });
            i = end;
            continue;
        }

        let Some(c) = char_at(text, i) else {
            break;
        };
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }

        if c == '"' || c == '\'' {
            let quoted = scan_string(text, i, c, false);
            let color = if quoted.closed { STRING } else { BROKEN };
            spans.push(i, quoted.end.max(i + c.len_utf8()), color);
            i = quoted.end.max(i + c.len_utf8());
            continue;
        }

        match c {
            '{' => {
                depth += 1;
                in_value = false;
                spans.push(i, i + 1, palette::text_muted());
                i += 1;
                continue;
            }
            '}' => {
                depth = (depth - 1).max(0);
                in_value = false;
                spans.push(i, i + 1, palette::text_muted());
                i += 1;
                continue;
            }
            ':' => {
                if depth > 0 {
                    in_value = true;
                }
                spans.push(i, i + 1, palette::text_muted());
                i += 1;
                continue;
            }
            ';' => {
                in_value = false;
                spans.push(i, i + 1, palette::text_muted());
                i += 1;
                continue;
            }
            '@' => {
                let mut end = i + 1;
                while let Some(ch) = char_at(text, end) {
                    if ch.is_alphanumeric() || ch == '-' {
                        end += ch.len_utf8();
                    } else {
                        break;
                    }
                }
                if end == i + 1 {
                    spans.push(i, i + 1, BROKEN);
                    i += 1;
                    continue;
                }
                let name = &text[i + 1..end];
                let color = if CSS_AT_RULES.contains(&name) {
                    KEYWORD_CONTROL
                } else {
                    BROKEN
                };
                spans.push(i, end, color);
                i = end;
                continue;
            }
            '#' => {
                if in_value {
                    let mut end = i + 1;
                    while let Some(ch) = char_at(text, end) {
                        if ch.is_ascii_hexdigit() {
                            end += 1;
                        } else {
                            break;
                        }
                    }
                    let digits = end - (i + 1);
                    if matches!(digits, 3 | 4 | 6 | 8) {
                        spans.push(i, end, NUMBER);
                    } else {
                        spans.push(i, i + 1, palette::text_muted());
                    }
                    i = end.max(i + 1);
                } else {
                    spans.push(i, i + 1, palette::text_muted());
                    i += 1;
                }
                continue;
            }
            '!' => {
                spans.push(i, i + 1, KEYWORD_CONTROL);
                i += 1;
                continue;
            }
            '.' if depth == 0 => {
                spans.push(i, i + 1, palette::text_muted());
                i += 1;
                continue;
            }
            _ => {}
        }

        if c.is_ascii_digit() {
            let end = number_end(text, i);
            spans.push(i, end, NUMBER);
            i = end;
            continue;
        }
        if c == '-' && matches!(char_at(text, i + 1), Some(d) if d.is_ascii_digit()) {
            let end = number_end(text, i + 1);
            spans.push(i, end, NUMBER);
            i = end;
            continue;
        }

        if is_css_word_start(c) {
            let end = css_word_end(text, i);
            let word = &text[i..end];
            let next = next_meaningful(text, end).map(|(_, ch)| ch);
            let color = if depth == 0 {
                FUNCTION
            } else if !in_value {
                if next == Some(':') && is_css_property(word) {
                    PROPERTY
                } else {
                    BROKEN
                }
            } else if word.eq_ignore_ascii_case("important") {
                KEYWORD_CONTROL
            } else if next == Some('(') {
                FUNCTION_CALL
            } else if CSS_VALUE_KEYWORDS.contains(&word) {
                KEYWORD
            } else {
                palette::text()
            };
            spans.push(i, end, color);
            i = end;
            continue;
        }

        if is_punctuation(c) {
            spans.push(i, i + c.len_utf8(), palette::text_muted());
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
            spans.push(i, end, KEYWORD);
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
            spans.push(i, end, STRING);
            i = end;
            continue;
        }
        if matches!(c, '-' | '*' | '>' | '#') {
            spans.push(i, i + c.len_utf8(), COMMENT);
            i += c.len_utf8();
            continue;
        }
        if c == '\n' {
            line_start = true;
        }
        i += c.len_utf8();
    }
}

/// Paints WebAssembly text-format S-expressions, instructions and comments.
fn scan_wasm(text: &str, spans: &mut Spans) {
    let n = text.len();
    let mut i = 0usize;

    while i < n {
        // `;;` starts a line comment and `(; ;)` wraps a block comment.
        if text[i..].starts_with(";;") {
            let end = line_end(text, i);
            spans.push(i, end, COMMENT);
            i = end;
            continue;
        }
        if text[i..].starts_with("(;") {
            let from = i + 2;
            let (end, closed) = match text[from..].find(";)") {
                Some(offset) => (from + offset + 2, true),
                None => (n, false),
            };
            spans.push(i, end, if closed { COMMENT } else { BROKEN });
            i = end;
            continue;
        }

        let Some(c) = char_at(text, i) else {
            break;
        };
        if c.is_whitespace() {
            i += c.len_utf8();
            continue;
        }
        if c == '"' {
            let quoted = scan_string(text, i, '"', false);
            let color = if quoted.closed { STRING } else { BROKEN };
            spans.push(i, quoted.end.max(i + 1), color);
            i = quoted.end.max(i + 1);
            continue;
        }
        if c.is_ascii_digit() {
            let end = number_end(text, i);
            spans.push(i, end, NUMBER);
            i = end;
            continue;
        }
        if c == '-' && matches!(char_at(text, i + 1), Some(d) if d.is_ascii_digit()) {
            let end = number_end(text, i + 1);
            spans.push(i, end, NUMBER);
            i = end;
            continue;
        }
        if is_word_start(c) || c == '$' {
            let mut end = i + c.len_utf8();
            while let Some(ch) = char_at(text, end) {
                if is_word_char(ch) || ch == '.' || ch == '-' || ch == '_' {
                    end += ch.len_utf8();
                } else {
                    break;
                }
            }
            let word = &text[i..end];
            let color = if c == '$' {
                PROPERTY
            } else if let Some(color) = keyword_color(Language::WebAssembly, word) {
                color
            } else {
                palette::text()
            };
            spans.push(i, end, color);
            i = end;
            continue;
        }
        if is_punctuation(c) {
            spans.push(i, i + c.len_utf8(), palette::text_muted());
        }
        i += c.len_utf8();
    }
}

fn scan(text: &str, language: Language) -> Spans {
    let mut spans = Spans::new();
    match language {
        Language::Html => scan_html(text, &mut spans),
        Language::Css => scan_css(text, &mut spans),
        Language::WebAssembly => scan_wasm(text, &mut spans),
        Language::Markdown => scan_markdown(text, &mut spans),
        other => scan_code(text, other, &mut spans),
    }
    spans
}

/// Token spans with every byte of the source covered by a color.
fn contiguous_spans(text: &str, language: Language) -> Vec<(usize, usize, Color32)> {
    let spans = scan(text, language);
    let mut output = Vec::with_capacity(spans.spans.len() + 8);
    let mut appended = 0;
    for (start, end, color) in spans.spans {
        if start > appended {
            output.push((appended, start, palette::text()));
        }
        if end > start {
            output.push((start, end, color));
        }
        appended = end.max(appended);
    }
    if appended < text.len() {
        output.push((appended, text.len(), palette::text()));
    }
    output
}

/// Builds a highlighted layout job for the given source text.
pub fn layout_job(text: &str, language: Language, font_id: FontId, wrap_width: f32) -> LayoutJob {
    let spans = contiguous_spans(text, language);
    let mut job = LayoutJob::default();
    job.wrap.max_width = if wrap_width > 0.0 && wrap_width.is_finite() {
        wrap_width
    } else {
        f32::INFINITY
    };
    for (start, end, color) in spans {
        append_span(&mut job, &text[start..end], color, &font_id);
    }
    job
}

/// Builds a highlighted layout job with find-match backgrounds.
pub fn layout_job_annotated(
    text: &str,
    language: Language,
    font_id: FontId,
    wrap_width: f32,
    matches: &[(usize, usize)],
    active: Option<usize>,
) -> LayoutJob {
    // Ranges can briefly lag one frame behind an edit; ignore stale ones so a
    // layout pass can never slice outside the current text.
    let matches: Vec<(usize, usize)> = matches
        .iter()
        .copied()
        .filter(|(start, end)| {
            start < end
                && *end <= text.len()
                && text.is_char_boundary(*start)
                && text.is_char_boundary(*end)
        })
        .collect();
    if matches.is_empty() {
        return layout_job(text, language, font_id, wrap_width);
    }

    let spans = contiguous_spans(text, language);
    let mut bounds = Vec::with_capacity(spans.len() * 2 + matches.len() * 2 + 2);
    bounds.push(0);
    bounds.push(text.len());
    for &(start, end, _) in &spans {
        bounds.push(start);
        bounds.push(end);
    }
    for &(start, end) in &matches {
        bounds.push(start);
        bounds.push(end);
    }
    bounds.sort_unstable();
    bounds.dedup();

    let mut job = LayoutJob::default();
    job.wrap.max_width = if wrap_width > 0.0 && wrap_width.is_finite() {
        wrap_width
    } else {
        f32::INFINITY
    };

    let mut span_index = 0usize;
    for pair in bounds.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        if start >= end {
            continue;
        }
        while span_index + 1 < spans.len() && spans[span_index].1 <= start {
            span_index += 1;
        }
        let color = spans
            .get(span_index)
            .map(|span| span.2)
            .unwrap_or(palette::text());
        let mut background = Color32::TRANSPARENT;
        for &(match_start, match_end) in &matches {
            if start >= match_start && start < match_end {
                background = if active == Some(match_start) {
                    SEARCH_ACTIVE_BG
                } else {
                    SEARCH_BG
                };
                break;
            }
        }
        job.append(
            &text[start..end],
            0.0,
            TextFormat {
                font_id: font_id.clone(),
                color,
                background,
                ..Default::default()
            },
        );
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

/// Converts a byte offset into a character offset.
pub fn char_index_of_byte(text: &str, byte: usize) -> usize {
    if byte >= text.len() {
        return text.chars().count();
    }
    text[..byte].chars().count()
}

fn is_bracket(c: char) -> bool {
    matches!(c, '(' | ')' | '[' | ']' | '{' | '}')
}

fn closing_for(open: char) -> Option<char> {
    match open {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        _ => None,
    }
}

fn opening_for(close: char) -> Option<char> {
    match close {
        ')' => Some('('),
        ']' => Some('['),
        '}' => Some('{'),
        _ => None,
    }
}

/// Marks characters that live in code (outside comments and string literals).
fn code_mask(chars: &[char], language: Language) -> Vec<bool> {
    let mut mask = vec![true; chars.len()];
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        // Lua block comments use `--[[ ... ]]`.
        if language == Language::Lua
            && c == '-'
            && chars.get(i + 1) == Some(&'-')
            && chars.get(i + 2) == Some(&'[')
            && chars.get(i + 3) == Some(&'[')
        {
            let mut j = i;
            while j < chars.len() {
                mask[j] = false;
                if j + 1 < chars.len() && chars[j] == ']' && chars[j + 1] == ']' {
                    mask[j + 1] = false;
                    j += 2;
                    break;
                }
                j += 1;
            }
            i = j;
            continue;
        }
        // WebAssembly block comments use `(; ... ;)`.
        if language == Language::WebAssembly && c == '(' && chars.get(i + 1) == Some(&';') {
            let mut j = i;
            while j < chars.len() {
                mask[j] = false;
                if j + 1 < chars.len() && chars[j] == ';' && chars[j + 1] == ')' {
                    mask[j + 1] = false;
                    j += 2;
                    break;
                }
                j += 1;
            }
            i = j;
            continue;
        }
        let line_comment = match language {
            Language::Python | Language::Shell => c == '#',
            Language::Basic => c == '\'',
            Language::Lua | Language::Sql => c == '-' && chars.get(i + 1) == Some(&'-'),
            Language::Assembly => c == ';' || c == '#',
            Language::WebAssembly => c == ';' && chars.get(i + 1) == Some(&';'),
            _ => c == '/' && chars.get(i + 1) == Some(&'/'),
        };
        if line_comment {
            let mut j = i;
            while j < chars.len() && chars[j] != '\n' {
                mask[j] = false;
                j += 1;
            }
            i = j;
            continue;
        }
        if language == Language::Basic
            && c.is_alphabetic()
            && (i == 0 || chars[i - 1] == '\n')
        {
            let mut end = i;
            while end < chars.len() && chars[end].is_alphabetic() {
                end += 1;
            }
            if chars[i..end]
                .iter()
                .collect::<String>()
                .eq_ignore_ascii_case("rem")
            {
                let mut j = i;
                while j < chars.len() && chars[j] != '\n' {
                    mask[j] = false;
                    j += 1;
                }
                i = j;
                continue;
            }
        }
        if matches!(
            language,
            Language::Rust
                | Language::Cpp
                | Language::C
                | Language::Go
                | Language::Kotlin
                | Language::Js
                | Language::TypeScript
                | Language::Sql
        ) && c == '/'
            && chars.get(i + 1) == Some(&'*')
        {
            let mut j = i;
            while j < chars.len() {
                mask[j] = false;
                if chars[j] == '*' && chars.get(j + 1) == Some(&'/') {
                    if j + 1 < chars.len() {
                        mask[j + 1] = false;
                    }
                    j += 2;
                    break;
                }
                j += 1;
            }
            i = j;
            continue;
        }

        // Triple-quoted Python docstrings and Kotlin raw strings span lines.
        let triple = if chars.get(i) == Some(&'"')
            && chars.get(i + 1) == Some(&'"')
            && chars.get(i + 2) == Some(&'"')
        {
            Some('"')
        } else if language == Language::Python
            && chars.get(i) == Some(&'\'')
            && chars.get(i + 1) == Some(&'\'')
            && chars.get(i + 2) == Some(&'\'')
        {
            Some('\'')
        } else {
            None
        };
        if let Some(quote) = triple {
            mask[i] = false;
            mask[i + 1] = false;
            mask[i + 2] = false;
            let mut j = i + 3;
            let mut closed = false;
            while j + 2 < chars.len() {
                if chars[j] == quote && chars[j + 1] == quote && chars[j + 2] == quote {
                    mask[j] = false;
                    mask[j + 1] = false;
                    mask[j + 2] = false;
                    j += 3;
                    closed = true;
                    break;
                }
                mask[j] = false;
                j += 1;
            }
            if !closed {
                while j < chars.len() {
                    mask[j] = false;
                    j += 1;
                }
            }
            i = j;
            continue;
        }

        if c == '\'' && language == Language::Rust {
            // A Rust lifetime is not a character literal.
            let lifetime = chars
                .get(i + 1)
                .map(|next| next.is_alphabetic() || *next == '_')
                .unwrap_or(false)
                && chars.get(i + 2) != Some(&'\'');
            if lifetime {
                i += 1;
                continue;
            }
        }
        let quote_char = match language {
            Language::Python => c == '"' || c == '\'',
            Language::Basic => c == '"',
            Language::Sql => c == '\'' || c == '"',
            Language::WebAssembly => c == '"',
            _ => c == '"' || c == '\'' || c == '`',
        };
        if quote_char {
            let quote = c;
            let mut j = i;
            mask[j] = false;
            j += 1;
            while j < chars.len() {
                if chars[j] == '\\' {
                    mask[j] = false;
                    if j + 1 < chars.len() {
                        mask[j + 1] = false;
                    }
                    j += 2;
                    continue;
                }
                mask[j] = false;
                if chars[j] == quote || chars[j] == '\n' {
                    j += 1;
                    break;
                }
                j += 1;
            }
            i = j;
            continue;
        }
        i += 1;
    }
    mask
}

/// True when the cursor sits in code rather than in a comment or literal.
///
/// Autocomplete uses this to stay silent inside strings and comments.
pub fn is_code_position(text: &str, char_index: usize, language: Language) -> bool {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() || char_index == 0 {
        return true;
    }
    let index = (char_index - 1).min(chars.len() - 1);
    code_mask(&chars, language)
        .get(index)
        .copied()
        .unwrap_or(true)
}

/// Finds the bracket adjacent to the cursor and its matching partner.
///
/// The cursor is a character offset; both returned offsets are character
/// offsets of the opening and closing bracket.
pub fn matching_bracket(text: &str, cursor: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return None;
    }

    let mut candidate = None;
    if cursor > 0 && is_bracket(chars[cursor - 1]) {
        candidate = Some(cursor - 1);
    }
    if candidate.is_none() {
        if let Some(&c) = chars.get(cursor) {
            if is_bracket(c) {
                candidate = Some(cursor);
            }
        }
    }
    let index = candidate?;
    let mask = code_mask(&chars, Language::Rust);
    if !mask[index] {
        return None;
    }

    let target = chars[index];
    if let Some(close) = closing_for(target) {
        let mut depth = 0i32;
        for (offset, &c) in chars.iter().enumerate().skip(index) {
            if !mask[offset] {
                continue;
            }
            if c == target {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    return Some((index, offset));
                }
            }
        }
    } else if let Some(open) = opening_for(target) {
        let mut depth = 0i32;
        for offset in (0..=index).rev() {
            if !mask[offset] {
                continue;
            }
            let c = chars[offset];
            if c == target {
                depth += 1;
            } else if c == open {
                depth -= 1;
                if depth == 0 {
                    return Some((offset, index));
                }
            }
        }
    }
    None
}

/// Finds every non-overlapping occurrence of `query`.
pub fn find_matches(text: &str, query: &str, case_sensitive: bool) -> Vec<(usize, usize)> {
    if query.is_empty() {
        return Vec::new();
    }
    if case_sensitive {
        return text
            .match_indices(query)
            .map(|(start, _)| (start, start + query.len()))
            .collect();
    }

    let haystack = text.to_ascii_lowercase();
    let needle = query.to_ascii_lowercase();
    let mut matches = Vec::new();
    let mut from = 0usize;
    while from <= haystack.len() {
        let Some(found) = haystack[from..].find(&needle) else {
            break;
        };
        let start = from + found;
        matches.push((start, start + needle.len()));
        from = start + needle.len().max(1);
    }
    matches
}

/// Collects syntax-colored strokes for every line of the minimap.
///
/// Each stroke is `(start_fraction, end_fraction, color)` within the line.
pub fn minimap_strokes(text: &str, language: Language) -> Vec<Vec<(f32, f32, Color32)>> {
    let spans = contiguous_spans(text, language);
    let lines: Vec<&str> = text.split('\n').collect();
    let max_columns = lines
        .iter()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(1)
        .clamp(1, 240) as f32;

    let mut output = Vec::with_capacity(lines.len());
    let mut line_start = 0usize;
    for line in lines {
        let line_end = line_start + line.len();
        let mut strokes = Vec::new();
        if line_end > line_start {
            for &(start, end, color) in &spans {
                if end <= line_start || start >= line_end {
                    continue;
                }
                let from = start.max(line_start);
                let to = end.min(line_end);
                if from >= to {
                    continue;
                }
                let x0 = text[line_start..from].chars().count() as f32 / max_columns;
                let x1 = text[line_start..to].chars().count() as f32 / max_columns;
                if x1 <= 0.0 || x0 >= 1.0 {
                    continue;
                }
                strokes.push((x0.clamp(0.0, 1.0), x1.clamp(0.0, 1.0), color));
            }
        }
        output.push(strokes);
        line_start = line_end + 1;
    }
    output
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
            (Language::Rust, "unicode: \u{03bb} \u{2192} 42\n"),
            (Language::Js, ""),
        ];

        for (language, text) in samples {
            let job = layout_job(text, language, FontId::monospace(13.0), f32::INFINITY);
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
