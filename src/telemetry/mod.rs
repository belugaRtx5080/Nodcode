// Persistent code history and browser runtime telemetry.
//
// The telemetry module owns two dedicated databases below `.nodcode/db/`:
// `code_history.db` for daily and per-file code snapshots and
// `browser_runtime.db` for preview sessions. `loader.rs` is the single pipeline
// that turns scan results and editor saves into stored snapshots, `db.rs` owns
// the append-only files, `profiler.rs` measures preview sessions and
// `stats_view.rs` renders the aggregates.
//
// Built-in examples are materialized below `.nodcode/examples/`. They are never
// counted in code statistics and never recorded in telemetry.
pub mod db;
pub mod loader;
pub mod profiler;
pub mod stats_view;
pub mod sys_monitor;

use std::path::Path;

use crate::modules::fs_scanner::FileEntry;

use self::loader::{DayStat, FileHistory, RuntimeDay, RuntimeLog, Stats};

/// Number of console lines kept with one preview session.
const MAX_SESSION_LOGS: usize = 80;

/// Aggregates shared by the statistics page and the embedded usage views.
struct Cache {
    stats: Stats,
    days: Vec<DayStat>,
    files: Vec<FileHistory>,
    runtime: Vec<RuntimeDay>,
    logs: Vec<RuntimeLog>,
}

/// Root telemetry facade used by the app.
pub struct Telemetry {
    loader: loader::HistoryLoader,
    profiler: profiler::PreviewProfiler,
    /// Cached aggregates so drawing a frame never touches the disk.
    cache: Option<Cache>,
    /// Persistent statistics page state (selection, filters, animations).
    view: stats_view::StatsView,
    /// Kernel-accurate process and per-core sampler shared with NodBar.
    monitor: sys_monitor::SystemMonitor,
}

impl Telemetry {
    /// Opens telemetry for the given project root.
    pub fn new(root: &Path) -> Self {
        let project = project_name(root);
        let mut monitor = sys_monitor::SystemMonitor::new();
        monitor.set_project_root(root);
        Self {
            loader: loader::HistoryLoader::new(root, &project),
            profiler: profiler::PreviewProfiler::default(),
            cache: None,
            view: stats_view::StatsView::default(),
            monitor,
        }
    }

    /// Advances the 500 ms kernel sampler; early frames do no filesystem work.
    pub fn tick(&mut self) {
        self.monitor.tick();
    }

    /// Read-only kernel metrics for NodBar, the debug HUD and Statistics.
    pub fn monitor(&self) -> &sys_monitor::SystemMonitor {
        &self.monitor
    }

    /// Points telemetry at a new project root and drops stale aggregates.
    pub fn attach(&mut self, root: &Path) {
        *self = Self::new(root);
    }

    /// Records one saved file, including its diff against the previous save.
    pub fn record_save(&mut self, path: &Path, previous: &str, current: &str) {
        if self.loader.record_save(path, previous, current) {
            self.cache = None;
        }
    }

    /// Records a completed scan, skipping unchanged files and examples.
    pub fn record_scan(&mut self, files: &[FileEntry]) {
        if self.loader.record_scan(files) > 0 {
            self.cache = None;
        }
    }

    /// Starts measuring a preview session.
    pub fn preview_started(&mut self) {
        self.profiler.start();
    }

    /// Samples one frame delta while a preview is active.
    pub fn sample_frame(&mut self, dt: f32) {
        self.profiler.sample(dt);
    }

    /// Merges one frame and execution layer batch posted by the page bridge.
    pub fn ingest_profile(&mut self, sample: profiler::ProfileSample) {
        self.profiler.ingest(sample);
    }

    /// Shows or hides the profiler drawer.
    pub fn toggle_profiler(&mut self) {
        self.profiler.toggle();
    }

    /// True while the profiler drawer is open or animating.
    pub fn profiler_active(&self) -> bool {
        self.profiler.active()
    }

    /// Renders the live profiler drawer above the workspace.
    pub fn profiler_ui(&mut self, ctx: &egui::Context) {
        self.profiler.ui(ctx);
    }

    /// Stores a finished preview session with its runtime console logs.
    pub fn preview_stopped(&mut self, logs: Vec<String>) {
        let Some(capture) = self.profiler.finish() else {
            return;
        };
        let mut logs = logs;
        logs.push(capture.summary());
        if logs.len() > MAX_SESSION_LOGS {
            let excess = logs.len() - MAX_SESSION_LOGS;
            logs.drain(0..excess);
        }
        self.loader
            .record_browser(capture.seconds, capture.peak_fps, logs);
        self.cache = None;
    }

    /// Renders the full statistics page in the main workspace pane.
    pub fn page(&mut self, ui: &mut egui::Ui) {
        self.collect();
        let monitor = &self.monitor;
        if let Some(cache) = self.cache.as_ref() {
            stats_view::page(
                ui,
                &mut self.view,
                &cache.stats,
                &cache.days,
                &cache.files,
                &cache.runtime,
                &cache.logs,
                monitor,
            );
        }
    }

    /// Restarts the statistics entrance animation when its rail tab opens.
    pub fn enter_stats(&mut self) {
        self.view.appear();
    }

    /// Builds every aggregate once and keeps it until the next write event.
    fn collect(&mut self) {
        if self.cache.is_some() {
            return;
        }
        self.cache = Some(Cache {
            stats: self.loader.stats(),
            days: self.loader.daily(),
            files: self.loader.files(),
            runtime: self.loader.runtime_days(),
            logs: self.loader.runtime_logs(),
        });
    }
}

/// Human-readable project name for a root path.
fn project_name(root: &Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| root.display().to_string())
}
