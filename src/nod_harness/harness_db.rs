#![allow(dead_code)]

// Persistent NodHarness usage dataset.
//
// Every completion — successful or not — is appended as one JSON object per
// line to the stable global app data path `~/.nodcode/db/harness_usage.jsonl`,
// so usage statistics survive project switches and restarts. A legacy
// project-local dataset is still read for continuity. Appending keeps writes
// cheap and preserves the complete history without a database dependency.
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// Directory that owns every telemetry database, relative to the project root.
pub const DB_DIR: &str = "db";
/// Harness usage dataset file name.
pub const HARNESS_DB: &str = "harness_usage.jsonl";
/// Persisted conversation store file name.
pub const CHATS_DB: &str = "chats.json";
/// Default title of a conversation that has no user turn yet.
pub const NEW_CHAT_TITLE: &str = "New chat";

/// One chat turn stored with a completion.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

/// One executed tool call stored with a completion.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolTrace {
    pub name: String,
    pub arguments: String,
    pub result: String,
    pub ok: bool,
    /// In-memory snapshot captured before a file modification. Never persisted.
    #[serde(skip)]
    pub backup: Option<super::tool_engine::FileBackup>,
    /// True once the card was rolled back through "Undo AI Edit".
    #[serde(default)]
    pub reverted: bool,
}

/// One completion record in `harness_usage.jsonl`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HarnessUsage {
    /// Unix timestamp in seconds.
    pub timestamp: u64,
    /// Calendar date in `YYYY-MM-DD` form.
    pub date: String,
    /// Project the completion belongs to.
    pub project: String,
    /// Backend model name.
    pub model: String,
    /// `Plan`, `Build` or `Goal`.
    pub mode: String,
    /// Prompt tokens sent to the backend.
    pub prompt_tokens: u64,
    /// Reasoning tokens emitted inside think blocks.
    pub think_tokens: u64,
    /// Visible output tokens.
    pub output_tokens: u64,
    /// Simulated cost from the virtual per-1M pricing.
    pub cost: f64,
    /// Decoding speed for the completion.
    pub tokens_per_second: f64,
    /// Full message trace for the completion.
    pub messages: Vec<ChatMessage>,
    /// Full tool trace for the completion.
    pub tools: Vec<ToolTrace>,
}

/// Aggregated counters rendered by the NodCode-style stats panel.
#[derive(Clone, Debug, Default)]
pub struct HarnessTotals {
    pub completions: u64,
    pub prompt_tokens: u64,
    pub think_tokens: u64,
    pub output_tokens: u64,
    pub cost: f64,
    pub tokens_per_second: f64,
}

impl HarnessTotals {
    /// Total tokens across prompt, reasoning and output.
    pub fn total_tokens(&self) -> u64 {
        self.prompt_tokens
            .saturating_add(self.think_tokens)
            .saturating_add(self.output_tokens)
    }
}

/// One stored conversation turn in `.nodcode/db/chats.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChatTurn {
    /// `user`, `assistant` or `system`.
    pub role: String,
    /// Visible message body.
    pub text: String,
    /// Collapsible reasoning text, when the turn carries a think block.
    #[serde(default)]
    pub think: Option<String>,
    /// Reasoning tokens reported for the turn.
    #[serde(default)]
    pub think_tokens: u64,
    /// Frozen reasoning duration in seconds.
    #[serde(default)]
    pub think_seconds: f32,
    /// Model badge shown above an assistant turn.
    #[serde(default)]
    pub model: String,
    /// Visible output tokens of the turn.
    #[serde(default)]
    pub output_tokens: u64,
    /// Decoding speed of the turn.
    #[serde(default)]
    pub tokens_per_second: f64,
}

impl ChatTurn {
    /// True when the turn has nothing worth persisting.
    pub fn is_empty(&self) -> bool {
        self.text.trim().is_empty() && self.think.is_none()
    }
}

/// One persisted conversation of the NodHarness sidebar.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatSession {
    pub id: String,
    pub title: String,
    pub created: u64,
    pub updated: u64,
    #[serde(default)]
    pub turns: Vec<ChatTurn>,
}

impl ChatSession {
    /// Creates an empty conversation with a fresh identity.
    pub fn new(id: impl Into<String>, title: impl Into<String>, now: u64) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            created: now,
            updated: now,
            turns: Vec::new(),
        }
    }

    /// Sidebar group of the conversation, relative to `now`.
    pub fn group(&self, now: u64) -> &'static str {
        if date_of(self.updated) == date_of(now) {
            "Today"
        } else if now.saturating_sub(self.updated) <= 30 * 86_400 {
            "Previous 30 days"
        } else {
            "Older"
        }
    }

    /// One-line preview built from the newest non-empty turn.
    pub fn preview(&self) -> String {
        self.turns
            .iter()
            .rev()
            .find(|turn| !turn.text.trim().is_empty())
            .map(|turn| turn.text.lines().next().unwrap_or("").trim().to_owned())
            .unwrap_or_default()
    }
}

/// Conversation store persisted as one JSON document.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct ChatStore {
    #[serde(default)]
    chats: Vec<ChatSession>,
}

/// Handle to the harness dataset of one project.
#[derive(Clone)]
pub struct HarnessDb {
    root: PathBuf,
}

impl HarnessDb {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }

    /// Project name derived from the workspace root.
    pub fn project(&self) -> String {
        project_name(&self.root)
    }

    /// Resolves the global `~/.nodcode/db/harness_usage.jsonl` dataset.
    ///
    /// The home directory keeps one append-only history shared by every
    /// project, so the Stats surfaces never restart from zero after switching
    /// workspaces or relaunching the app.
    pub fn usage_file(&self) -> PathBuf {
        match home_dir() {
            Some(home) => home.join(".nodcode").join(DB_DIR).join(HARNESS_DB),
            None => self.project_usage_file(),
        }
    }

    /// Legacy per-project dataset kept for read-only continuity.
    fn project_usage_file(&self) -> PathBuf {
        self.root.join(".nodcode").join(DB_DIR).join(HARNESS_DB)
    }

    /// Resolves `.nodcode/db/chats.json`.
    pub fn chats_file(&self) -> PathBuf {
        self.root.join(".nodcode").join(DB_DIR).join(CHATS_DB)
    }

    /// Loads every persisted conversation, newest first.
    pub fn chats(&self) -> Vec<ChatSession> {
        let Ok(text) = std::fs::read_to_string(self.chats_file()) else {
            return Vec::new();
        };
        let Ok(mut store) = serde_json::from_str::<ChatStore>(&text) else {
            return Vec::new();
        };
        store.chats.retain(|chat| !chat.id.is_empty());
        store
            .chats
            .sort_by(|a, b| b.updated.cmp(&a.updated));
        store.chats
    }

    /// Rewrites the conversation store atomically enough for a single writer.
    pub fn save_chats(&self, chats: &[ChatSession]) {
        let path = self.chats_file();
        let Some(parent) = path.parent() else {
            return;
        };
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
        let store = ChatStore {
            chats: chats.to_vec(),
        };
        let Ok(text) = serde_json::to_string(&store) else {
            return;
        };
        let temp = path.with_extension("json.tmp");
        if std::fs::write(&temp, text).is_ok() {
            let _ = std::fs::rename(&temp, &path);
        }
    }

    /// Appends one completion record.
    pub fn append(&self, usage: &HarnessUsage) {
        let path = self.usage_file();
        let Some(parent) = path.parent() else {
            return;
        };
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
        let Ok(line) = serde_json::to_string(usage) else {
            return;
        };
        let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) else {
            return;
        };
        let _ = writeln!(file, "{line}");
    }

    /// Loads every completion record from the global dataset, then folds in a
    /// legacy project-local dataset so upgrades keep their history.
    pub fn records(&self) -> Vec<HarnessUsage> {
        let global = self.usage_file();
        let mut records = read_records(&global);
        let legacy = self.project_usage_file();
        if legacy != global {
            records.extend(read_records(&legacy));
        }
        records.sort_by_key(|record| record.timestamp);
        records
    }

    /// Aggregates the stored records.
    pub fn totals(&self) -> HarnessTotals {
        totals(&self.records())
    }
}

/// Aggregates a slice of usage records.
pub fn totals(records: &[HarnessUsage]) -> HarnessTotals {
    let mut totals = HarnessTotals::default();
    let mut speed_sum = 0.0;
    let mut speed_count = 0u64;
    for record in records {
        totals.completions += 1;
        totals.prompt_tokens += record.prompt_tokens;
        totals.think_tokens += record.think_tokens;
        totals.output_tokens += record.output_tokens;
        totals.cost += record.cost;
        if record.tokens_per_second > 0.0 {
            speed_sum += record.tokens_per_second;
            speed_count += 1;
        }
    }
    if speed_count > 0 {
        totals.tokens_per_second = speed_sum / speed_count as f64;
    }
    totals
}

/// Reads a JSONL dataset, skipping malformed lines and a missing file.
fn read_records(path: &Path) -> Vec<HarnessUsage> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// Resolves the platform home directory without adding a dependency.
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|value| !value.is_empty()))
        .map(PathBuf::from)
}

/// Project name used in records.
pub fn project_name(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".to_owned())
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
