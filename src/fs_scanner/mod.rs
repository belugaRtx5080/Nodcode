// Filesystem scanning and file metadata collection.
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use walkdir::WalkDir;

use crate::modules::storage::{aggregate, Language, LanguageStat, StorageStats};

/// Hard limit that keeps the architecture responsive.
pub const MAX_FILES: usize = 2_500;

/// Only the first slice of very large files is scanned for line counts.
const LINE_COUNT_LIMIT: u64 = 4 * 1_024 * 1_024;

/// Metadata for a single project file.
#[derive(Clone, Debug)]
pub struct FileEntry {
    pub path: PathBuf,
    pub rel: String,
    pub name: String,
    pub language: Language,
    pub bytes: u64,
    pub lines: u64,
    pub depth: usize,
}

/// Result of a completed workspace scan.
#[derive(Clone, Debug, Default)]
pub struct ScanResult {
    pub root: PathBuf,
    pub files: Vec<FileEntry>,
    pub stats: StorageStats,
    pub languages: Vec<LanguageStat>,
    pub truncated: bool,
}

/// Messages streamed by a background scan.
pub enum ScanEvent {
    Progress(u64),
    Done(ScanResult),
    Failed(String),
}

/// Handle to a background scan.
pub struct Scan {
    rx: Receiver<ScanEvent>,
}

impl Scan {
    /// Starts a background scan of the given root.
    pub fn start(root: PathBuf) -> Scan {
        let (tx, rx) = mpsc::channel();
        let worker_root = root.clone();
        std::thread::spawn(move || {
            if let Err(message) = scan_into(&worker_root, &tx) {
                let _ = tx.send(ScanEvent::Failed(message));
            }
        });
        Scan { rx }
    }

    /// Polls the next scan event without blocking.
    pub fn poll(&mut self) -> Option<ScanEvent> {
        self.rx.try_recv().ok()
    }
}

/// Walks the workspace and streams progress into the channel.
fn scan_into(root: &Path, tx: &mpsc::Sender<ScanEvent>) -> Result<(), String> {
    if let Err(err) = std::fs::read_dir(root) {
        return Err(format!("Cannot open folder: {err}"));
    }

    let walker = WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            if entry.depth() == 0 {
                return true;
            }
            let name = entry.file_name().to_string_lossy();
            // Hidden entries and build output are never part of the overview.
            !name.starts_with('.') && !is_ignored(&name)
        });

    let mut files: Vec<FileEntry> = Vec::new();
    let mut truncated = false;

    for entry in walker {
        if files.len() >= MAX_FILES {
            truncated = true;
            break;
        }

        let entry = match entry {
            Ok(entry) => entry,
            Err(_) => continue,
        };
        if !entry.file_type().is_file() {
            continue;
        }

        let path = entry.path().to_path_buf();
        let rel = match path.strip_prefix(root) {
            Ok(rel) => rel_string(rel),
            Err(_) => continue,
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let bytes = match entry.metadata() {
            Ok(metadata) => metadata.len(),
            Err(_) => continue,
        };

        let lines = count_file_lines(&path);
        let language = Language::from_path(&path);
        let depth = rel.matches('/').count();

        files.push(FileEntry {
            path,
            rel,
            name,
            language,
            bytes,
            lines,
            depth,
        });

        let found = files.len() as u64;
        if found.is_multiple_of(64) {
            let _ = tx.send(ScanEvent::Progress(found));
        }
    }

    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    let (stats, languages) = aggregate(&files);

    let _ = tx.send(ScanEvent::Done(ScanResult {
        root: root.to_path_buf(),
        files,
        stats,
        languages,
        truncated,
    }));
    Ok(())
}

/// Converts a relative path into a forward-slash string.
fn rel_string(rel: &Path) -> String {
    rel.components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Reads at most the first four mebibytes of a file to measure its lines.
fn count_file_lines(path: &Path) -> u64 {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(_) => return 0,
    };
    let mut buffer = Vec::new();
    let mut reader = file.take(LINE_COUNT_LIMIT);
    if reader.read_to_end(&mut buffer).is_err() {
        return 0;
    }
    count_lines(&buffer)
}

/// True for folders and files that must be ignored.
pub fn is_ignored(name: &str) -> bool {
    matches!(
        name,
        ".git"
            | "target"
            | "node_modules"
            | ".nodcode"
            | "dist"
            | "build"
            | ".idea"
            | ".vscode"
            | "__pycache__"
    )
}

/// Counts lines in a byte buffer.
pub fn count_lines(bytes: &[u8]) -> u64 {
    if bytes.is_empty() {
        return 0;
    }
    let newlines = bytes.iter().filter(|&&byte| byte == b'\n').count() as u64;
    if bytes.last() == Some(&b'\n') {
        newlines
    } else {
        newlines + 1
    }
}

/// Loads a text file as UTF-8.
pub fn load_file(path: &Path) -> Result<String, String> {
    std::fs::read(path)
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .map_err(|err| format!("Could not read file: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_lines() {
        assert_eq!(count_lines(b""), 0);
        assert_eq!(count_lines(b"abc"), 1);
        assert_eq!(count_lines(b"abc\n"), 1);
        assert_eq!(count_lines(b"a\nb"), 2);
        assert_eq!(count_lines(b"a\nb\n"), 2);
        assert_eq!(count_lines(b"\n"), 1);
        assert_eq!(count_lines(b"\n\n"), 2);
        assert_eq!(count_lines(b"a\n\nb\n"), 3);
    }

    #[test]
    fn ignores_known_entries() {
        for name in [
            ".git",
            "target",
            "node_modules",
            ".nodcode",
            "dist",
            "build",
            ".idea",
            ".vscode",
            "__pycache__",
        ] {
            assert!(is_ignored(name), "{name} should be ignored");
        }
        assert!(!is_ignored("src"));
        assert!(!is_ignored("main.rs"));
        assert!(!is_ignored("assets"));
    }
}
