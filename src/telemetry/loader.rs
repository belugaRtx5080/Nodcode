// Telemetry loader pipeline.
//
// Scan results and editor saves flow through one loader:
//
// 1. Reject anything inside the built-in examples.
// 2. Build a per-file snapshot with date, path, line and byte counts.
// 3. Compute the `+added` / `-removed` deltas and the unified diff hunks
//    against the previous saved snapshot.
// 4. Append the snapshot to `code_history.db`, then derive the aggregates that
//    the stats view renders.
//
// The loader keeps the last known line and byte counts in memory so repeated
// scans never duplicate unchanged files.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::modules::fs_scanner::{count_lines, FileEntry};

use super::db::{self, BrowserSession, CodeSnapshot, TelemetryDb};

/// Context lines kept around every unified diff hunk.
const DIFF_CONTEXT: usize = 3;

/// A day of recorded code churn.
#[derive(Clone, Debug)]
pub struct DayStat {
    /// Calendar date in `YYYY-MM-DD` form.
    pub date: String,
    /// Lines added that day.
    pub added: u64,
    /// Lines removed that day.
    pub removed: u64,
    /// Number of snapshots recorded that day.
    pub snapshots: u64,
    /// Tracked line total at the end of the day.
    pub total_lines: u64,
    /// Tracked byte total at the end of the day.
    pub total_bytes: u64,
}

/// One recorded point in a single file timeline.
#[derive(Clone, Debug)]
pub struct FilePoint {
    /// Calendar date in `YYYY-MM-DD` form.
    pub date: String,
    /// Line count after the snapshot.
    pub lines: u64,
    /// Byte count after the snapshot.
    pub bytes: u64,
    /// Lines added since the previous snapshot.
    pub added: u64,
    /// Lines removed since the previous snapshot.
    pub removed: u64,
    /// Unified diff hunks against the previous snapshot.
    pub diff: String,
}

/// Per-file snapshot history used by the statistics drilldown.
#[derive(Clone, Debug)]
pub struct FileHistory {
    /// Forward-slash path relative to the project root.
    pub path: String,
    /// Snapshots ordered oldest first.
    pub points: Vec<FilePoint>,
}

/// One aggregated browser runtime entry per project and day.
#[derive(Clone, Debug)]
pub struct RuntimeDay {
    /// Calendar date in `YYYY-MM-DD` form.
    pub date: String,
    /// Project that was previewed.
    pub project: String,
    /// Active preview duration in seconds.
    pub seconds: u64,
    /// Number of sessions recorded that day.
    pub sessions: u64,
}

/// One stored browser session with its runtime console logs.
#[derive(Clone, Debug)]
pub struct RuntimeLog {
    /// Calendar date in `YYYY-MM-DD` form.
    pub date: String,
    /// Project that was previewed.
    pub project: String,
    /// Active preview duration in seconds.
    pub seconds: u64,
    /// Highest frame rate measured during the session.
    pub peak_fps: f32,
    /// Runtime console lines captured during the session.
    pub lines: Vec<String>,
}

/// Aggregated telemetry rendered by the stats view.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    /// Distinct projects seen across both databases.
    pub projects: u64,
    /// Distinct tracked files.
    pub tracked_files: u64,
    /// Latest tracked line total.
    pub tracked_lines: u64,
    /// Latest tracked byte total.
    pub tracked_bytes: u64,
    /// Stored code snapshots.
    pub snapshots: u64,
    /// Snapshots that carry a unified diff hunk.
    pub patches: u64,
    /// Lines added across the whole history.
    pub lifetime_added: u64,
    /// Lines removed across the whole history.
    pub lifetime_removed: u64,
    /// Lines added today.
    pub today_added: u64,
    /// Lines removed today.
    pub today_removed: u64,
    /// Stored preview sessions.
    pub sessions: u64,
    /// Total active preview duration in seconds.
    pub preview_seconds: u64,
    /// Highest measured preview frame rate.
    pub peak_fps: f32,
    /// Runtime console lines stored with preview sessions.
    pub preview_logs: u64,
    /// Date of the newest preview session.
    pub last_session: String,
}

/// Writes scan and save events into the telemetry databases.
pub struct HistoryLoader {
    root: PathBuf,
    project: String,
    db: TelemetryDb,
    /// Last recorded line and byte counts per relative path.
    last: HashMap<String, (u64, u64)>,
}

impl HistoryLoader {
    /// Opens the databases of one project and restores the known file state.
    pub fn new(root: &Path, project: &str) -> Self {
        let db = TelemetryDb::new(root);
        let mut last: HashMap<String, (u64, u64)> = HashMap::new();
        for snapshot in db.snapshots() {
            last.insert(snapshot.path, (snapshot.lines, snapshot.bytes));
        }
        Self {
            root: root.to_path_buf(),
            project: project.to_owned(),
            db,
            last,
        }
    }

    /// True when the root or the file belongs to the built-in examples.
    fn excluded(&self, path: &Path) -> bool {
        db::is_builtin_example(&self.root, &self.root) || db::is_builtin_example(path, &self.root)
    }

    /// Records one saved file. Returns false when the save is not tracked.
    pub fn record_save(&mut self, path: &Path, previous: &str, current: &str) -> bool {
        if self.excluded(path) {
            return false;
        }
        let relative = relative_path(&self.root, path);
        let (added, removed, diff) = describe_change(previous, current);
        let lines = count_lines(current.as_bytes());
        let bytes = current.len() as u64;
        let snapshot = CodeSnapshot {
            timestamp: db::now_seconds(),
            date: db::today(),
            project: self.project.clone(),
            path: relative.clone(),
            lines,
            bytes,
            added_lines: added,
            removed_lines: removed,
            diff,
        };
        self.db.append_snapshot(&snapshot);
        self.last.insert(relative, (lines, bytes));
        true
    }

    /// Records a completed scan, skipping files that did not change.
    ///
    /// Returns the number of snapshots written.
    pub fn record_scan(&mut self, files: &[FileEntry]) -> u64 {
        if db::is_builtin_example(&self.root, &self.root) {
            return 0;
        }
        let date = db::today();
        let timestamp = db::now_seconds();
        let mut written = 0;
        for file in files {
            if db::is_builtin_example(&file.path, &self.root) {
                continue;
            }
            let previous = self.last.get(&file.rel).copied();
            if previous == Some((file.lines, file.bytes)) {
                continue;
            }
            let (added, removed) = line_delta(previous, file.lines);
            let snapshot = CodeSnapshot {
                timestamp,
                date: date.clone(),
                project: self.project.clone(),
                path: file.rel.clone(),
                lines: file.lines,
                bytes: file.bytes,
                added_lines: added,
                removed_lines: removed,
                diff: String::new(),
            };
            self.db.append_snapshot(&snapshot);
            self.last.insert(file.rel.clone(), (file.lines, file.bytes));
            written += 1;
        }
        written
    }

    /// Stores one finished browser runner session.
    pub fn record_browser(&self, seconds: u64, peak_fps: f32, logs: Vec<String>) {
        if db::is_builtin_example(&self.root, &self.root) {
            return;
        }
        self.db.append_session(&BrowserSession {
            date: db::today(),
            project: self.project.clone(),
            seconds,
            peak_fps,
            logs,
        });
    }

    /// Aggregates both databases into one summary.
    pub fn stats(&self) -> Stats {
        let snapshots = self.db.snapshots();
        let sessions = self.db.sessions();
        let today = db::today();

        let mut stats = Stats::default();
        let mut projects: HashSet<String> = HashSet::new();
        let mut files: HashMap<String, (u64, u64)> = HashMap::new();

        for snapshot in &snapshots {
            files.insert(snapshot.path.clone(), (snapshot.lines, snapshot.bytes));
            projects.insert(snapshot.project.clone());
            stats.lifetime_added = stats.lifetime_added.saturating_add(snapshot.added_lines);
            stats.lifetime_removed = stats
                .lifetime_removed
                .saturating_add(snapshot.removed_lines);
            if !snapshot.diff.is_empty() {
                stats.patches = stats.patches.saturating_add(1);
            }
            if snapshot.date == today {
                stats.today_added = stats.today_added.saturating_add(snapshot.added_lines);
                stats.today_removed = stats.today_removed.saturating_add(snapshot.removed_lines);
            }
        }

        stats.snapshots = snapshots.len() as u64;
        stats.tracked_files = files.len() as u64;
        stats.tracked_lines = files.values().map(|(lines, _)| *lines).sum();
        stats.tracked_bytes = files.values().map(|(_, bytes)| *bytes).sum();
        stats.sessions = sessions.len() as u64;

        for session in &sessions {
            projects.insert(session.project.clone());
            stats.preview_seconds = stats.preview_seconds.saturating_add(session.seconds);
            stats.preview_logs = stats
                .preview_logs
                .saturating_add(session.logs.len() as u64);
            if session.peak_fps > stats.peak_fps {
                stats.peak_fps = session.peak_fps;
            }
            if session.date > stats.last_session {
                stats.last_session = session.date.clone();
            }
        }

        stats.projects = projects.len() as u64;
        stats
    }

    /// Groups the stored snapshots into one entry per day, newest first.
    ///
    /// Snapshots are replayed in timestamp order so every day carries the
    /// tracked line and byte totals at the end of that day.
    pub fn daily(&self) -> Vec<DayStat> {
        let mut snapshots = self.db.snapshots();
        snapshots.sort_by_key(|snapshot| snapshot.timestamp);

        let mut latest: HashMap<String, (u64, u64)> = HashMap::new();
        let mut days: HashMap<String, DayStat> = HashMap::new();
        for snapshot in &snapshots {
            latest.insert(snapshot.path.clone(), (snapshot.lines, snapshot.bytes));
            let day = days.entry(snapshot.date.clone()).or_insert_with(|| DayStat {
                date: snapshot.date.clone(),
                added: 0,
                removed: 0,
                snapshots: 0,
                total_lines: 0,
                total_bytes: 0,
            });
            day.added = day.added.saturating_add(snapshot.added_lines);
            day.removed = day.removed.saturating_add(snapshot.removed_lines);
            day.snapshots = day.snapshots.saturating_add(1);
            day.total_lines = latest.values().map(|(lines, _)| *lines).sum();
            day.total_bytes = latest.values().map(|(_, bytes)| *bytes).sum();
        }

        let mut list: Vec<DayStat> = days.into_values().collect();
        list.sort_by(|left, right| right.date.cmp(&left.date));
        list
    }

    /// Per-file snapshot timelines, ordered by path.
    pub fn files(&self) -> Vec<FileHistory> {
        let mut grouped: HashMap<String, Vec<(u64, FilePoint)>> = HashMap::new();
        for snapshot in self.db.snapshots() {
            grouped
                .entry(snapshot.path.clone())
                .or_default()
                .push((
                    snapshot.timestamp,
                    FilePoint {
                        date: snapshot.date,
                        lines: snapshot.lines,
                        bytes: snapshot.bytes,
                        added: snapshot.added_lines,
                        removed: snapshot.removed_lines,
                        diff: snapshot.diff,
                    },
                ));
        }

        let mut list: Vec<FileHistory> = grouped
            .into_iter()
            .map(|(path, mut points)| {
                points.sort_by_key(|(timestamp, _)| *timestamp);
                FileHistory {
                    path,
                    points: points.into_iter().map(|(_, point)| point).collect(),
                }
            })
            .collect();
        list.sort_by(|left, right| left.path.cmp(&right.path));
        list
    }

    /// Browser runtime grouped per day and project, oldest first.
    pub fn runtime_days(&self) -> Vec<RuntimeDay> {
        let mut grouped: HashMap<(String, String), RuntimeDay> = HashMap::new();
        for session in self.db.sessions() {
            let key = (session.date.clone(), session.project.clone());
            let day = grouped.entry(key).or_insert_with(|| RuntimeDay {
                date: session.date.clone(),
                project: session.project.clone(),
                seconds: 0,
                sessions: 0,
            });
            day.seconds = day.seconds.saturating_add(session.seconds);
            day.sessions = day.sessions.saturating_add(1);
        }

        let mut list: Vec<RuntimeDay> = grouped.into_values().collect();
        list.sort_by(|left, right| {
            left.date
                .cmp(&right.date)
                .then_with(|| left.project.cmp(&right.project))
        });
        list
    }

    /// Stored browser sessions with their console logs, newest first.
    pub fn runtime_logs(&self) -> Vec<RuntimeLog> {
        self.db
            .sessions()
            .into_iter()
            .rev()
            .map(|session| RuntimeLog {
                date: session.date,
                project: session.project,
                seconds: session.seconds,
                peak_fps: session.peak_fps,
                lines: session.logs,
            })
            .collect()
    }
}

/// Converts an absolute path into a forward-slash path relative to the root.
fn relative_path(root: &Path, path: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(relative) => relative
            .components()
            .map(|component| component.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => path.to_string_lossy().replace('\\', "/"),
    }
}

/// Line delta against the previous saved line count.
fn line_delta(previous: Option<(u64, u64)>, lines: u64) -> (u64, u64) {
    match previous {
        Some((previous_lines, _)) if lines >= previous_lines => (lines - previous_lines, 0),
        Some((previous_lines, _)) => (0, previous_lines - lines),
        None => (lines, 0),
    }
}

/// Computes added/removed line counts and unified diff hunks between two texts.
fn describe_change(previous: &str, current: &str) -> (u64, u64, String) {
    let old: Vec<&str> = previous.lines().collect();
    let new: Vec<&str> = current.lines().collect();

    let mut prefix = 0;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old.len() - prefix
        && suffix < new.len() - prefix
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }

    let removed = old.len() - prefix - suffix;
    let added = new.len() - prefix - suffix;
    if removed == 0 && added == 0 {
        return (0, 0, String::new());
    }

    let lead = prefix.min(DIFF_CONTEXT);
    let start = prefix - lead;
    let trail = suffix.min(DIFF_CONTEXT);
    let old_count = lead + removed + trail;
    let new_count = lead + added + trail;

    let mut hunk = format!(
        "@@ -{},{} +{},{} @@\n",
        start + 1,
        old_count,
        start + 1,
        new_count
    );
    for line in &old[start..prefix] {
        hunk.push(' ');
        hunk.push_str(line);
        hunk.push('\n');
    }
    for line in &old[prefix..prefix + removed] {
        hunk.push('-');
        hunk.push_str(line);
        hunk.push('\n');
    }
    for line in &new[prefix..prefix + added] {
        hunk.push('+');
        hunk.push_str(line);
        hunk.push('\n');
    }
    for line in &old[old.len() - trail..] {
        hunk.push(' ');
        hunk.push_str(line);
        hunk.push('\n');
    }

    (added as u64, removed as u64, hunk)
}
