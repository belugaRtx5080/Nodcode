// Storage measurement and language breakdown.
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::modules::fs_scanner::FileEntry;

/// Languages tracked by the storage breakdown.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default, Serialize, Deserialize)]
pub enum Language {
    Rust,
    Cpp,
    Html,
    Css,
    Js,
    Json,
    Markdown,
    #[default]
    Other,
}

impl Language {
    /// Detects a language from a file path.
    pub fn from_path(path: &Path) -> Language {
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .map(|value| value.to_ascii_lowercase());

        match extension.as_deref() {
            Some("rs") => Language::Rust,
            Some("cpp" | "cc" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h") => Language::Cpp,
            Some("html" | "htm") => Language::Html,
            Some("css") => Language::Css,
            Some("js" | "mjs" | "cjs") => Language::Js,
            Some("json") => Language::Json,
            Some("md" | "markdown") => Language::Markdown,
            _ => Language::Other,
        }
    }

    /// Human readable name.
    pub fn name(self) -> &'static str {
        match self {
            Language::Rust => "Rust",
            Language::Cpp => "C++",
            Language::Html => "HTML",
            Language::Css => "CSS",
            Language::Js => "JS",
            Language::Json => "JSON",
            Language::Markdown => "Markdown",
            Language::Other => "Other",
        }
    }

    /// Palette color for this language.
    pub fn color(self) -> egui::Color32 {
        crate::modules::theme::palette::language_color(self.name())
    }

    /// True for the languages the web runner can preview.
    pub fn is_web(self) -> bool {
        matches!(self, Language::Html | Language::Css | Language::Js)
    }
}

/// Aggregate project statistics.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct StorageStats {
    pub files: u64,
    pub lines: u64,
    pub bytes: u64,
}

impl StorageStats {
    /// Used fraction of a quota, clamped to 0.0..=1.0.
    pub fn fraction(&self, limit_bytes: u64) -> f32 {
        if limit_bytes == 0 {
            return 0.0;
        }
        let fraction = self.bytes as f64 / limit_bytes as f64;
        fraction.clamp(0.0, 1.0) as f32
    }
}

/// Per-language statistics.
#[derive(Clone, Copy, Default, Debug)]
pub struct LanguageStat {
    pub language: Language,
    pub files: u64,
    pub lines: u64,
    pub bytes: u64,
}

/// Every tracked language in a fixed order, used for bucket aggregation.
const ALL_LANGUAGES: [Language; 8] = [
    Language::Rust,
    Language::Cpp,
    Language::Html,
    Language::Css,
    Language::Js,
    Language::Json,
    Language::Markdown,
    Language::Other,
];

/// Aggregates totals and per-language rows, sorted by bytes descending.
pub fn aggregate(files: &[FileEntry]) -> (StorageStats, Vec<LanguageStat>) {
    let mut stats = StorageStats::default();
    let mut buckets = [LanguageStat::default(); 8];
    for (bucket, language) in buckets.iter_mut().zip(ALL_LANGUAGES) {
        bucket.language = language;
    }

    for file in files {
        stats.files += 1;
        stats.lines += file.lines;
        stats.bytes += file.bytes;

        if let Some(index) = ALL_LANGUAGES
            .iter()
            .position(|value| *value == file.language)
        {
            let bucket = &mut buckets[index];
            bucket.files += 1;
            bucket.lines += file.lines;
            bucket.bytes += file.bytes;
        }
    }

    let mut languages: Vec<LanguageStat> = buckets
        .into_iter()
        .filter(|bucket| bucket.files > 0)
        .collect();
    languages.sort_by(|left, right| {
        right
            .bytes
            .cmp(&left.bytes)
            .then_with(|| right.files.cmp(&left.files))
            .then_with(|| left.language.name().cmp(right.language.name()))
    });

    (stats, languages)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn entry(name: &str, language: Language, bytes: u64, lines: u64) -> FileEntry {
        FileEntry {
            path: PathBuf::from(name),
            rel: name.to_string(),
            name: name.to_string(),
            language,
            bytes,
            lines,
            depth: 0,
        }
    }

    #[test]
    fn detects_languages_from_extensions() {
        assert_eq!(Language::from_path(Path::new("main.rs")), Language::Rust);
        assert_eq!(Language::from_path(Path::new("Engine.CPP")), Language::Cpp);
        assert_eq!(Language::from_path(Path::new("view.hpp")), Language::Cpp);
        assert_eq!(Language::from_path(Path::new("index.html")), Language::Html);
        assert_eq!(Language::from_path(Path::new("page.htm")), Language::Html);
        assert_eq!(Language::from_path(Path::new("style.css")), Language::Css);
        assert_eq!(Language::from_path(Path::new("app.mjs")), Language::Js);
        assert_eq!(Language::from_path(Path::new("data.json")), Language::Json);
        assert_eq!(
            Language::from_path(Path::new("README.md")),
            Language::Markdown
        );
        assert_eq!(Language::from_path(Path::new("LICENSE")), Language::Other);
    }

    #[test]
    fn web_languages_are_previewable() {
        assert!(Language::Html.is_web());
        assert!(Language::Css.is_web());
        assert!(Language::Js.is_web());
        assert!(!Language::Rust.is_web());
        assert!(!Language::Markdown.is_web());
    }

    #[test]
    fn fraction_is_clamped() {
        let stats = StorageStats {
            files: 1,
            lines: 1,
            bytes: 512,
        };
        assert_eq!(stats.fraction(0), 0.0);
        assert!((stats.fraction(1_024) - 0.5).abs() < f32::EPSILON);
        assert_eq!(stats.fraction(128), 1.0);
    }

    #[test]
    fn aggregates_and_sorts_by_bytes() {
        let files = vec![
            entry("a.rs", Language::Rust, 400, 10),
            entry("b.rs", Language::Rust, 100, 5),
            entry("c.html", Language::Html, 900, 20),
            entry("d.md", Language::Markdown, 50, 2),
            entry("e.unknown", Language::Other, 10, 1),
        ];

        let (stats, languages) = aggregate(&files);
        assert_eq!(
            stats,
            StorageStats {
                files: 5,
                lines: 38,
                bytes: 1_460,
            }
        );
        assert_eq!(languages.len(), 4);
        assert_eq!(languages[0].language, Language::Html);
        assert_eq!(languages[1].language, Language::Rust);
        assert_eq!(languages[1].files, 2);
        assert_eq!(languages[1].lines, 15);
        assert_eq!(languages[1].bytes, 500);
        assert_eq!(
            languages
                .iter()
                .find(|row| row.language == Language::Markdown)
                .map(|row| row.bytes),
            Some(50)
        );
        assert!(!languages.iter().any(|row| row.language == Language::Css));
    }

    #[test]
    fn empty_input_yields_empty_rows() {
        let (stats, languages) = aggregate(&[]);
        assert_eq!(stats, StorageStats::default());
        assert!(languages.is_empty());
    }
}
