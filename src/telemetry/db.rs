// Dedicated telemetry databases.
//
// NodCode owns two append-only databases below `.nodcode/db/`:
//
// - `code_history.db` keeps daily and per-file code snapshots. Every record
//   stores the timestamp, the `YYYY-MM-DD` date, the project name, the relative
//   file path, the line and byte counts, the added and removed line counts and
//   the unified diff hunk against the previous saved snapshot.
// - `browser_runtime.db` keeps web preview sessions: date, project name, active
//   duration in seconds, peak frame rate and the runtime console log lines.
//
// Both files use one JSON object per line. Appending one line per event keeps
// writes cheap and preserves the full history without a database dependency.
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Folder that owns every telemetry database, relative to the project root.
pub const DB_DIR: &str = "db";
/// Per-file code history database file name.
pub const CODE_DB: &str = "code_history.db";
/// Browser runner session database file name.
pub const BROWSER_DB: &str = "browser_runtime.db";
/// Built-in examples live here, relative to a workspace root.
const EXAMPLES_DIR: &str = "examples";

/// One persistent per-file code snapshot.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CodeSnapshot {
    /// Unix timestamp in seconds.
    pub timestamp: u64,
    /// Calendar date in `YYYY-MM-DD` form.
    pub date: String,
    /// Project the file belongs to.
    pub project: String,
    /// Forward-slash path relative to the project root.
    pub path: String,
    /// Number of lines after the snapshot.
    pub lines: u64,
    /// Number of bytes after the snapshot.
    pub bytes: u64,
    /// Lines added since the previous saved snapshot.
    pub added_lines: u64,
    /// Lines removed since the previous saved snapshot.
    pub removed_lines: u64,
    /// Unified diff hunks against the previous saved snapshot.
    pub diff: String,
}

/// One browser runner session persisted in `browser_runtime.db`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BrowserSession {
    /// Calendar date in `YYYY-MM-DD` form.
    pub date: String,
    /// Project that was previewed.
    pub project: String,
    /// Active preview duration in seconds.
    pub seconds: u64,
    /// Highest frame rate measured during the session.
    pub peak_fps: f32,
    /// Runtime console log lines captured during the session.
    pub logs: Vec<String>,
}

/// Handle to the telemetry databases of one project.
#[derive(Clone)]
pub struct TelemetryDb {
    root: PathBuf,
}

impl TelemetryDb {
    /// Creates a handle for the given project root.
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    /// Resolves one database file inside `<root>/.nodcode/db`.
    fn file(&self, name: &str) -> PathBuf {
        self.root.join(".nodcode").join(DB_DIR).join(name)
    }

    /// Appends one JSON record as a single line.
    fn append<T: Serialize>(&self, name: &str, value: &T) {
        let path = self.file(name);
        let Some(parent) = path.parent() else {
            return;
        };
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
        let Ok(line) = serde_json::to_string(value) else {
            return;
        };
        let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) else {
            return;
        };
        let _ = writeln!(file, "{line}");
    }

    /// Loads every record of one database, skipping malformed lines.
    fn read<T: for<'de> Deserialize<'de>>(&self, name: &str) -> Vec<T> {
        let Ok(text) = std::fs::read_to_string(self.file(name)) else {
            return Vec::new();
        };
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    /// Appends one code snapshot to `code_history.db`.
    pub fn append_snapshot(&self, snapshot: &CodeSnapshot) {
        self.append(CODE_DB, snapshot);
    }

    /// Appends one preview session to `browser_runtime.db`.
    pub fn append_session(&self, session: &BrowserSession) {
        self.append(BROWSER_DB, session);
    }

    /// Loads every stored code snapshot.
    pub fn snapshots(&self) -> Vec<CodeSnapshot> {
        self.read(CODE_DB)
    }

    /// Loads every stored browser session.
    pub fn sessions(&self) -> Vec<BrowserSession> {
        self.read(BROWSER_DB)
    }
}

/// Current unix timestamp in seconds.
pub fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(0)
}

/// Current calendar date in `YYYY-MM-DD` form.
pub fn today() -> String {
    date_of(now_seconds())
}

/// Converts a unix timestamp into a `YYYY-MM-DD` date.
fn date_of(seconds: u64) -> String {
    let days = (seconds / 86_400) as i64;
    let shifted = days + 719_468;
    let era = (if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    }) / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day:02}")
}

/// True when a path belongs to the built-in examples.
///
/// Examples are materialized below `.nodcode/examples/`, and a plain
/// `examples/` folder at the project root is treated the same way. Such files
/// must never be counted in code statistics or telemetry.
pub fn is_builtin_example(path: &Path, root: &Path) -> bool {
    let parts: Vec<String> = path
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect();
    if parts
        .windows(2)
        .any(|pair| pair[0] == ".nodcode" && pair[1] == EXAMPLES_DIR)
    {
        return true;
    }
    match path.strip_prefix(root) {
        Ok(relative) => relative
            .components()
            .next()
            .map(|component| component.as_os_str().to_str() == Some(EXAMPLES_DIR))
            .unwrap_or(false),
        Err(_) => false,
    }
}
