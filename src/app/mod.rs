// Application entry point and root state.
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use egui::{
    Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, RichText, Sense, Stroke, Vec2,
};

use crate::modules::animations::{self, Transition};
use crate::modules::bench_runner::BenchRunner;
use crate::modules::browser_runner::{open_in_system_browser, parse_port, Runner};
use crate::modules::canvas_grid::{CanvasOutcome, CanvasState};
use crate::modules::code_editor::{self, CodeEditor, SplitMode};
use crate::modules::compiler_xray::XrayState;
use crate::modules::console::{ConsoleState, Level, Line};
use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::fs_scanner::{Scan, ScanEvent, ScanResult};
use crate::modules::hub_view::{self, examples, HubAction, HubState};
use crate::modules::nod_harness::tool_engine::{self, ToolEngine};
use crate::modules::nod_harness::NodHarness;
use crate::modules::nod_bar::{BarTab, NodBar};
use crate::modules::plugin_host::PluginHost;
use crate::modules::settings::{AppMode, Settings, SettingsOutcome};
use crate::modules::sidebar_tree::{self, CreateRequest, SidebarAction, SidebarTree};
use crate::modules::storage::{Language, LanguageStat, StorageStats};
use crate::modules::telemetry::Telemetry;
use crate::modules::terminal::{self, Terminal, TerminalClick};
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::{self, palette};

/// Which top-level screen is visible.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Hub,
    Workspace,
}

/// Which left activity rail entry is selected.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Activity {
    Explorer,
    Canvas,
    Runner,
    Harness,
    Statistics,
    Settings,
}

impl Activity {
    /// Upper rail group from top to bottom.
    const TOP: [Activity; 4] = [
        Activity::Explorer,
        Activity::Canvas,
        Activity::Runner,
        Activity::Harness,
    ];
    /// Lower rail group from the very bottom upwards.
    const BOTTOM: [Activity; 2] = [Activity::Settings, Activity::Statistics];

    fn index(self) -> usize {
        match self {
            Activity::Explorer => 0,
            Activity::Canvas => 1,
            Activity::Runner => 2,
            Activity::Harness => 3,
            Activity::Statistics => 4,
            Activity::Settings => 5,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Activity::Explorer => "Explorer",
            Activity::Canvas => "Architecture Canvas",
            Activity::Runner => "Web Runner",
            Activity::Harness => "NodHarness",
            Activity::Statistics => "Statistics",
            Activity::Settings => "Settings",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Activity::Explorer => Icon::Explorer,
            Activity::Canvas => Icon::Canvas,
            Activity::Runner => Icon::Play,
            Activity::Harness => Icon::Harness,
            Activity::Statistics => Icon::Chart,
            Activity::Settings => Icon::Gear,
        }
    }
}

/// One quick-palette row.
struct PaletteEntry {
    label: String,
    hint: String,
    action: PaletteAction,
}

/// What selecting a quick-palette row does.
#[derive(Clone)]
enum PaletteAction {
    Open(PathBuf),
    NewFile,
    NewFolder,
    NewUntitled,
    ToggleTerminal,
    RunFile,
    RunBench,
    RunPlugin(usize),
    Canvas,
    Statistics,
    ModeClassic,
    ModeFull,
}

/// State of the floating command/file palette.
#[derive(Default)]
struct PaletteState {
    open: bool,
    query: String,
    selected: usize,
    focus: bool,
}

/// Hard cap on collected project-search hits, keeping the modal responsive.
const SEARCH_LIMIT: usize = 600;

/// One matching line in the project-wide search.
#[derive(Clone)]
struct SearchHit {
    path: PathBuf,
    rel: String,
    line: usize,
    text: String,
}

/// One worker batch of project-search results.
struct SearchBatch {
    generation: u64,
    hits: Vec<SearchHit>,
    done: bool,
}

/// Multi-threaded project-wide text search state.
#[derive(Default)]
struct ProjectSearch {
    open: bool,
    query: String,
    hits: Vec<SearchHit>,
    receiver: Option<Receiver<SearchBatch>>,
    generation: u64,
    running: bool,
    selected: usize,
    focus: bool,
    capped: bool,
}

impl ProjectSearch {
    /// Spawns one worker per CPU slice and streams matched lines back.
    fn start(&mut self, root: &Path, files: Vec<PathBuf>, query: &str) {
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        self.hits.clear();
        self.selected = 0;
        self.capped = false;
        self.running = false;
        self.receiver = None;

        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return;
        }
        let root = root.to_path_buf();
        let files: Vec<PathBuf> = files
            .into_iter()
            .filter(|path| !ignored_search_path(path, &root))
            .collect();
        if files.is_empty() {
            return;
        }

        let workers = std::thread::available_parallelism()
            .map(|value| value.get())
            .unwrap_or(4)
            .clamp(1, 8);
        let chunk_size = files.len().div_ceil(workers).max(1);
        let (sender, receiver) = mpsc::channel();
        for chunk in files.chunks(chunk_size) {
            let sender = sender.clone();
            let chunk = chunk.to_vec();
            let needle = needle.clone();
            let root = root.clone();
            std::thread::spawn(move || {
                let mut hits = Vec::new();
                for path in chunk {
                    let Ok(metadata) = std::fs::metadata(&path) else {
                        continue;
                    };
                    if !metadata.is_file() || metadata.len() > 4 * 1024 * 1024 {
                        continue;
                    }
                    let Ok(text) = std::fs::read_to_string(&path) else {
                        continue;
                    };
                    let rel = path
                        .strip_prefix(&root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .replace('\\', "/");
                    for (index, line) in text.lines().enumerate() {
                        if line.to_lowercase().contains(&needle) {
                            hits.push(SearchHit {
                                path: path.clone(),
                                rel: rel.clone(),
                                line: index + 1,
                                text: line.trim().chars().take(180).collect(),
                            });
                            if hits.len() >= SEARCH_LIMIT {
                                break;
                            }
                        }
                    }
                    if hits.len() >= SEARCH_LIMIT {
                        break;
                    }
                }
                let _ = sender.send(SearchBatch {
                    generation,
                    hits,
                    done: true,
                });
            });
        }
        self.receiver = Some(receiver);
        self.running = true;
    }

    /// Drains worker batches and merges them into one sorted result list.
    fn poll(&mut self, ctx: &egui::Context) {
        let Some(receiver) = self.receiver.as_ref() else {
            return;
        };
        let mut done = false;
        loop {
            match receiver.try_recv() {
                Ok(batch) => {
                    if batch.generation != self.generation {
                        continue;
                    }
                    self.hits.extend(batch.hits);
                    if self.hits.len() >= SEARCH_LIMIT {
                        self.capped = true;
                    }
                    done |= batch.done;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    done = true;
                    break;
                }
            }
        }
        if done {
            self.receiver = None;
            self.running = false;
            self.hits
                .sort_by(|a, b| a.rel.cmp(&b.rel).then(a.line.cmp(&b.line)));
        }
        ctx.request_repaint();
    }
}

/// True when a path lives inside `.git` or a `target` build directory.
fn ignored_search_path(path: &Path, root: &Path) -> bool {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .any(|component| {
            let name = component.as_os_str().to_string_lossy();
            name == ".git" || name == "target"
        })
}


/// Starts the native NodCode window.
pub fn run() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 860.0])
            .with_min_inner_size([900.0, 600.0])
            .with_title("NodCode"),
        ..Default::default()
    };
    eframe::run_native(
        "NodCode",
        options,
        Box::new(|cc| {
            let app = NodCodeApp::new();
            theme::apply(&cc.egui_ctx, app.settings.theme);
            Ok(Box::new(app))
        }),
    )
}

/// Root application state.
pub struct NodCodeApp {
    settings: Settings,
    /// Workspace portfolio root shown by the hub.
    home_root: PathBuf,
    /// Active project root shown by the workspace.
    root: PathBuf,
    scan: Option<Scan>,
    scan_result: ScanResult,
    scanning: bool,
    found_so_far: u64,
    hub: HubState,
    canvas: CanvasState,
    sidebar: SidebarTree,
    editor: CodeEditor,
    runner: Runner,
    console: ConsoleState,
    /// Code history and browser runtime telemetry for the active project.
    telemetry: Telemetry,
    screen: Screen,
    activity: Activity,
    /// Animated hover/selection glow for each activity rail entry.
    activity_glow: [Transition; 6],
    /// Fade used when moving between the hub and the workspace.
    screen_fade: Transition,
    picker: Option<Receiver<Option<PathBuf>>>,
    last_scan_root: Option<PathBuf>,
    /// Bottom-docked terminal drawer.
    terminal: Terminal,
    /// Animated glow of the terminal rail entry.
    terminal_glow: Transition,
    /// NodHarness full-workspace chat tab; NodBar owns the top-center capsule.
    harness: NodHarness,
    /// Morphing top-center NodBar capsule and its expanded agent card.
    nod_bar: NodBar,
    /// Embedded assembly/LLVM IR explorer and binary section inspector.
    xray: XrayState,
    /// Native release-mode micro-benchmark runner.
    bench: BenchRunner,
    /// Extension host scanning `.nodcode/plugins`.
    plugins: PluginHost,
    /// Floating command and file palette.
    palette: PaletteState,
    /// Multi-threaded project-wide text search.
    search: ProjectSearch,
    /// Tactile hover glow of the two first-run onboarding cards.
    onboarding_glow: [Transition; 2],
    /// Fraction of the workspace width owned by the editor in split view.
    split_ratio: f32,
    /// Animated hover/drag glow of the tonal splitter.
    split_glow: Transition,
    /// Reveal transition for the split-view divider and right pane.
    split_reveal: Transition,
    /// Last canvas tile selection observed in split canvas mode.
    canvas_selection: Option<String>,
    /// Latest rendered frame of the running localhost preview.
    preview_texture: Option<egui::TextureHandle>,
    /// URL the cached preview frame belongs to.
    preview_texture_url: String,
    /// In-flight headless capture returning `(url, png bytes)`.
    preview_capture: Option<Receiver<(String, Result<Vec<u8>, String>)>>,
    /// Last embedded-preview capture failure.
    preview_frame_error: Option<String>,
    /// When the cached preview frame was produced.
    preview_frame_at: Instant,
}

impl NodCodeApp {
    /// Builds the app directly in the workspace without touching the filesystem.
    pub fn new() -> Self {
        let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let settings = Settings::load(&root);
        // Telemetry opens the project databases, so it must see the final root.
        let telemetry = Telemetry::new(&root);
        let harness = NodHarness::new(&root);
        let plugins = PluginHost::new(&root);

        let mut activity_glow = [Transition::new(0.0, 18.0); 6];
        activity_glow[Activity::Explorer.index()] = Transition::new(1.0, 18.0);

        let mut app = Self {
            settings,
            home_root: root.clone(),
            root,
            scan: None,
            scan_result: ScanResult::default(),
            scanning: false,
            found_so_far: 0,
            hub: HubState::default(),
            canvas: CanvasState::default(),
            sidebar: SidebarTree::default(),
            editor: CodeEditor::default(),
            runner: Runner::default(),
            console: ConsoleState::default(),
            telemetry,
            screen: Screen::Workspace,
            activity: Activity::Explorer,
            activity_glow,
            screen_fade: Transition::new(1.0, 16.0),
            picker: None,
            last_scan_root: None,
            terminal: Terminal::default(),
            terminal_glow: Transition::new(0.0, 18.0),
            harness,
            nod_bar: NodBar::default(),
            xray: XrayState::new(),
            bench: BenchRunner::default(),
            plugins,
            palette: PaletteState::default(),
            search: ProjectSearch::default(),
            onboarding_glow: [Transition::new(0.0, 14.0); 2],
            split_ratio: 0.52,
            split_glow: Transition::new(0.0, 22.0),
            split_reveal: Transition::new(0.0, 16.0),
            canvas_selection: None,
            preview_texture: None,
            preview_texture_url: String::new(),
            preview_capture: None,
            preview_frame_error: None,
            preview_frame_at: Instant::now(),
        };
        // A persisted Classic workspace reopens straight into a scratchpad.
        if app.settings.mode == AppMode::Classic && app.settings.onboarding_completed {
            app.editor.set_classic(true);
            app.editor.open_untitled();
        }
        app
    }

    /// Starts a non-blocking scan for the given root.
    fn start_scan(&mut self, root: PathBuf) {
        if self.scanning && self.last_scan_root.as_deref() == Some(root.as_path()) {
            return;
        }
        self.last_scan_root = Some(root.clone());
        self.root = root.clone();
        self.scan_result = ScanResult::default();
        self.found_so_far = 0;
        self.scanning = true;
        self.scan = Some(Scan::start(root));
    }

    /// Switches the active project and starts a fresh scan.
    fn load_root(&mut self, path: PathBuf, screen: Screen) {
        self.stop_preview();
        self.editor.close();
        self.editor.set_split_mode(SplitMode::Single);
        self.split_ratio = 0.52;
        self.split_glow.restart_from(0.0);
        self.split_reveal.restart_from(0.0);
        self.canvas_selection = None;
        self.preview_texture = None;
        self.preview_texture_url.clear();
        self.preview_capture = None;
        self.preview_frame_error = None;
        self.canvas.loaded_root = None;
        self.canvas.positions.clear();
        self.console.clear();
        // The experience choice is global: opening another project must not
        // replay the first-run onboarding or drop the selected mode.
        let onboarding = self.settings.onboarding_completed;
        let mode = self.settings.mode;
        self.settings = Settings::load(&path);
        self.settings.onboarding_completed = onboarding;
        self.settings.mode = mode;
        self.telemetry.attach(&path);
        self.harness = NodHarness::new(&path);
        self.plugins.set_root(&path);
        self.nod_bar.reset();
        self.xray = XrayState::new();
        self.start_scan(path);
        self.screen = screen;
        self.activity = Activity::Explorer;
        self.screen_fade.restart_from(0.0);
    }

    /// Returns to the hub with a soft fade and no destructive rescan of a project.
    fn go_home(&mut self) {
        self.stop_preview();
        self.editor.close();
        self.activity = Activity::Explorer;

        let home = self.home_root.clone();
        if self.root != home {
            self.load_root(home, Screen::Hub);
        } else if self.scan.is_none() && self.scan_result.files.is_empty() {
            self.start_scan(home);
        }

        self.screen = Screen::Hub;
        self.screen_fade.restart_from(0.0);
    }

    /// Loads a `.gguf` dropped anywhere on the window into NodHarness.
    fn handle_global_gguf_drop(&mut self, ctx: &egui::Context) {
        if self.settings.mode != AppMode::Full {
            return;
        }
        let dropped: Vec<PathBuf> = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .filter_map(|file| file.path.clone())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        let has_gguf = dropped.iter().any(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .map(|extension| extension.eq_ignore_ascii_case("gguf"))
                .unwrap_or(false)
        });
        if !has_gguf {
            return;
        }
        self.harness.drop_gguf(&dropped);
        self.nod_bar.expand_to(BarTab::Models);
        ctx.request_repaint();
    }

    /// Executes queued model tool calls against the live editor buffer.
    ///
    /// Build and Goal completions may contain `read_file`, `edit_file`,
    /// `create_file` or `list_files` calls. `ToolEngine` updates the open
    /// `CodeEditor` in place; a write also opens the target file and starts a
    /// project rescan so the sidebar, canvas and storage totals stay current.
    fn flush_harness_tools(&mut self) -> bool {
        let Some(payload) = self.harness.take_tool_payload() else {
            return false;
        };
        if !self.harness.mode.mode.allows_writes() {
            self.harness.last_error =
                Some("Plan mode is read-only; model file tools were not executed.".to_owned());
            return false;
        }
        let calls = tool_engine::extract_tool_calls(&payload);
        if calls.is_empty() {
            return false;
        }

        let engine = ToolEngine::new(&self.root);
        let mut rescanned = false;
        for call in calls {
            let writes = matches!(call.name.as_str(), "edit_file" | "create_file");
            let trace = engine.execute(&call, &mut self.editor);
            if writes && trace.ok {
                rescanned = true;
                if let Some(path) = tool_target(&self.root, &trace.arguments) {
                    if path.is_file() && self.editor.path.as_deref() != Some(path.as_path()) {
                        let _ = self.editor.open(&path);
                    }
                    self.harness.attachment = Some(path);
                }
            }
            self.harness.note_tool_trace(trace);
        }

        if rescanned {
            self.start_scan(self.root.clone());
        }
        rescanned
    }

    /// Restores the file snapshots queued by "Undo AI Edit" / "Revert Goal".
    ///
    /// Each snapshot is written back byte for byte (or its newly created file is
    /// deleted), the open editor buffer is reloaded from disk and the project is
    /// rescanned so the sidebar, canvas and storage totals stay exact.
    fn flush_harness_reverts(&mut self) -> bool {
        let backups = self.harness.take_pending_reverts();
        if backups.is_empty() {
            return false;
        }
        let mut restored = false;
        for backup in backups {
            let outcome = match backup.previous_content.as_ref() {
                Some(content) => std::fs::write(&backup.path, content),
                None => match std::fs::remove_file(&backup.path) {
                    Ok(()) => Ok(()),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                    Err(error) => Err(error),
                },
            };
            match outcome {
                Ok(()) => {
                    self.editor.reload_from_disk(&backup.path);
                    restored = true;
                }
                Err(error) => {
                    self.harness.last_error = Some(format!(
                        "Could not undo the AI edit on {}: {error}",
                        backup.path.display()
                    ));
                }
            }
        }
        if restored {
            self.start_scan(self.root.clone());
        }
        restored
    }

    /// Polls the background scan and folds its result into the app.
    fn poll_scan(&mut self) {
        let mut events = Vec::new();
        if let Some(scan) = self.scan.as_mut() {
            while let Some(event) = scan.poll() {
                events.push(event);
                if events.len() >= 256 {
                    break;
                }
            }
        }

        for event in events {
            match event {
                ScanEvent::Progress(count) => {
                    self.found_so_far = count;
                }
                ScanEvent::Done(result) => {
                    self.scan = None;
                    self.scanning = false;
                    self.found_so_far = result.stats.files;
                    let root = result.root.clone();
                    self.scan_result = result;
                    if !root.as_os_str().is_empty() {
                        self.root = root;
                    }
                    if self.canvas.loaded_root.as_deref() != Some(self.root.as_path()) {
                        self.canvas.load(&self.root);
                        self.canvas.loaded_root = Some(self.root.clone());
                    }
                    self.canvas.sync(&self.scan_result.files);
                    self.settings.save(&self.root);
                    self.telemetry.record_scan(&self.scan_result.files);
                }
                ScanEvent::Failed(message) => {
                    self.scan = None;
                    self.scanning = false;
                    self.console.push(Level::Error, message);
                    self.console.open = true;
                }
            }
        }
    }

    /// Polls the folder picker thread.
    fn poll_picker(&mut self) {
        let received = self.picker.as_ref().map(|receiver| receiver.try_recv());
        match received {
            Some(Ok(Some(path))) => {
                self.picker = None;
                self.home_root = path.clone();
                self.load_root(path, Screen::Workspace);
            }
            Some(Ok(None)) => {
                self.picker = None;
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.picker = None;
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }
    }

    /// Opens the native folder picker on a worker thread.
    fn pick_folder(&mut self) {
        if self.picker.is_some() {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new().pick_folder();
            let _ = sender.send(picked);
        });
        self.picker = Some(receiver);
    }

    /// Handles one frame of hub actions.
    fn handle_hub_action(&mut self, action: HubAction) {
        if action.open_settings {
            self.screen = Screen::Workspace;
            self.activity = Activity::Settings;
            self.sidebar.open = false;
        }
        if action.pick_folder {
            self.pick_folder();
        }
        if action.new_project {
            let default_dir = self.home_root.clone();
            self.hub.open_new_project(&default_dir);
        }
        if let Some(folder) = action.create_project {
            self.load_root(folder, Screen::Workspace);
        }
        if let Some(path) = action.open_project {
            self.load_root(path, Screen::Workspace);
        }
        if let Some(example) = action.open_example {
            self.open_example(example);
        }
    }

    /// Creates a file or folder on disk, reveals it and rescans.
    fn create_entry(&mut self, request: CreateRequest) {
        self.scanning = false;
        let path = self.root.join(&request.rel);
        let contents = if request.folder || !request.starter {
            String::new()
        } else {
            Language::from_path(&path)
                .starter_snippet()
                .unwrap_or("")
                .to_owned()
        };
        let created = if request.folder {
            std::fs::create_dir_all(&path)
        } else {
            path.parent()
                .map(|parent| std::fs::create_dir_all(parent))
                .unwrap_or_else(|| Ok(()))
                .and_then(|_| std::fs::write(&path, contents))
        };

        match created {
            Ok(()) => {
                if !request.folder {
                    self.open_editor_file(path);
                } else {
                    self.sidebar.note_folder(request.rel.clone());
                }
                self.sidebar.expanded.insert(request.rel.clone());
                self.sidebar.scroll_to = Some(request.rel);
                self.start_scan(self.root.clone());
            }
            Err(error) => {
                self.console.push(
                    Level::Error,
                    format!("Could not create {}: {error}", request.rel),
                );
                self.console.open = true;
            }
        }
    }

    /// Renames a file on disk, migrates its tile position and rescans.
    fn rename_file(&mut self, old: String, new: String) {
        self.scanning = false;
        let old_path = self.root.join(&old);
        let new_path = self.root.join(&new);
        if let Some(parent) = new_path.parent() {
            if let Err(error) = std::fs::create_dir_all(parent) {
                self.console.push(Level::Error, format!("Could not rename {old}: {error}"));
                self.console.open = true;
                return;
            }
        }
        match std::fs::rename(&old_path, &new_path) {
            Ok(()) => {
                if let Some(position) = self.canvas.positions.remove(&old) {
                    self.canvas.positions.insert(new.clone(), position);
                    self.canvas.dirty = true;
                }
                if self.editor.path.as_deref() == Some(old_path.as_path()) {
                    self.open_editor_file(new_path);
                }
                self.start_scan(self.root.clone());
            }
            Err(error) => {
                self.console.push(Level::Error, format!("Could not rename {old}: {error}"));
                self.console.open = true;
            }
        }
    }

    /// Materializes one bundled example and starts its preview in one click.
    fn open_example(&mut self, example: &'static examples::Example) {
        // Examples always live in the workspace portfolio, never inside another example.
        let base = self.home_root.clone();
        match example.materialize(&base) {
            Ok(folder) => {
                self.load_root(folder.clone(), Screen::Workspace);
                let main = folder.join(example.main);
                if let Err(error) = self.editor.open(&main) {
                    self.console.push(Level::Error, error);
                    self.console.open = true;
                }
                self.run_preview(main);
            }
            Err(error) => {
                self.console.push(Level::Error, error);
                self.console.open = true;
            }
        }
    }

    /// Sends a file to the local preview runner.
    fn run_preview(&mut self, main: PathBuf) {
        match self.runner.run(&self.root, &main, &mut self.console) {
            Ok(()) => self.telemetry.preview_started(),
            Err(_) => self.console.open = true,
        }
    }

    /// Stops the preview and stores its runtime session and console logs.
    fn stop_preview(&mut self) {
        if self.runner.running() {
            let logs: Vec<String> = self
                .console
                .lines
                .iter()
                .map(|line| line.text.clone())
                .collect();
            self.telemetry.preview_stopped(logs);
        }
        self.runner.stop();
    }

    /// Resolves the entry point for the current editor buffer.
    fn find_main_html(&self) -> Option<PathBuf> {
        if let Some(path) = &self.editor.path {
            if is_html(path) {
                return Some(path.clone());
            }
        }
        let index = self.root.join("index.html");
        if index.is_file() {
            return Some(index);
        }

        let mut root_level = None;
        let mut nested = None;
        for file in &self.scan_result.files {
            if is_html(&file.path) {
                if file.depth == 0 && root_level.is_none() {
                    root_level = Some(file.path.clone());
                }
                if nested.is_none() {
                    nested = Some(file.path.clone());
                }
            }
        }
        root_level.or(nested)
    }

    /// Runs the preview for the editor's project.
    fn run_from_editor(&mut self) {
        match self.find_main_html() {
            Some(main) => self.run_preview(main),
            None => {
                self.console.push(Level::Error, "No HTML entry point found");
                self.console.open = true;
            }
        }
    }

    /// Saves the active buffer and starts its native build/run pipeline.
    fn run_active_file(&mut self, ctx: &egui::Context) {
        if self.editor.is_untitled() {
            let _ = self.editor.save();
            if self.editor.is_untitled() {
                self.console
                    .push(Level::Error, "Save the untitled buffer before running it");
                self.console.open = true;
                return;
            }
        }
        let Some(path) = self.editor.path.clone() else {
            self.console.push(Level::Error, "No file is open");
            self.console.open = true;
            return;
        };
        if self.editor.dirty {
            if let Err(error) = self.editor.save() {
                self.console.push(Level::Error, error);
                self.console.open = true;
                return;
            }
        }
        if is_html(&path) {
            self.run_preview(path);
            return;
        }
        if is_wat(&path) {
            let index = self.root.join("index.html");
            if index.is_file() {
                let stem = path
                    .file_stem()
                    .and_then(|value| value.to_str())
                    .unwrap_or("main");
                let output = self.root.join(format!("{stem}.wasm"));
                match std::process::Command::new("wat2wasm")
                    .arg(&path)
                    .arg("-o")
                    .arg(&output)
                    .output()
                {
                    Ok(result) if result.status.success() => {
                        self.console.push(
                            Level::Info,
                            format!("Compiled {} to {}", path.display(), output.display()),
                        );
                        self.run_preview(index);
                    }
                    Ok(result) => {
                        let stderr = String::from_utf8_lossy(&result.stderr);
                        self.console
                            .push(Level::Error, format!("wat2wasm failed: {}", stderr.trim()));
                        self.console.open = true;
                    }
                    Err(error) => {
                        self.console.push(
                            Level::Error,
                            format!("Could not run wat2wasm: {error}"),
                        );
                        self.console.open = true;
                    }
                }
                return;
            }
        }
        self.terminal.run_file(&path, &self.root);
        ctx.request_repaint();
    }

    /// Saves the active buffer and starts a native release-mode benchmark.
    fn run_bench(&mut self, ctx: &egui::Context) {
        if self.editor.is_untitled() {
            let _ = self.editor.save();
            if self.editor.is_untitled() {
                self.console
                    .push(Level::Error, "Save the untitled buffer before benchmarking it");
                self.console.open = true;
                return;
            }
        }
        let Some(path) = self.editor.path.clone() else {
            self.console.push(Level::Error, "No file is open");
            self.console.open = true;
            return;
        };
        if self.editor.dirty {
            if let Err(error) = self.editor.save() {
                self.console.push(Level::Error, error);
                self.console.open = true;
                return;
            }
        }
        self.bench.start(path, self.root.clone());
        ctx.request_repaint();
    }

    /// Executes one plugin command through the terminal drawer.
    fn run_plugin(&mut self, index: usize, ctx: &egui::Context) {
        let Some(command) = self.plugins.command_for(index) else {
            self.console.push(
                Level::Error,
                "Plugin is not executable; install wasmtime or wasmi".to_owned(),
            );
            self.console.open = true;
            return;
        };
        self.screen = Screen::Workspace;
        self.terminal.open();
        self.terminal.run_raw(&command, &self.root);
        ctx.request_repaint();
    }

    /// Resolves a diagnostic path printed by a compiler against the project.
    fn resolve_terminal_path(&self, file: &str) -> PathBuf {
        let raw = Path::new(file);
        if raw.is_absolute() {
            return raw.to_path_buf();
        }
        let joined = self.root.join(raw);
        if joined.is_file() {
            return joined;
        }
        for entry in &self.scan_result.files {
            if entry.rel.ends_with(file) {
                return entry.path.clone();
            }
        }
        joined
    }

    /// Builds the quick-palette entries: IDE actions first, then project files.
    fn palette_entries(&self) -> Vec<PaletteEntry> {
        let action = |label: &str, action: PaletteAction| PaletteEntry {
            label: label.to_owned(),
            hint: "Action".to_owned(),
            action,
        };
        let mut entries = vec![
            action("New File", PaletteAction::NewFile),
            action("New Untitled Tab", PaletteAction::NewUntitled),
            action("New Folder", PaletteAction::NewFolder),
            action("Toggle Terminal", PaletteAction::ToggleTerminal),
            action("Run File", PaletteAction::RunFile),
            action("Benchmark File", PaletteAction::RunBench),
            action("Architecture Canvas", PaletteAction::Canvas),
            action("Statistics", PaletteAction::Statistics),
            action("Switch to Classic Mode", PaletteAction::ModeClassic),
            action("Switch to NodCode Full", PaletteAction::ModeFull),
        ];
        entries.extend(self.plugins.list().iter().enumerate().map(|(index, plugin)| {
            PaletteEntry {
                label: format!("Plugin: {}", plugin.name),
                hint: format!("Plugin · {}", plugin.kind.label()),
                action: PaletteAction::RunPlugin(index),
            }
        }));
        entries.extend(self.scan_result.files.iter().map(|file| PaletteEntry {
            label: file.rel.clone(),
            hint: file.language.name().to_owned(),
            action: PaletteAction::Open(file.path.clone()),
        }));
        entries
    }

    /// Fuzzy-filters the quick palette, best match first.
    fn filtered_palette(&self) -> Vec<PaletteEntry> {
        let needle = self.palette.query.trim();
        let mut scored: Vec<(i32, PaletteEntry)> = Vec::new();
        for entry in self.palette_entries() {
            if let Some(score) = fuzzy_score(needle, &entry.label) {
                scored.push((score, entry));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        scored
            .into_iter()
            .take(60)
            .map(|(_, entry)| entry)
            .collect()
    }

    /// Applies one quick-palette selection.
    fn handle_palette_action(&mut self, action: PaletteAction, ctx: &egui::Context) {
        match action {
            PaletteAction::Open(path) => {
                self.screen = Screen::Workspace;
                self.activity = Activity::Explorer;
                self.sidebar.open = true;
                self.open_editor_file(path);
            }
            PaletteAction::NewFile => {
                self.screen = Screen::Workspace;
                self.activity = Activity::Explorer;
                self.sidebar.open = true;
                self.sidebar.begin_new_file();
            }
            PaletteAction::NewUntitled => self.new_untitled(),
            PaletteAction::NewFolder => {
                self.screen = Screen::Workspace;
                self.activity = Activity::Explorer;
                self.sidebar.open = true;
                self.sidebar.begin_new_folder();
            }
            PaletteAction::ToggleTerminal => {
                self.screen = Screen::Workspace;
                self.terminal.toggle();
            }
            PaletteAction::RunFile => self.run_active_file(ctx),
            PaletteAction::RunBench => self.run_bench(ctx),
            PaletteAction::RunPlugin(index) => self.run_plugin(index, ctx),
            PaletteAction::Canvas => {
                self.activity = Activity::Canvas;
                self.sidebar.open = false;
            }
            PaletteAction::Statistics => {
                self.telemetry.enter_stats();
                self.activity = Activity::Statistics;
                self.sidebar.open = false;
            }
            PaletteAction::ModeClassic => self.apply_mode(AppMode::Classic),
            PaletteAction::ModeFull => self.apply_mode(AppMode::Full),
        }
        ctx.request_repaint();
    }

    /// Draws the floating command and file palette.
    fn palette_ui(&mut self, ctx: &egui::Context) {
        if !self.palette.open {
            return;
        }

        let entries = self.filtered_palette();
        if entries.is_empty() {
            self.palette.selected = 0;
        } else if self.palette.selected >= entries.len() {
            self.palette.selected = entries.len() - 1;
        }

        let mut close = false;
        let mut chosen: Option<PaletteAction> = None;

        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            close = true;
        }
        if !entries.is_empty() {
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown))
            {
                self.palette.selected = (self.palette.selected + 1) % entries.len();
            }
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)) {
                self.palette.selected =
                    (self.palette.selected + entries.len() - 1) % entries.len();
            }
        }
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
            if let Some(entry) = entries.get(self.palette.selected) {
                chosen = Some(entry.action.clone());
            }
        }

        let screen = ctx.screen_rect();
        let width = 560.0_f32.min((screen.width() - 80.0).max(320.0));
        let height = 392.0_f32.min((screen.height() - 160.0).max(220.0));
        let pos = Pos2::new(screen.center().x - width * 0.5, screen.top() + 88.0);

        egui::Area::new(Id::new("nodcode_palette_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let response = ui.allocate_rect(screen, Sense::click());
                ui.painter()
                    .rect_filled(screen, 0.0, Color32::from_black_alpha(130));
                if response.clicked() {
                    close = true;
                }
            });

        egui::Area::new(Id::new("nodcode_command_palette"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                let frame = egui::Frame::new()
                    .fill(palette::card())
                    .stroke(Stroke::new(1.0_f32, palette::border()))
                    .corner_radius(CornerRadius::same(palette::RADIUS_POPUP))
                    .inner_margin(egui::Margin::same(10));
                frame.show(ui, |ui| {
                    ui.set_min_width(width - 20.0);
                    ui.set_min_height(height - 20.0);

                    let input_id = Id::new("nodcode_palette_input");
                    if std::mem::take(&mut self.palette.focus) {
                        ui.memory_mut(|memory| memory.request_focus(input_id));
                    }
                    ui.horizontal(|ui| {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                        icons::paint(
                            ui.painter(),
                            icon_rect.center(),
                            11.0,
                            palette::text_muted(),
                            Icon::Search,
                        );
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut self.palette.query)
                                .id(input_id)
                                .hint_text("Search files or commands")
                                .frame(false)
                                .desired_width(f32::INFINITY)
                                .font(FontId::proportional(13.0))
                                .text_color(palette::text()),
                        );
                        if response.changed() {
                            self.palette.selected = 0;
                        }
                    });
                    ui.add_space(4.0);
                    let line_y = ui.cursor().top();
                    ui.painter().hline(
                        ui.available_rect_before_wrap().x_range(),
                        line_y,
                        Stroke::new(1.0_f32, palette::border()),
                    );
                    ui.add_space(5.0);

                    let rows_height = (height - 76.0).max(60.0);
                    egui::ScrollArea::vertical()
                        .id_salt("nodcode_palette_rows")
                        .auto_shrink([false, false])
                        .max_height(rows_height)
                        .show(ui, |ui| {
                            if entries.is_empty() {
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new("No matches")
                                        .size(11.0)
                                        .italics()
                                        .color(palette::text_dim()),
                                );
                            }
                            for (index, entry) in entries.iter().enumerate() {
                                let (rect, response) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 26.0),
                                    Sense::click(),
                                );
                                let selected = index == self.palette.selected;
                                if selected {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(5),
                                        palette::accent_deep().linear_multiply(0.55),
                                    );
                                } else if response.hovered() {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(5),
                                        palette::tile(),
                                    );
                                }
                                ui.painter().text(
                                    Pos2::new(rect.left() + 8.0, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    &entry.label,
                                    FontId::proportional(11.5),
                                    if selected || response.hovered() {
                                        palette::text()
                                    } else {
                                        palette::text_muted()
                                    },
                                );
                                ui.painter().text(
                                    Pos2::new(rect.right() - 8.0, rect.center().y),
                                    Align2::RIGHT_CENTER,
                                    &entry.hint,
                                    FontId::proportional(9.5),
                                    if selected {
                                        palette::accent()
                                    } else {
                                        palette::text_dim()
                                    },
                                );
                                if response.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    self.palette.selected = index;
                                }
                                if response.clicked() {
                                    chosen = Some(entry.action.clone());
                                }
                            }
                        });
                });
            });

        if let Some(action) = chosen {
            self.palette.open = false;
            self.palette.query.clear();
            self.palette.selected = 0;
            self.handle_palette_action(action, ctx);
            return;
        }
        if close {
            self.palette.open = false;
            self.palette.query.clear();
            self.palette.selected = 0;
            ctx.request_repaint();
        }
    }

    /// Draws the project-wide search modal and routes selected matches.
    fn search_ui(&mut self, ctx: &egui::Context) {
        if !self.search.open {
            return;
        }

        let screen = ctx.screen_rect();
        let width = 780.0_f32.min((screen.width() - 80.0).max(360.0));
        let height = 470.0_f32.min((screen.height() - 150.0).max(260.0));
        let pos = Pos2::new(screen.center().x - width * 0.5, screen.top() + 78.0);

        let mut close = false;
        let mut start = false;
        let mut chosen: Option<SearchHit> = None;

        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            close = true;
        }
        if !self.search.hits.is_empty() {
            if ctx.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
            }) {
                self.search.selected = (self.search.selected + 1) % self.search.hits.len();
            }
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp))
            {
                self.search.selected = (self.search.selected + self.search.hits.len() - 1)
                    % self.search.hits.len();
            }
            if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)) {
                chosen = self.search.hits.get(self.search.selected).cloned();
            }
        }

        egui::Area::new(Id::new("nodcode_search_backdrop"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let response = ui.allocate_rect(screen, Sense::click());
                ui.painter()
                    .rect_filled(screen, 0.0, Color32::from_black_alpha(130));
                if response.clicked() {
                    close = true;
                }
            });

        egui::Area::new(Id::new("nodcode_project_search"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                let frame = egui::Frame::new()
                    .fill(palette::card())
                    .stroke(Stroke::new(1.0_f32, palette::border()))
                    .corner_radius(CornerRadius::same(palette::RADIUS_POPUP))
                    .inner_margin(egui::Margin::same(10));
                frame.show(ui, |ui| {
                    ui.set_min_width(width - 20.0);
                    ui.set_min_height(height - 20.0);

                    let input_id = Id::new("nodcode_project_search_input");
                    if std::mem::take(&mut self.search.focus) {
                        ui.memory_mut(|memory| memory.request_focus(input_id));
                    }
                    ui.horizontal(|ui| {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                        icons::paint(
                            ui.painter(),
                            icon_rect.center(),
                            11.0,
                            palette::text_muted(),
                            Icon::Search,
                        );
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut self.search.query)
                                .id(input_id)
                                .hint_text("Search across the project (Ctrl+Shift+F)")
                                .frame(false)
                                .desired_width(f32::INFINITY)
                                .font(FontId::proportional(13.0))
                                .text_color(palette::text()),
                        );
                        if response.changed() {
                            self.search.selected = 0;
                            start = true;
                        }
                    });
                    ui.add_space(4.0);
                    let line_y = ui.cursor().top();
                    ui.painter().hline(
                        ui.available_rect_before_wrap().x_range(),
                        line_y,
                        Stroke::new(1.0_f32, palette::border()),
                    );
                    ui.add_space(5.0);

                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} matches",
                                fmt_num(self.search.hits.len() as u64)
                            ))
                            .size(10.0)
                            .color(palette::text_muted()),
                        );
                        if self.search.capped {
                            ui.label(
                                RichText::new(format!("first {}", fmt_num(SEARCH_LIMIT as u64)))
                                    .size(9.5)
                                    .color(palette::text_dim()),
                            );
                        }
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if self.search.running {
                                    ui.label(
                                        RichText::new("Searching")
                                            .size(9.5)
                                            .color(palette::accent()),
                                    );
                                } else {
                                    ui.label(
                                        RichText::new("Esc to close")
                                            .size(9.5)
                                            .color(palette::text_dim()),
                                    );
                                }
                            },
                        );
                    });
                    ui.add_space(2.0);

                    let rows_height = (height - 108.0).max(80.0);
                    egui::ScrollArea::vertical()
                        .id_salt("nodcode_project_search_rows")
                        .auto_shrink([false, false])
                        .max_height(rows_height)
                        .show(ui, |ui| {
                            if self.search.hits.is_empty() {
                                ui.add_space(6.0);
                                let message = if self.search.running {
                                    "Searching the project..."
                                } else if self.search.query.trim().is_empty() {
                                    "Type to search every file outside .git and target"
                                } else {
                                    "No matches"
                                };
                                ui.label(
                                    RichText::new(message)
                                        .size(11.0)
                                        .italics()
                                        .color(palette::text_dim()),
                                );
                            }
                            for (index, hit) in self.search.hits.iter().enumerate() {
                                let (rect, response) = ui.allocate_exact_size(
                                    Vec2::new(ui.available_width(), 30.0),
                                    Sense::click(),
                                );
                                let selected = index == self.search.selected;
                                if selected {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(6),
                                        palette::accent_deep().linear_multiply(0.55),
                                    );
                                } else if response.hovered() {
                                    ui.painter().rect_filled(
                                        rect,
                                        CornerRadius::same(6),
                                        palette::tile(),
                                    );
                                }
                                let pill_width = 190.0_f32.min(rect.width() * 0.38).max(90.0);
                                let pill = Rect::from_min_size(
                                    Pos2::new(rect.left() + 8.0, rect.center().y - 9.0),
                                    Vec2::new(pill_width, 18.0),
                                );
                                ui.painter().rect_filled(
                                    pill,
                                    CornerRadius::same(255),
                                    palette::accent_deep(),
                                );
                                ui.painter().text(
                                    pill.center(),
                                    Align2::CENTER_CENTER,
                                    clip_text(&hit.rel, 26),
                                    FontId::proportional(9.0),
                                    palette::text(),
                                );
                                let line_x = pill.right() + 8.0;
                                ui.painter().text(
                                    Pos2::new(line_x, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    format!("{}", fmt_num(hit.line as u64)),
                                    FontId::monospace(9.0),
                                    palette::accent(),
                                );
                                ui.painter().text(
                                    Pos2::new(line_x + 38.0, rect.center().y),
                                    Align2::LEFT_CENTER,
                                    clip_text(&hit.text, 92),
                                    FontId::monospace(10.0),
                                    if selected || response.hovered() {
                                        palette::text()
                                    } else {
                                        palette::text_muted()
                                    },
                                );
                                if response.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                    self.search.selected = index;
                                }
                                if response.clicked() {
                                    chosen = Some(hit.clone());
                                }
                            }
                        });
                });
            });

        if let Some(hit) = chosen {
            self.search.open = false;
            self.search.receiver = None;
            self.search.running = false;
            self.screen = Screen::Workspace;
            self.activity = Activity::Explorer;
            self.sidebar.open = true;
            self.open_editor_file(hit.path);
            self.editor.goto_line(hit.line);
            ctx.request_repaint();
            return;
        }
        if close {
            self.search.open = false;
            self.search.receiver = None;
            self.search.running = false;
            self.search.query.clear();
            self.search.hits.clear();
            self.search.selected = 0;
            ctx.request_repaint();
            return;
        }
        if start {
            let root = self.root.clone();
            let query = self.search.query.clone();
            let files: Vec<PathBuf> = self
                .scan_result
                .files
                .iter()
                .map(|file| file.path.clone())
                .collect();
            self.search.start(&root, files, &query);
            ctx.request_repaint();
        }
    }

    /// Opens a file in the editor, surfacing load errors in the console.
    fn open_editor_file(&mut self, path: PathBuf) {
        if let Err(error) = self.editor.open(&path) {
            self.console.push(Level::Error, error);
            self.console.open = true;
        }
    }

    /// Opens the in-memory untitled scratchpad immediately, with no prompt.
    fn new_untitled(&mut self) {
        self.screen = Screen::Workspace;
        if self.settings.mode == AppMode::Full {
            self.activity = Activity::Explorer;
            self.sidebar.open = true;
        }
        self.editor.open_untitled();
    }

    /// Applies one experience mode and persists the choice.
    fn apply_mode(&mut self, mode: AppMode) {
        self.settings.switch_mode(mode, &self.root);
        match mode {
            AppMode::Classic => {
                self.editor.set_classic(true);
                self.editor.set_split_mode(SplitMode::Single);
                self.split_ratio = 0.52;
                self.sidebar.open = false;
                self.nod_bar.reset();
                self.screen = Screen::Workspace;
                if !self.editor.is_open() {
                    self.editor.open_untitled();
                }
            }
            AppMode::Full => {
                self.editor.set_classic(false);
                self.screen = Screen::Workspace;
                self.activity = Activity::Explorer;
                self.sidebar.open = true;
            }
        }
    }

    /// Ultra-clean Classic Mode: full-bleed editor plus the pull-up terminal.
    fn classic_screen(&mut self, ctx: &egui::Context) {
        self.editor.set_classic(true);

        let mut terminal_click: Option<TerminalClick> = None;
        if self.terminal.is_visible() {
            let frame = egui::Frame::new()
                .fill(terminal::surface())
                .inner_margin(egui::Margin::same(0));
            egui::TopBottomPanel::bottom("nodcode_classic_terminal")
                .exact_height(self.terminal.height().max(1.0))
                .resizable(false)
                .frame(frame)
                .show(ctx, |ui| {
                    terminal_click = self.terminal.ui(ui, &self.root);
                });
        }
        if let Some(click) = terminal_click {
            let path = self.resolve_terminal_path(&click.file);
            if path.is_file() {
                self.open_editor_file(path);
                self.editor.goto_line(click.line);
            }
        }
        if self.terminal.take_bench_request() {
            self.run_bench(ctx);
        }

        let frame = egui::Frame::new()
            .fill(Color32::from_rgb(0x18, 0x1A, 0x1F))
            .inner_margin(egui::Margin::same(0));
        let mut action = code_editor::EditorAction::default();
        let mut start_untitled = false;
        let mut switch_full = false;
        egui::CentralPanel::default()
            .frame(frame)
            .show(ctx, |ui| {
                if self.editor.is_open() {
                    action = self.editor.show(ui, ctx);
                } else {
                    let empty = classic_empty_state(
                        ui,
                        &self.root_name(),
                        self.scan_result.files.len() as u64,
                    );
                    start_untitled = empty.0;
                    switch_full = empty.1;
                }
            });

        if action.close {
            self.editor.close();
        }
        if action.run {
            self.run_active_file(ctx);
        }
        if action.terminal {
            self.terminal.toggle();
        }
        if action.toggle_mode {
            switch_full = true;
        }
        if let Some(saved) = self.editor.take_saved() {
            self.telemetry
                .record_save(&saved.path, &saved.previous, &saved.current);
            self.xray.invalidate(&saved.path);
        }
        if start_untitled {
            self.new_untitled();
        }
        if switch_full {
            self.apply_mode(AppMode::Full);
            ctx.request_repaint();
        }
    }

    /// Sleek borderless first-run selector between Classic and NodCode Full.
    fn onboarding_screen(&mut self, ctx: &egui::Context) {
        let dt = animations::dt(ctx);
        let mut chosen: Option<AppMode> = None;
        let frame = egui::Frame::new()
            .fill(Color32::from_rgb(0x0B, 0x0A, 0x10))
            .inner_margin(egui::Margin::same(0));
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            let area = ui.max_rect();
            let painter = ui.painter();
            painter.rect_filled(area, 0.0, Color32::from_rgb(0x0B, 0x0A, 0x10));

            let card_w = 316.0_f32.min((area.width() - 96.0) * 0.5).max(200.0);
            let card_h = 348.0_f32.min(area.height() - 200.0).max(250.0);
            let gap = 20.0;
            let total = card_w * 2.0 + gap;
            let left = area.center().x - total * 0.5;
            let top = (area.center().y - card_h * 0.42).max(area.top() + 132.0);

            painter.text(
                Pos2::new(area.center().x, top - 74.0),
                Align2::CENTER_CENTER,
                "NodCode",
                FontId::proportional(26.0),
                palette::text(),
            );
            painter.text(
                Pos2::new(area.center().x, top - 44.0),
                Align2::CENTER_CENTER,
                "Choose your experience",
                FontId::proportional(12.0),
                palette::text_muted(),
            );

            for (index, mode) in [AppMode::Classic, AppMode::Full].iter().enumerate() {
                let rect = Rect::from_min_size(
                    Pos2::new(left + index as f32 * (card_w + gap), top),
                    Vec2::new(card_w, card_h),
                );
                let response = ui.interact(
                    rect,
                    Id::new(("nodcode_onboarding_card", index)),
                    Sense::click(),
                );
                self.onboarding_glow[index]
                    .set(if response.hovered() { 1.0 } else { 0.0 });
                let moving = self.onboarding_glow[index].update(dt);
                animations::repaint_while(ctx, moving);
                let glow = self.onboarding_glow[index].value().clamp(0.0, 1.0);
                let card = rect.translate(Vec2::new(0.0, -glow * 4.0));

                painter.rect_filled(
                    card.translate(Vec2::new(0.0, 10.0)),
                    CornerRadius::same(20),
                    Color32::from_black_alpha((40.0 + 70.0 * glow) as u8),
                );
                let fill = match mode {
                    AppMode::Classic => Color32::from_rgb(0x18, 0x1A, 0x1F),
                    AppMode::Full => palette::card(),
                };
                painter.rect_filled(card, CornerRadius::same(20), fill);
                painter.rect_stroke(
                    card,
                    CornerRadius::same(20),
                    Stroke::new(
                        1.0_f32 + glow * 0.6,
                        if glow > 0.02 {
                            palette::accent()
                        } else {
                            palette::border()
                        },
                    ),
                    egui::StrokeKind::Inside,
                );
                painter.circle_filled(
                    Pos2::new(card.left() + 24.0, card.top() + 30.0),
                    4.5,
                    palette::accent(),
                );
                painter.text(
                    Pos2::new(card.left() + 38.0, card.top() + 30.0),
                    Align2::LEFT_CENTER,
                    mode.label(),
                    FontId::proportional(16.0),
                    palette::text(),
                );
                painter.text(
                    Pos2::new(card.left() + 24.0, card.top() + 58.0),
                    Align2::LEFT_CENTER,
                    mode.tagline(),
                    FontId::proportional(10.5),
                    palette::text_muted(),
                );

                let mut y = card.top() + 98.0;
                for line in mode.highlights() {
                    painter.circle_filled(
                        Pos2::new(card.left() + 28.0, y),
                        2.0,
                        palette::accent(),
                    );
                    painter.text(
                        Pos2::new(card.left() + 38.0, y),
                        Align2::LEFT_CENTER,
                        *line,
                        FontId::proportional(10.5),
                        palette::text_muted(),
                    );
                    y += 24.0;
                }

                let action_rect = Rect::from_min_size(
                    Pos2::new(card.left() + 24.0, card.bottom() - 52.0),
                    Vec2::new(card.width() - 48.0, 32.0),
                );
                painter.rect_filled(
                    action_rect,
                    CornerRadius::same(255),
                    palette::accent_deep().linear_multiply(0.55 + 0.45 * glow),
                );
                painter.text(
                    action_rect.center(),
                    Align2::CENTER_CENTER,
                    if *mode == AppMode::Classic {
                        "Start in Classic"
                    } else {
                        "Start in NodCode Full"
                    },
                    FontId::proportional(11.0),
                    palette::accent(),
                );
                if response.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if response.clicked() {
                    chosen = Some(*mode);
                }
            }
        });

        if let Some(mode) = chosen {
            self.settings.complete_onboarding(mode, &self.root);
            self.apply_mode(mode);
            self.screen = Screen::Workspace;
            ctx.request_repaint();
        }
    }

    /// Name of the current root folder.
    fn root_name(&self) -> String {
        self.root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.root.display().to_string())
    }

    /// Reacts to a split-view mode chosen in the editor tab-strip toggle.
    fn enter_split_mode(&mut self, ctx: &egui::Context) {
        match self.editor.split_mode() {
            SplitMode::Preview => {
                self.canvas_selection = None;
                self.preview_frame_error = None;
                self.preview_texture_url.clear();
                if !self.runner.running() {
                    if let Some(main) = self.find_main_html() {
                        self.run_preview(main);
                    }
                }
                self.request_preview_frame(ctx);
            }
            SplitMode::Canvas => {
                // Seed the last selection so entering the mode never opens a
                // stale tile from a previous session.
                self.canvas_selection = self.canvas.selected_file().map(str::to_owned);
            }
            SplitMode::Xray => {}
            SplitMode::Single => {}
        }
    }

    /// Asks a worker thread for a rendered frame of the running preview URL.
    fn request_preview_frame(&mut self, ctx: &egui::Context) {
        if self.preview_capture.is_some() {
            return;
        }
        let Some(url) = self.runner.url().map(str::to_owned) else {
            return;
        };
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let frame = capture_preview_frame(&url);
            let _ = sender.send((url, frame));
        });
        self.preview_capture = Some(receiver);
        ctx.request_repaint();
    }

    /// Folds a finished capture into the cached preview texture.
    fn poll_preview_frame(&mut self, ctx: &egui::Context) -> bool {
        let received = self
            .preview_capture
            .as_ref()
            .map(|receiver| receiver.try_recv());
        match received {
            Some(Ok((url, Ok(bytes)))) => {
                self.preview_capture = None;
                match image::load_from_memory_with_format(&bytes, image::ImageFormat::Png) {
                    Ok(frame) => {
                        let rgba = frame.to_rgba8();
                        let size = [rgba.width() as usize, rgba.height() as usize];
                        let pixels =
                            egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                        self.preview_texture = Some(ctx.load_texture(
                            "nodcode_preview_frame",
                            pixels,
                            egui::TextureOptions::LINEAR,
                        ));
                        self.preview_texture_url = url;
                        self.preview_frame_error = None;
                        self.preview_frame_at = Instant::now();
                    }
                    Err(error) => {
                        self.preview_frame_error =
                            Some(format!("Could not decode the preview frame: {error}"));
                    }
                }
                true
            }
            Some(Ok((_url, Err(message)))) => {
                self.preview_capture = None;
                self.preview_frame_error = Some(message);
                true
            }
            Some(Err(TryRecvError::Disconnected)) => {
                self.preview_capture = None;
                true
            }
            Some(Err(TryRecvError::Empty)) | None => false,
        }
    }

    /// Rebuilds the embedded preview so it serves the freshly saved bundle.
    fn reload_split_preview(&mut self) {
        let main = self
            .runner
            .main_path()
            .map(Path::to_path_buf)
            .or_else(|| self.find_main_html());
        if let Some(main) = main {
            self.run_preview(main);
        }
    }

    /// Draws the editor on the left and the chosen pane on the right, joined by
    /// a draggable tonal splitter with no hard borders.
    fn split_workspace(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
    ) -> code_editor::EditorAction {
        let area = ui.available_rect_before_wrap();
        let mode = self.editor.split_mode();
        if !mode.is_split() || area.width() < 420.0 || area.height() < 160.0 {
            return self.editor.show(ui, ctx);
        }

        let gap = 6.0_f32;
        let usable = (area.width() - gap).max(1.0);
        let left_width = (usable * self.split_ratio.clamp(0.25, 0.75))
            .clamp(160.0, (usable - 160.0).max(160.0));
        let left_rect = Rect::from_min_size(area.min, Vec2::new(left_width, area.height()));
        let handle_rect = Rect::from_min_size(
            Pos2::new(left_rect.right(), area.top()),
            Vec2::new(gap, area.height()),
        );
        let right_rect = Rect::from_min_max(Pos2::new(handle_rect.right(), area.top()), area.max);
        let xray_path = self.editor.path.clone();
        let xray_line = self.editor.current_line();

        let mut action = code_editor::EditorAction::default();
        ui.scope_builder(egui::UiBuilder::new().max_rect(left_rect), |ui| {
            action = self.editor.show(ui, ctx);
        });

        // --- Draggable tonal splitter --------------------------------------
        let dt = animations::dt(ctx);
        let response = ui.interact(
            handle_rect,
            Id::new("nodcode_split_handle"),
            Sense::click_and_drag(),
        );
        let active = response.hovered() || response.dragged();
        self.split_glow.set(if active { 1.0 } else { 0.0 });
        let glow_moving = self.split_glow.update(dt);
        if active {
            ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if response.dragged() {
            if let Some(pointer) = response.interact_pointer_pos() {
                self.split_ratio = ((pointer.x - area.left()) / usable).clamp(0.25, 0.75);
            }
        }

        let glow = self.split_glow.value();
        let reveal = self.split_reveal.value();
        let painter = ui.painter();
        if glow > 0.01 {
            painter.rect_filled(
                handle_rect.shrink2(Vec2::new(0.0, 3.0)),
                CornerRadius::same(3),
                palette::accent_alpha((30.0 * glow) as u8),
            );
        }
        let core = Rect::from_center_size(
            handle_rect.center(),
            Vec2::new(1.0 + glow * 1.6, handle_rect.height()),
        );
        painter.rect_filled(
            core,
            CornerRadius::same(1),
            palette::accent_alpha((26.0 + 30.0 * reveal + 150.0 * glow) as u8),
        );
        animations::repaint_while(ctx, glow_moving);

        // --- Right-hand pane ------------------------------------------------
        let mut preview_outcome: Option<EmbeddedPreviewOutcome> = None;
        let mut canvas_outcome: Option<CanvasOutcome> = None;
        let mut canvas_open: Option<PathBuf> = None;
        ui.scope_builder(egui::UiBuilder::new().max_rect(right_rect), |ui| {
            ui.painter().rect_filled(right_rect, 0.0, palette::editor());
            match mode {
                SplitMode::Preview => {
                    preview_outcome = Some(embedded_preview(
                        ui,
                        &mut self.runner,
                        &self.console,
                        self.preview_texture.as_ref(),
                        &self.preview_texture_url,
                        self.preview_frame_error.as_deref(),
                        self.preview_capture.is_some(),
                    ));
                }
                SplitMode::Canvas => {
                    let outcome = self.canvas.show(ui, &self.scan_result.files, ctx);
                    let selected = self.canvas.selected_file().map(str::to_owned);
                    if selected != self.canvas_selection {
                        self.canvas_selection = selected.clone();
                        if let Some(rel) = selected {
                            canvas_open = self
                                .scan_result
                                .files
                                .iter()
                                .find(|file| file.rel == rel)
                                .map(|file| file.path.clone());
                        }
                    }
                    if let Some(path) = outcome.open.clone() {
                        canvas_open = Some(path);
                    }
                    canvas_outcome = Some(outcome);
                }
                SplitMode::Xray => {
                    self.xray.show(ui, xray_path.as_deref(), xray_line);
                }
                SplitMode::Single => {}
            }
        });

        if let Some(pane) = preview_outcome {
            if pane.run {
                self.run_from_editor();
                self.preview_frame_error = None;
                self.preview_texture_url.clear();
                self.request_preview_frame(ctx);
            }
            if pane.reload {
                self.reload_split_preview();
                self.preview_frame_error = None;
                self.preview_texture_url.clear();
                self.request_preview_frame(ctx);
            }
            if pane.stop {
                self.stop_preview();
                self.preview_texture = None;
                self.preview_texture_url.clear();
                self.preview_frame_error = None;
            }
            if pane.open_browser {
                let port = self
                    .runner
                    .url()
                    .and_then(url_port)
                    .or_else(|| parse_port(&self.runner.port_input));
                if let Some(port) = port {
                    if let Err(error) = open_in_system_browser(port) {
                        self.console.push(Level::Error, error);
                        self.console.open = true;
                    }
                }
            }
        }
        if let Some(outcome) = canvas_outcome {
            if let Some(rel) = outcome.create_file {
                self.create_entry(CreateRequest {
                    rel,
                    folder: false,
                    starter: outcome.create_starter,
                });
            }
            if let Some((old, new)) = outcome.rename_file {
                self.rename_file(old, new);
            }
        }
        if let Some(path) = canvas_open {
            self.open_editor_file(path);
        }
        if let Some((path, line)) = action.definition.clone() {
            self.open_editor_file(path);
            self.editor.goto_line(line);
            ctx.request_repaint();
        }

        action
    }

    /// Draws the hub screen.
    fn hub_screen(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::new()
            .fill(palette::background())
            .inner_margin(egui::Margin::same(20));
        let mut action = HubAction::default();
        egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
            action = hub_view::show(
                ui,
                &mut self.hub,
                &self.root,
                &self.scan_result,
                &self.settings,
                self.scanning,
            );
        });
        self.handle_hub_action(action);
    }

    /// Draws the editor-first workspace with the NodCode activity bar.
    fn workspace_screen(&mut self, ctx: &egui::Context) {
        let mode_before = self.settings.mode;
        let mut go_home = false;
        let mut open_settings = false;
        let mut clicked_activity = None;
        let mut toggle_terminal = false;
        let mut mode_toggle = false;

        let title_frame = egui::Frame::new()
            .fill(palette::tab_bar())
            .stroke(egui::Stroke::new(1.0_f32, palette::border()))
            .inner_margin(egui::Margin::symmetric(8, 4));
        egui::TopBottomPanel::top("nodcode_title_bar")
            .exact_height(palette::TITLE_BAR_HEIGHT)
            .frame(title_frame)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    if icon_button(ui, Icon::ChevronLeft, 24.0, false)
                        .on_hover_text("Back to hub")
                        .clicked()
                    {
                        go_home = true;
                    }
                    ui.add_space(2.0);
                    let mark = egui::RichText::new("N")
                        .size(13.0)
                        .strong()
                        .color(palette::text());
                    ui.label(mark);
                    ui.label(
                        egui::RichText::new("NodCode")
                            .size(12.0)
                            .color(palette::text_muted()),
                    );
                    ui.label(
                        egui::RichText::new("|")
                            .size(11.0)
                            .color(palette::border()),
                    );
                    ui.label(
                        egui::RichText::new(self.root_name())
                            .color(palette::text())
                            .size(12.0),
                    );
                    if self.scanning {
                        ui.label(
                            egui::RichText::new(format!(
                                "Scanning {}",
                                fmt_num(self.found_so_far)
                            ))
                            .color(palette::text_dim())
                            .size(10.5),
                        );
                    }
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if icon_button(ui, Icon::Gear, 24.0, false)
                                .on_hover_text("Settings")
                                .clicked()
                            {
                                open_settings = true;
                            }
                            if self.editor.is_open() && self.editor.language.is_web() {
                                ui.label(
                                    egui::RichText::new("WEB")
                                        .size(9.0)
                                        .strong()
                                        .color(palette::accent()),
                                );
                            }
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} files",
                                    fmt_num(self.scan_result.files.len() as u64)
                                ))
                                .size(10.5)
                                .color(palette::text_dim()),
                            );
                        },
                    );
                });
            });

        if !(self.activity == Activity::Explorer && self.editor.is_open()) {
            let status_frame = egui::Frame::new()
                .fill(palette::status_bar())
                .stroke(egui::Stroke::new(1.0_f32, palette::border()))
                .inner_margin(egui::Margin::symmetric(10, 2));
            egui::TopBottomPanel::bottom("nodcode_status_bar")
                .exact_height(22.0)
                .frame(status_frame)
                .show(ctx, |ui| {
                    ui.horizontal_centered(|ui| {
                        ui.label(
                            egui::RichText::new("NodCode")
                                .size(10.0)
                                .strong()
                                .color(palette::accent()),
                        );
                        ui.label(
                            egui::RichText::new("|")
                                .size(10.0)
                                .color(palette::text_muted()),
                        );
                        ui.label(
                            egui::RichText::new(self.activity.title())
                                .size(10.0)
                                .color(palette::text()),
                        );
                        ui.label(
                            egui::RichText::new("|")
                                .size(10.0)
                                .color(palette::text_muted()),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "{} files",
                                fmt_num(self.scan_result.files.len() as u64)
                            ))
                            .size(10.0)
                            .color(palette::text_muted()),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                ui.label(
                                    egui::RichText::new("UTF-8")
                                        .size(10.0)
                                        .color(palette::text_muted()),
                                );
                                if icon_button(
                                    ui,
                                    Icon::Terminal,
                                    16.0,
                                    self.terminal.is_open(),
                                )
                                .on_hover_text("Toggle terminal (Ctrl+`)")
                                .clicked()
                                {
                                    toggle_terminal = true;
                                }
                                if runner_pill(ui, "Full", false)
                                    .on_hover_text("Switch to Classic Mode")
                                    .clicked()
                                {
                                    mode_toggle = true;
                                }
                            },
                        );
                    });
                });
        }

        let rail_frame = egui::Frame::new()
            .fill(palette::activity_bar())
            .stroke(egui::Stroke::new(1.0_f32, palette::border()))
            .inner_margin(egui::Margin::symmetric(0, 8));
        egui::SidePanel::left("nodcode_activity_bar")
            .resizable(false)
            .exact_width(palette::ACTIVITY_WIDTH)
            .frame(rail_frame)
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    for activity in Activity::TOP {
                        let glow = self.activity_glow[activity.index()].value();
                        let response = activity_button(ui, activity, glow);
                        if response.clicked() {
                            clicked_activity = Some(activity);
                        }
                    }
                });
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    for activity in Activity::BOTTOM {
                        let glow = self.activity_glow[activity.index()].value();
                        let response = activity_button(ui, activity, glow);
                        if response.clicked() {
                            clicked_activity = Some(activity);
                        }
                    }
                    let glow = self.terminal_glow.value();
                    if sidebar_tree::rail_button(ui, Icon::Terminal, "Terminal", glow).clicked() {
                        toggle_terminal = true;
                    }
                });
            });

        if let Some(activity) = clicked_activity {
            if activity == Activity::Statistics && self.activity != Activity::Statistics {
                self.telemetry.enter_stats();
            }
            self.activity = activity;
            if activity == Activity::Explorer {
                self.sidebar.open = true;
            }
            ctx.request_repaint();
        }

        let mut sidebar_action = SidebarAction::default();
        if self.activity == Activity::Explorer && self.sidebar.open {
            sidebar_action = self.sidebar.show(ctx, &self.root, &self.scan_result);
        }

        if toggle_terminal {
            self.terminal.toggle();
            ctx.request_repaint();
        }

        let mut terminal_click: Option<TerminalClick> = None;
        if self.terminal.is_visible() {
            let frame = egui::Frame::new()
                .fill(terminal::surface())
                .inner_margin(egui::Margin::same(0));
            egui::TopBottomPanel::bottom("nodcode_terminal_drawer")
                .exact_height(self.terminal.height().max(1.0))
                .resizable(false)
                .frame(frame)
                .show(ctx, |ui| {
                    terminal_click = self.terminal.ui(ui, &self.root);
                });
        }
        if let Some(click) = terminal_click {
            let path = self.resolve_terminal_path(&click.file);
            if path.is_file() {
                self.activity = Activity::Explorer;
                self.open_editor_file(path);
                self.editor.goto_line(click.line);
            }
        }
        if self.terminal.take_bench_request() {
            self.run_bench(ctx);
        }

        let mut opened: Option<PathBuf> = None;
        let mut run_active = false;
        let mut bench_active = false;
        let mut new_file_clicked = false;
        let mut new_folder_clicked = false;
        let mut open_canvas_clicked = false;
        let mut run_clicked = false;
        let mut stop_clicked = false;
        let mut port_opened = false;
        let mut settings_changed = false;
        let mut close_settings = false;
        let mut plugin_run: Option<usize> = None;
        let mut canvas_outcome = CanvasOutcome::default();
        let root_name = self.root_name();

        let main_frame = egui::Frame::new()
            .fill(palette::editor())
            .inner_margin(egui::Margin::same(0));
        egui::CentralPanel::default()
            .frame(main_frame)
            .show(ctx, |ui| match self.activity {
                Activity::Explorer => {
                    if self.editor.is_open() {
                        let previous_mode = self.editor.split_mode();
                        let action = if previous_mode.is_split() {
                            self.split_workspace(ui, ctx)
                        } else {
                            self.editor.show(ui, ctx)
                        };
                        if self.editor.split_mode() != previous_mode {
                            self.enter_split_mode(ctx);
                            ctx.request_repaint();
                        }
                        if action.close {
                            self.editor.close();
                        }
                        if action.run {
                            run_active = true;
                        }
                        if action.bench {
                            bench_active = true;
                        }
                        if action.terminal {
                            toggle_terminal = true;
                        }
                        if action.toggle_mode {
                            mode_toggle = true;
                        }
                        if let Some((path, line)) = action.definition {
                            self.open_editor_file(path);
                            self.editor.goto_line(line);
                            ctx.request_repaint();
                        }
                    } else {
                        let empty = code_editor::empty_watermark(
                            ui,
                            ctx,
                            &root_name,
                            self.scan_result.files.len() as u64,
                        );
                        new_file_clicked = empty.new_file;
                        new_folder_clicked = empty.new_folder;
                        open_canvas_clicked = empty.open_canvas;
                    }
                }
                Activity::Harness => {
                    self.harness.show_workspace(ui, &mut self.editor);
                }
                Activity::Canvas => {
                    canvas_outcome = self.canvas.show(ui, &self.scan_result.files, ctx);
                }
                Activity::Runner => {
                    let title = self.editor.title();
                    let outcome = runner_view(
                        ui,
                        &mut self.runner,
                        &mut self.console,
                        title,
                        self.scan_result.files.len(),
                    );
                    run_clicked |= outcome.preview_html;
                    stop_clicked |= outcome.stop;
                    port_opened |= outcome.opened;
                }
                Activity::Statistics => {
                    self.telemetry.page(ui);
                }
                Activity::Settings => {
                    let outcome = settings_view(
                        ui,
                        &mut self.settings,
                        &mut self.telemetry,
                        &mut self.harness,
                        &mut self.plugins,
                        &self.scan_result.stats,
                        &self.scan_result.languages,
                    );
                    settings_changed = outcome.changed;
                    close_settings = outcome.close;
                    plugin_run = outcome.run_plugin;
                }
            });

        if let Some(saved) = self.editor.take_saved() {
            self.telemetry
                .record_save(&saved.path, &saved.previous, &saved.current);
            self.xray.invalidate(&saved.path);
            if self.editor.split_mode() == SplitMode::Preview
                && self.runner.running()
                && is_web_asset(&saved.path)
            {
                self.reload_split_preview();
                self.preview_frame_error = None;
                self.preview_texture_url.clear();
                self.request_preview_frame(ctx);
            }
        }
        if let Some(path) = sidebar_action.open {
            opened = Some(path);
        }
        if let Some(request) = sidebar_action.create {
            self.create_entry(request);
        }
        if new_file_clicked {
            self.sidebar.open = true;
            self.activity = Activity::Explorer;
            self.sidebar.begin_new_file();
        }
        if new_folder_clicked {
            self.sidebar.open = true;
            self.activity = Activity::Explorer;
            self.sidebar.begin_new_folder();
        }
        if open_canvas_clicked {
            self.activity = Activity::Canvas;
            self.sidebar.open = false;
        }
        if let Some(path) = canvas_outcome.open {
            opened = Some(path);
            self.activity = Activity::Explorer;
        }
        if let Some(rel) = canvas_outcome.create_file {
            self.create_entry(CreateRequest {
                rel,
                folder: false,
                starter: canvas_outcome.create_starter,
            });
        }
        if let Some((old, new)) = canvas_outcome.rename_file {
            self.rename_file(old, new);
        }
        if let Some(path) = opened {
            self.open_editor_file(path);
        }
        if run_active {
            self.run_active_file(ctx);
        }
        if bench_active {
            self.run_bench(ctx);
        }
        if let Some(index) = plugin_run {
            self.run_plugin(index, ctx);
        }
        if run_clicked {
            self.run_from_editor();
        }
        if stop_clicked {
            self.stop_preview();
        }
        if port_opened {
            self.telemetry.preview_started();
        }
        if settings_changed {
            self.settings.save(&self.root);
        }
        if self.settings.mode != mode_before {
            self.apply_mode(self.settings.mode);
            ctx.request_repaint();
        }
        if mode_toggle {
            self.apply_mode(AppMode::Classic);
            ctx.request_repaint();
        }
        if close_settings {
            self.activity = Activity::Explorer;
        }
        if open_settings {
            self.activity = Activity::Settings;
        }
        if go_home {
            self.go_home();
        }
    }

    /// Paints the optional borderless debug performance overlay.
    ///
    /// The whole HUD is one foreground `Area` with no border, a translucent
    /// obsidian fill and a compact multi-column per-core grid.
    fn paint_debug_hud(&self, ctx: &egui::Context) {
        if !self.settings.debug_hud {
            return;
        }
        let monitor = self.telemetry.monitor();
        let cores = monitor.cores();
        let columns = if cores.len() > 12 {
            3
        } else if cores.len() > 4 {
            2
        } else {
            1
        };
        let rows = (cores.len().max(1) + columns - 1) / columns;
        let width = match columns {
            3 => 460.0,
            2 => 320.0,
            _ => 214.0,
        };
        let height = 108.0 + rows as f32 * 21.0;
        let screen = ctx.screen_rect();
        let pos = Pos2::new(
            screen.right() - width - 16.0,
            screen.top() + palette::TITLE_BAR_HEIGHT + 8.0,
        );

        egui::Area::new(Id::new("nodcode_debug_hud"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .movable(false)
            .interactable(false)
            .show(ctx, |ui| {
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
                let painter = ui.painter();
                painter.rect_filled(
                    rect,
                    CornerRadius::same(16),
                    Color32::from_rgba_unmultiplied(0x0B, 0x0C, 0x10, 224),
                );

                let left = rect.left() + 12.0;
                let right = rect.right() - 12.0;
                let top = rect.top() + 12.0;
                let frame_dt = ctx.input(|input| input.stable_dt).clamp(0.000_1, 1.0);

                painter.text(
                    Pos2::new(left, top + 6.0),
                    Align2::LEFT_CENTER,
                    "PERFORMANCE",
                    FontId::proportional(8.5),
                    palette::accent(),
                );
                painter.text(
                    Pos2::new(right, top + 6.0),
                    Align2::RIGHT_CENTER,
                    format!(
                        "{} FPS | {} ms",
                        fmt_num((1.0 / frame_dt).round() as u64),
                        fmt_num((frame_dt * 1000.0).round() as u64)
                    ),
                    FontId::proportional(8.0),
                    palette::text_dim(),
                );

                let ram_y = top + 28.0;
                painter.text(
                    Pos2::new(left, ram_y),
                    Align2::LEFT_CENTER,
                    "RAM",
                    FontId::proportional(8.5),
                    palette::text_dim(),
                );
                painter.text(
                    Pos2::new(left + 34.0, ram_y),
                    Align2::LEFT_CENTER,
                    fmt_bytes(monitor.rss_bytes()),
                    FontId::proportional(12.0),
                    palette::accent(),
                );
                painter.text(
                    Pos2::new(right, ram_y),
                    Align2::RIGHT_CENTER,
                    format!("peak {}", fmt_bytes(monitor.peak_bytes())),
                    FontId::proportional(8.0),
                    palette::text_muted(),
                );

                let graph = Rect::from_min_size(
                    Pos2::new(left, top + 40.0),
                    Vec2::new(right - left, 26.0),
                );
                crate::modules::nod_bar::pill_island::ram_graph(
                    painter,
                    graph,
                    monitor.ram_history(),
                    palette::accent(),
                );

                let cpu_y = top + 82.0;
                painter.text(
                    Pos2::new(left, cpu_y),
                    Align2::LEFT_CENTER,
                    format!("Process CPU | PID {}", fmt_num(monitor.pid() as u64)),
                    FontId::proportional(8.5),
                    palette::text_dim(),
                );
                painter.text(
                    Pos2::new(right, cpu_y),
                    Align2::RIGHT_CENTER,
                    format!(
                        "{} %",
                        fmt_num(monitor.cpu_pct().round().max(0.0) as u64)
                    ),
                    FontId::proportional(11.0),
                    palette::ok(),
                );

                let cell = (right - left) / columns as f32;
                for (index, core) in cores.iter().enumerate() {
                    let column = index % columns;
                    let row = index / columns;
                    let x = left + column as f32 * cell;
                    let y = top + 102.0 + row as f32 * 21.0;
                    painter.text(
                        Pos2::new(x, y),
                        Align2::LEFT_CENTER,
                        format!("Core {}", fmt_num(core.id as u64)),
                        FontId::proportional(8.0),
                        palette::text_muted(),
                    );
                    let track = Rect::from_min_size(
                        Pos2::new(x + 40.0, y - 2.0),
                        Vec2::new(24.0, 4.0),
                    );
                    painter.rect_filled(track, CornerRadius::same(2), palette::tile());
                    let load = (core.load_pct / 100.0).clamp(0.0, 1.0);
                    if load > 0.0 {
                        painter.rect_filled(
                            Rect::from_min_size(
                                track.min,
                                Vec2::new((track.width() * load).max(1.0), track.height()),
                            ),
                            CornerRadius::same(2),
                            palette::accent(),
                        );
                    }
                    painter.text(
                        Pos2::new(x + 68.0, y),
                        Align2::LEFT_CENTER,
                        format!("{} %", fmt_num(core.load_pct.round() as u64)),
                        FontId::proportional(7.5),
                        palette::text_dim(),
                    );
                    painter.text(
                        Pos2::new(x + cell - 4.0, y),
                        Align2::RIGHT_CENTER,
                        format!("{} MHz", fmt_num(core.freq_mhz.round() as u64)),
                        FontId::proportional(7.5),
                        palette::text_muted(),
                    );
                }
            });
    }

    /// Paints the short fade used when a screen replaces another.
    fn paint_screen_fade(&self, ctx: &egui::Context) {
        let value = self.screen_fade.value();
        if value >= 0.999 {
            return;
        }
        let alpha = ((1.0 - value).clamp(0.0, 1.0) * 255.0) as u8;
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("nodcode_screen_fade"),
        ));
        painter.rect_filled(
            ctx.screen_rect(),
            0.0,
            egui::Color32::from_black_alpha(alpha),
        );
    }
}

impl Default for NodCodeApp {
    fn default() -> Self {
        Self::new()
    }
}

impl eframe::App for NodCodeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let dt = animations::dt(ctx);
        // Advance the kernel sampler once per frame; it only touches /proc at
        // its own 500 ms cadence, so steady frames stay allocation free.
        self.telemetry.tick();
        // The active preset is persisted in settings; apply it live on change.
        if palette::active() != self.settings.theme {
            theme::apply(ctx, self.settings.theme);
        }
        self.handle_global_gguf_drop(ctx);
        // Android IME bridge: mirror egui keyboard focus into the native
        // soft keyboard before any text field paints this frame.
        crate::android_platform::ime_keyboard::sync(ctx);
        if self.runner.running() {
            self.telemetry.sample_frame(dt);
        }

        if self.settings.onboarding_completed
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, egui::Key::P))
        {
            if self.palette.open {
                self.palette.open = false;
                self.palette.query.clear();
                self.palette.selected = 0;
            } else {
                self.palette.open = true;
                self.palette.focus = true;
                self.palette.selected = 0;
            }
            ctx.request_repaint();
        }
        // Instant untitled scratchpad: zero prompts, straight into the buffer.
        if self.settings.onboarding_completed
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, egui::Key::N))
        {
            self.new_untitled();
            ctx.request_repaint();
        }
        // Project-wide search: Ctrl+Shift+F opens the fast multi-threaded modal.
        if self.settings.onboarding_completed
            && ctx.input_mut(|input| {
                input.consume_key(
                    egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
                    egui::Key::F,
                )
            })
        {
            if self.search.open {
                self.search.open = false;
                self.search.receiver = None;
                self.search.running = false;
            } else {
                self.search.open = true;
                self.search.focus = true;
                self.search.query.clear();
                self.search.hits.clear();
                self.search.selected = 0;
                self.search.capped = false;
            }
            ctx.request_repaint();
        }
        if ctx.input_mut(|input| {
            input.consume_key(egui::Modifiers::CTRL, egui::Key::Backtick)
                || input.consume_key(
                    egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
                    egui::Key::Backtick,
                )
        }) {
            self.terminal.toggle();
            ctx.request_repaint();
        }
        let nod_bar_key = self.settings.onboarding_completed
            && ctx.input_mut(|input| {
                input.consume_key(
                    egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
                    egui::Key::B,
                )
            });
        if nod_bar_key && self.settings.mode == AppMode::Full {
            self.nod_bar.toggle();
            ctx.request_repaint();
        }

        self.screen_fade.set(1.0);
        let mut animating = self.screen_fade.update(dt);
        for (index, glow) in self.activity_glow.iter_mut().enumerate() {
            let selected = index == self.activity.index();
            glow.set(if selected { 1.0 } else { 0.0 });
            animating |= glow.update(dt);
        }
        self.terminal_glow
            .set(if self.terminal.is_open() { 1.0 } else { 0.0 });
        animating |= self.terminal_glow.update(dt);
        animating |= self.terminal.tick(dt);

        self.split_reveal.set(
            if self.activity == Activity::Explorer
                && self.editor.is_open()
                && self.editor.split_mode().is_split()
            {
                1.0
            } else {
                0.0
            },
        );
        animating |= self.split_reveal.update(dt);

        self.poll_scan();
        self.poll_picker();
        self.search.poll(ctx);
        if self.harness.poll_completion() {
            ctx.request_repaint();
        }
        if self.terminal.poll() {
            ctx.request_repaint();
        }
        if self.bench.poll() {
            ctx.request_repaint();
        }
        if self.xray.poll() {
            ctx.request_repaint();
        }
        let active = self.runner.drain(&mut self.console);
        if active {
            ctx.request_repaint();
        }
        if self.poll_preview_frame(ctx) {
            ctx.request_repaint();
        }

        // Keep the embedded split-view pane showing the live localhost page:
        // capture a fresh frame when the URL changes and refresh it periodically.
        let preview_visible = self.activity == Activity::Explorer
            && self.editor.is_open()
            && self.editor.split_mode() == SplitMode::Preview;
        if preview_visible && self.runner.running() {
            let current_url = self.runner.url().unwrap_or_default().to_owned();
            let stale = self.preview_texture_url != current_url;
            let refresh = self.preview_texture.is_some()
                && self.preview_frame_at.elapsed() >= Duration::from_millis(2400);
            if self.preview_capture.is_none()
                && self.preview_frame_error.is_none()
                && (stale || refresh)
            {
                self.request_preview_frame(ctx);
            }
        }
        let samples = self.runner.take_profiles();
        if !samples.is_empty() {
            for sample in samples {
                self.telemetry.ingest_profile(sample);
            }
            ctx.request_repaint();
        }

        if !self.settings.onboarding_completed {
            self.onboarding_screen(ctx);
        } else {
            self.editor
                .set_classic(self.settings.mode == AppMode::Classic);
            self.editor.set_format_on_save(self.settings.format_on_save);
            match self.screen {
                Screen::Hub => self.hub_screen(ctx),
                Screen::Workspace => {
                    if self.settings.mode == AppMode::Classic {
                        self.classic_screen(ctx);
                    } else {
                        self.workspace_screen(ctx);
                    }
                }
            }
        }

        if self.screen == Screen::Workspace
            && self.settings.onboarding_completed
            && self.settings.mode == AppMode::Full
        {
            let (auto_expand, show_speed) = self.settings.nod_bar_prefs();
            self.nod_bar.set_preferences(auto_expand, show_speed);
            if self.activity != Activity::Settings {
                let harness_view = self.activity == Activity::Harness;
                self.nod_bar.show(
                    ctx,
                    &mut self.harness,
                    &mut self.editor,
                    self.telemetry.monitor(),
                    harness_view,
                );
            }
        }
        if let Some(tab) = self.nod_bar.take_settings_request() {
            self.settings.open_tab(tab);
            self.activity = Activity::Settings;
            self.sidebar.open = false;
            ctx.request_repaint();
        }

        if self.flush_harness_tools() {
            ctx.request_repaint();
        }
        if self.flush_harness_reverts() {
            ctx.request_repaint();
        }

        self.paint_screen_fade(ctx);
        self.paint_debug_hud(ctx);
        if self.bench.is_open() {
            self.bench.ui(ctx);
        }
        self.palette_ui(ctx);
        self.search_ui(ctx);
        // Touch symbol bar rides above the keyboard on narrow viewports.
        crate::android_platform::ime_keyboard::symbol_bar(ctx, &mut self.editor);

        if self.runner.running() || self.console.open {
            self.runner.ui(ctx, &mut self.console);
        }

        if self.runner.take_session_end() {
            let logs = self
                .console
                .lines
                .iter()
                .map(|line| line.text.clone())
                .collect();
            self.telemetry.preview_stopped(logs);
            ctx.request_repaint();
        }
        if self.runner.take_profiler_request() {
            self.telemetry.toggle_profiler();
            ctx.request_repaint();
        }
        if self.runner.take_reload_request() {
            let main = self.runner.main_path().map(|path| path.to_path_buf());
            self.stop_preview();
            if let Some(main) = main {
                self.run_preview(main);
            }
            ctx.request_repaint();
        }
        if self.runner.running() || self.telemetry.profiler_active() {
            self.telemetry.profiler_ui(ctx);
        }

        // --- Reactive repaint policy --------------------------------------
        // Frames are requested at the 280 Hz budget only while real work is
        // running: live animations, streamed agent tokens, terminal builds,
        // workspace scans or a preview. Everything else sleeps on a slow
        // timer, so an idle window settles near 0% CPU and GPU.
        let agent_live = self.harness.is_busy() || self.harness.has_live_thinking();
        let live = animating
            || agent_live
            || self.terminal.running()
            || self.bench.is_running()
            || self.scanning
            || self.picker.is_some()
            || self.search.running
            || self.telemetry.profiler_active()
            || self.preview_capture.is_some()
            || self.settings.debug_hud;
        if live {
            ctx.request_repaint();
        } else if self.runner.running() {
            ctx.request_repaint_after(self.runner.repaint_after());
        } else {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.stop_preview();
        // Never touch an untouched workspace: `.nodcode` is only written after
        // the user has opened or created a project.
        if self.last_scan_root.is_some() {
            self.canvas.save(&self.root);
            self.settings.save(&self.root);
        }
    }
}

/// Resolves the `path` argument of one executed tool trace.
fn tool_target(root: &Path, arguments: &str) -> Option<PathBuf> {
    let value: serde_json::Value = serde_json::from_str(arguments).ok()?;
    let raw = value.get("path").and_then(serde_json::Value::as_str)?;
    let path = Path::new(raw);
    if path.is_absolute() {
        Some(path.to_path_buf())
    } else {
        Some(root.join(path))
    }
}

/// True for a WebAssembly text file path.
fn is_wat(path: &Path) -> bool {
    path.extension()
        .map(|extension| {
            extension.eq_ignore_ascii_case("wat") || extension.eq_ignore_ascii_case("wast")
        })
        .unwrap_or(false)
}

/// True for an HTML file path.
fn is_html(path: &Path) -> bool {
    path.extension()
        .map(|extension| {
            extension.eq_ignore_ascii_case("html") || extension.eq_ignore_ascii_case("htm")
        })
        .unwrap_or(false)
}

/// True for a file whose save must refresh a running web preview.
fn is_web_asset(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| {
            matches!(
                extension.to_ascii_lowercase().as_str(),
                "html" | "htm" | "css" | "js" | "mjs" | "json"
            )
        })
        .unwrap_or(false)
}

/// Case-insensitive subsequence score; `None` when the needle does not match.
fn fuzzy_score(needle: &str, candidate: &str) -> Option<i32> {
    if needle.is_empty() {
        return Some(0);
    }
    let hay: Vec<char> = candidate.to_lowercase().chars().collect();
    let mut score = 0;
    let mut cursor = 0;
    let mut previous: Option<usize> = None;
    for expected in needle.chars().flat_map(char::to_lowercase) {
        let found = hay[cursor..].iter().position(|c| *c == expected)? + cursor;
        score += 1;
        if previous == Some(found.saturating_sub(1)) {
            score += 6;
        }
        if found == 0 || matches!(hay[found - 1], '/' | '_' | '-' | '.') {
            score += 8;
        }
        previous = Some(found);
        cursor = found + 1;
    }
    Some(score - (hay.len() / 8) as i32)
}

/// Small square vector icon button used by the title bar and dialogs.
fn icon_button(ui: &mut egui::Ui, icon: Icon, size: f32, active: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::click());
    let painter = ui.painter();
    if active {
        painter.rect_filled(
            rect,
            egui::CornerRadius::same(palette::RADIUS_TILE),
            palette::accent_deep(),
        );
    } else if response.hovered() {
        painter.rect_filled(
            rect,
            egui::CornerRadius::same(palette::RADIUS_TILE),
            palette::tile_hover(),
        );
    }
    let color = if active || response.hovered() {
        palette::text()
    } else {
        palette::text_muted()
    };
    icons::paint(painter, rect.center(), size * 0.62, color, icon);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// One activity rail entry with an animated selection glow.
fn activity_button(ui: &mut egui::Ui, activity: Activity, glow: f32) -> egui::Response {
    if activity == Activity::Harness {
        sidebar_tree::harness_rail_button(ui, glow)
    } else {
        sidebar_tree::rail_button(ui, activity.icon(), activity.title(), glow)
    }
}

/// Outcome requested by the Web Runner view.
#[derive(Default)]
struct RunnerViewOutcome {
    /// A direct localhost port was launched.
    opened: bool,
    /// The active preview should stop.
    stop: bool,
    /// The active HTML file should be previewed.
    preview_html: bool,
}

/// Outcome requested by the embedded split-view preview pane.
#[derive(Default)]
struct EmbeddedPreviewOutcome {
    /// The active HTML file should be previewed.
    run: bool,
    /// The running preview should be rebuilt.
    reload: bool,
    /// The running preview should stop.
    stop: bool,
    /// The current localhost URL should open in the system browser.
    open_browser: bool,
}

/// Embedded Localhost Preview surface used by the split-view right pane.
///
/// The running `browser_runner` URL is rendered in-place as a live frame
/// captured from the same Chromium family the runner launches, refreshed after
/// every save, alongside the address, transport chips and console tail.
fn embedded_preview(
    ui: &mut egui::Ui,
    runner: &mut Runner,
    console: &ConsoleState,
    frame: Option<&egui::TextureHandle>,
    frame_url: &str,
    frame_error: Option<&str>,
    capturing: bool,
) -> EmbeddedPreviewOutcome {
    let mut outcome = EmbeddedPreviewOutcome::default();
    let area = ui.available_rect_before_wrap();
    if area.width() < 180.0 || area.height() < 140.0 {
        return outcome;
    }

    let running = runner.running();
    let url = runner
        .url()
        .unwrap_or("http://127.0.0.1:----")
        .to_string();
    let entry = runner
        .main_path()
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| url.clone());

    let painter = ui.painter_at(area);
    painter.rect_filled(area, 0.0, palette::editor());

    // --- Header ---------------------------------------------------------
    let header = Rect::from_min_size(area.min, Vec2::new(area.width(), 36.0));
    painter.rect_filled(header, 0.0, palette::tab_bar());
    painter.circle_filled(
        Pos2::new(header.left() + 14.0, header.center().y),
        3.6,
        if running {
            palette::ok()
        } else {
            palette::text_dim()
        },
    );
    if header.width() > 260.0 {
        painter.text(
            Pos2::new(header.left() + 24.0, header.center().y),
            Align2::LEFT_CENTER,
            if header.width() > 340.0 {
                "Localhost Preview"
            } else {
                "Preview"
            },
            FontId::proportional(11.5),
            palette::text(),
        );
    }

    let wide = header.width() > 340.0;
    let mut right = header.right() - 8.0;
    let mut chip = |label: &str, accent: bool| {
        let width = label.chars().count() as f32 * 5.6 + 20.0;
        let rect = Rect::from_min_size(
            Pos2::new(right - width, header.center().y - 9.0),
            Vec2::new(width, 18.0),
        );
        right = rect.left() - 4.0;
        pane_chip(ui, rect, label, accent)
    };
    if running && chip("Stop", false).clicked() {
        outcome.stop = true;
    }
    if chip("Reload", false).clicked() {
        outcome.reload = true;
    }
    if wide && chip("Open", false).clicked() {
        outcome.open_browser = true;
    }

    // --- Body -----------------------------------------------------------
    let body = Rect::from_min_max(
        Pos2::new(area.left() + 10.0, header.bottom() + 10.0),
        Pos2::new(area.right() - 10.0, area.bottom() - 10.0),
    );
    if body.height() < 90.0 {
        return outcome;
    }
    let console_height = (body.height() * 0.26).clamp(64.0, 150.0);
    let viewport = Rect::from_min_max(
        body.min,
        Pos2::new(body.right(), (body.bottom() - console_height - 8.0).max(body.top() + 70.0)),
    );
    painter.rect_filled(
        viewport,
        CornerRadius::same(palette::RADIUS_CARD),
        palette::card(),
    );

    let address = Rect::from_min_size(
        Pos2::new(viewport.left() + 12.0, viewport.top() + 10.0),
        Vec2::new((viewport.width() - 24.0).max(40.0), 22.0),
    );
    painter.rect_filled(
        address,
        CornerRadius::same(palette::RADIUS_PILL),
        palette::tab_bar(),
    );
    painter.text(
        Pos2::new(address.left() + 10.0, address.center().y),
        Align2::LEFT_CENTER,
        clip_text(&url, (address.width() / 6.0) as usize),
        FontId::monospace(9.5),
        if running {
            palette::text_muted()
        } else {
            palette::text_dim()
        },
    );

    let center = viewport.center();
    if running {
        let stage = Rect::from_min_max(
            Pos2::new(viewport.left() + 10.0, address.bottom() + 8.0),
            Pos2::new(viewport.right() - 10.0, viewport.bottom() - 8.0),
        );
        if stage.width() > 8.0 && stage.height() > 8.0 {
            let live_frame = frame.filter(|_| frame_url == url);
            if let Some(texture) = live_frame {
                let size = texture.size_vec2();
                if size.x > 1.0 && size.y > 1.0 {
                    let scale = (stage.width() / size.x)
                        .min(stage.height() / size.y)
                        .max(0.0);
                    let target = Rect::from_center_size(stage.center(), size * scale);
                    painter.rect_filled(
                        target.expand(1.0),
                        CornerRadius::same(palette::RADIUS_TILE),
                        palette::border(),
                    );
                    painter.image(
                        texture.id(),
                        target,
                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                        Color32::WHITE,
                    );
                }
            } else {
                let (message, color) = match frame_error {
                    Some(error) => (
                        clip_text(error, (stage.width() / 6.0) as usize),
                        palette::danger(),
                    ),
                    None if capturing => (
                        "Rendering the live preview...".to_owned(),
                        palette::text_muted(),
                    ),
                    None => (
                        "Waiting for the first preview frame".to_owned(),
                        palette::text_muted(),
                    ),
                };
                painter.text(
                    stage.center(),
                    Align2::CENTER_CENTER,
                    message,
                    FontId::proportional(10.5),
                    color,
                );
                if frame_error.is_some() {
                    painter.text(
                        stage.center() + Vec2::new(0.0, 18.0),
                        Align2::CENTER_CENTER,
                        "Requires a Chromium-based browser",
                        FontId::proportional(9.5),
                        palette::text_dim(),
                    );
                }
            }

            if live_frame.is_some() {
                let caption = Rect::from_min_size(
                    Pos2::new(stage.left() + 6.0, stage.bottom() - 20.0),
                    Vec2::new(96.0, 15.0),
                );
                painter.rect_filled(
                    caption,
                    CornerRadius::same(255),
                    Color32::from_black_alpha(150),
                );
                painter.text(
                    caption.center(),
                    Align2::CENTER_CENTER,
                    clip_text(&entry, 15),
                    FontId::proportional(8.5),
                    palette::text_muted(),
                );
            }
        }
    } else {
        painter.text(
            Pos2::new(center.x, center.y - 12.0),
            Align2::CENTER_CENTER,
            "No preview running",
            FontId::proportional(13.0),
            palette::text_muted(),
        );
        painter.text(
            Pos2::new(center.x, center.y + 6.0),
            Align2::CENTER_CENTER,
            "Serve the active HTML file to start the local host",
            FontId::proportional(9.5),
            palette::text_dim(),
        );
        let run_rect = Rect::from_center_size(
            Pos2::new(center.x, center.y + 34.0),
            Vec2::new(92.0, 26.0),
        );
        if pane_chip(ui, run_rect, "Run Preview", true).clicked() {
            outcome.run = true;
        }
    }

    // --- Live console tail ----------------------------------------------
    let console_rect = Rect::from_min_max(
        Pos2::new(body.left(), viewport.bottom() + 8.0),
        body.max,
    );
    painter.rect_filled(
        console_rect,
        CornerRadius::same(palette::RADIUS_TILE),
        palette::card(),
    );
    painter.text(
        Pos2::new(console_rect.left() + 10.0, console_rect.top() + 11.0),
        Align2::LEFT_CENTER,
        "Live Console",
        FontId::proportional(9.5),
        palette::text_dim(),
    );
    let rows = (((console_rect.height() - 26.0) / 14.0).floor()).max(0.0) as usize;
    let tail: Vec<&Line> = console.lines.iter().rev().take(rows).collect();
    if tail.is_empty() {
        painter.text(
            Pos2::new(console_rect.left() + 10.0, console_rect.top() + 28.0),
            Align2::LEFT_CENTER,
            "Console idle",
            FontId::monospace(9.0),
            palette::text_dim(),
        );
    } else {
        let max_chars = (console_rect.width() / 5.4) as usize;
        for (row, line) in tail.iter().rev().enumerate() {
            let y = console_rect.top() + 26.0 + row as f32 * 14.0;
            if y > console_rect.bottom() - 3.0 {
                break;
            }
            let color = match line.level {
                Level::Error => palette::danger(),
                Level::Warn => palette::accent(),
                Level::Info => palette::ok(),
                Level::Log => palette::text_muted(),
            };
            painter.text(
                Pos2::new(console_rect.left() + 10.0, y),
                Align2::LEFT_CENTER,
                clip_text(&line.text, max_chars),
                FontId::monospace(9.0),
                color,
            );
        }
    }

    outcome
}

/// One compact capsule chip used by the embedded preview pane.
fn pane_chip(ui: &egui::Ui, rect: Rect, label: &str, accent: bool) -> egui::Response {
    let response = ui.interact(
        rect,
        Id::new(("nodcode_split_chip", label)),
        Sense::click(),
    );
    let (fill, color) = if accent {
        (palette::accent_deep(), palette::accent())
    } else if response.hovered() {
        (palette::tile_hover(), palette::text())
    } else {
        (palette::tile(), palette::text_muted())
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(palette::RADIUS_PILL), fill);
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(10.0),
        color,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Classic Mode empty state: a minimal hint and the only two useful actions.
fn classic_empty_state(ui: &mut egui::Ui, root_name: &str, files: u64) -> (bool, bool) {
    let area = ui.available_rect_before_wrap();
    let painter = ui.painter();
    let cx = area.center().x;
    let cy = area.center().y - 24.0;
    painter.text(
        Pos2::new(cx, cy - 24.0),
        Align2::CENTER_CENTER,
        "Classic",
        FontId::proportional(20.0),
        palette::text(),
    );
    painter.text(
        Pos2::new(cx, cy + 2.0),
        Align2::CENTER_CENTER,
        format!("{root_name} · {} files", fmt_num(files)),
        FontId::proportional(10.5),
        palette::text_dim(),
    );
    let untitled_rect = Rect::from_center_size(
        Pos2::new(cx - 78.0, cy + 44.0),
        Vec2::new(140.0, 30.0),
    );
    let full_rect =
        Rect::from_center_size(Pos2::new(cx + 78.0, cy + 44.0), Vec2::new(140.0, 30.0));
    let start = pane_chip(ui, untitled_rect, "New Untitled", true).clicked();
    let full = pane_chip(ui, full_rect, "NodCode Full", false).clicked();
    ui.painter().text(
        Pos2::new(cx, cy + 84.0),
        Align2::CENTER_CENTER,
        "Ctrl+N scratchpad · Ctrl+~ terminal",
        FontId::proportional(9.5),
        palette::text_dim(),
    );
    (start, full)
}

/// Truncates a label with an ellipsis so painter text stays inside its pane.
fn clip_text(text: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    if text.chars().count() <= max {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(max.saturating_sub(3)).collect();
    short.push_str("...");
    short
}

/// Extracts the port from a `http://127.0.0.1:<port>/` preview URL.
fn url_port(url: &str) -> Option<u16> {
    let authority = url.strip_prefix("http://")?.split('/').next()?;
    authority.rsplit(':').next()?.parse().ok()
}

/// Renders one frame of a localhost URL with a headless Chromium-family
/// browser and returns the PNG bytes. The runner already requires this browser
/// family, so the split-view preview reuses it without a webview dependency.
fn capture_preview_frame(url: &str) -> Result<Vec<u8>, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis())
        .unwrap_or(0);
    let base = std::env::temp_dir().join(format!(
        "nodcode-preview-frame-{}-{stamp}",
        std::process::id()
    ));
    let shot = base.with_extension("png");
    let profile = base.with_extension("profile");
    let candidates = [
        "chromium",
        "google-chrome",
        "chromium-browser",
        "brave-browser",
        "microsoft-edge",
    ];
    let mut spawn_error: Option<String> = None;

    for binary in candidates {
        for headless in ["--headless=new", "--headless"] {
            let _ = std::fs::remove_file(&shot);
            let output = std::process::Command::new(binary)
                .arg(headless)
                .arg("--disable-gpu")
                .arg("--hide-scrollbars")
                .arg("--no-first-run")
                .arg("--no-default-browser-check")
                .arg("--window-size=1200,800")
                .arg("--virtual-time-budget=1600")
                .arg(format!("--user-data-dir={}", profile.display()))
                .arg(format!("--screenshot={}", shot.display()))
                .arg(url)
                .output();
            match output {
                Ok(_) => {
                    if let Ok(bytes) = std::fs::read(&shot) {
                        let _ = std::fs::remove_file(&shot);
                        let _ = std::fs::remove_dir_all(&profile);
                        if !bytes.is_empty() {
                            return Ok(bytes);
                        }
                    }
                }
                Err(error) => {
                    spawn_error = Some(format!("{binary}: {error}"));
                    break;
                }
            }
        }
    }

    let _ = std::fs::remove_dir_all(&profile);
    Err(match spawn_error {
        Some(error) => format!("Embedded preview needs a Chromium-based browser ({error})."),
        None => "The embedded preview could not render this page.".to_owned(),
    })
}

/// Web Runner view: the Localhost Port Runner card.
fn runner_view(
    ui: &mut egui::Ui,
    runner: &mut Runner,
    console: &mut ConsoleState,
    title: String,
    files: usize,
) -> RunnerViewOutcome {
    let mut outcome = RunnerViewOutcome::default();
    let mut launch: Option<u16> = None;
    let mut system: Option<u16> = None;
    let card_fill = Color32::from_rgb(0x13, 0x14, 0x1B);
    let running = runner.running();
    let active_url = runner.url().map(str::to_string);

    ui.add_space(((ui.available_height() - 360.0) * 0.5).max(10.0));
    ui.vertical_centered(|ui| {
        egui::Frame::new()
            .fill(card_fill)
            .corner_radius(CornerRadius::same(20))
            .stroke(Stroke::NONE)
            .inner_margin(egui::Margin::same(26))
            .show(ui, |ui| {
                ui.set_width(470.0);
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Localhost Preview")
                            .size(19.0)
                            .strong()
                            .color(palette::text()),
                    );
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            egui::Frame::new()
                                .fill(palette::tab_bar())
                                .corner_radius(CornerRadius::same(255))
                                .inner_margin(egui::Margin::symmetric(10, 4))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("http://127.0.0.1:")
                                            .monospace()
                                            .size(11.0)
                                            .color(palette::text_muted()),
                                    );
                                });
                        },
                    );
                });

                ui.label(
                    RichText::new(format!(
                        "Enter any local port and launch an embedded preview. {} | {} files",
                        title,
                        fmt_num(files as u64)
                    ))
                    .size(11.0)
                    .color(palette::text_muted()),
                );

                ui.add_space(14.0);
                let mut enter = false;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Port")
                            .size(11.0)
                            .strong()
                            .color(palette::text_muted()),
                    );
                    let field = ui.add_sized(
                        [88.0, 34.0],
                        egui::TextEdit::singleline(&mut runner.port_input)
                            .font(egui::TextStyle::Monospace)
                            .char_limit(5)
                            .hint_text("8080"),
                    );
                    runner.port_input.retain(|ch| ch.is_ascii_digit());
                    enter = field.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    ui.label(
                        RichText::new("1 - 65535")
                            .size(10.5)
                            .color(palette::text_dim()),
                    );
                });

                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Quick select")
                            .size(10.5)
                            .color(palette::text_dim()),
                    );
                    for preset in ["8080", "8081", "3000", "5173", "8000"] {
                        let selected = runner.port_input == preset;
                        if runner_pill(ui, preset, selected).clicked() {
                            runner.port_input = preset.to_string();
                            launch = parse_port(preset);
                        }
                    }
                });

                ui.add_space(10.0);
                let mut open_clicked = false;
                let mut system_clicked = false;
                ui.horizontal(|ui| {
                    if runner_button(ui, "Launch", true).clicked() {
                        open_clicked = true;
                    }
                    if runner_button(ui, "Open in System Browser", false).clicked() {
                        system_clicked = true;
                    }
                    if running && runner_button(ui, "Stop", false).clicked() {
                        outcome.stop = true;
                    }
                });

                if open_clicked || enter {
                    match parse_port(&runner.port_input) {
                        Some(port) => launch = Some(port),
                        None => {
                            runner.last_error =
                                Some("Enter a port between 1 and 65535.".to_string());
                        }
                    }
                }
                if system_clicked {
                    match parse_port(&runner.port_input) {
                        Some(port) => system = Some(port),
                        None => {
                            runner.last_error =
                                Some("Enter a port between 1 and 65535.".to_string());
                        }
                    }
                }

                ui.add_space(4.0);
                if runner_button(ui, "Preview Active HTML File", false).clicked() {
                    outcome.preview_html = true;
                }

                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    let color = if running { palette::ok() } else { palette::text_dim() };
                    let (dot, _) =
                        ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                    ui.painter().circle_filled(dot.center(), 3.5, color);
                    let status = match &active_url {
                        Some(url) if running => format!("Preview running: {url}"),
                        _ => "Preview idle".to_string(),
                    };
                    ui.label(
                        RichText::new(status)
                            .size(11.0)
                            .color(if running {
                                palette::text()
                            } else {
                                palette::text_muted()
                            }),
                    );
                });
                if let Some(error) = &runner.last_error {
                    ui.label(RichText::new(error).size(11.0).color(palette::danger()));
                }
            });
    });

    if let Some(port) = launch {
        match runner.open_port(port, console) {
            Ok(()) => {
                outcome.opened = true;
                ui.ctx().request_repaint();
            }
            Err(_) => console.open = true,
        }
    }
    if let Some(port) = system {
        if let Err(error) = open_in_system_browser(port) {
            console.push(Level::Error, error);
            console.open = true;
        }
    }

    outcome
}

/// One compact preset pill for the Localhost Port Runner.
fn runner_pill(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let (fill, color, stroke) = if selected {
        (
            palette::accent_deep(),
            palette::accent(),
            Stroke::new(1.0_f32, palette::accent()),
        )
    } else {
        (
            palette::tile(),
            palette::text_muted(),
            Stroke::new(1.0_f32, palette::border()),
        )
    };
    ui.add(
        egui::Button::new(RichText::new(label).monospace().size(11.0).color(color))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(255))
            .min_size(Vec2::new(48.0, 24.0)),
    )
}

/// One primary or secondary action button for the Localhost Port Runner.
fn runner_button(ui: &mut egui::Ui, label: &str, primary: bool) -> egui::Response {
    let (fill, color, stroke) = if primary {
        (
            palette::accent_deep(),
            palette::accent(),
            Stroke::new(1.0_f32, palette::accent()),
        )
    } else {
        (
            palette::tile(),
            palette::text(),
            Stroke::new(1.0_f32, palette::border()),
        )
    };
    ui.add(
        egui::Button::new(RichText::new(label).size(11.5).color(color))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(255))
            .min_size(Vec2::new(0.0, 32.0)),
    )
}

/// Multi-tab Settings center rendered in the editor area.
fn settings_view(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    telemetry: &mut Telemetry,
    harness: &mut crate::modules::nod_harness::NodHarness,
    plugins: &mut PluginHost,
    stats: &StorageStats,
    languages: &[LanguageStat],
) -> SettingsOutcome {
    // The Settings surface is a full-height workspace view: it starts at the
    // top edge of the central panel with no centering gap above it.
    settings.ui(ui, stats, languages, telemetry, harness, plugins)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::browser_runner::bundle_html;
    use crate::modules::fs_scanner::FileEntry;
    use crate::modules::storage::{aggregate, Language};

    fn entry(root: &Path, rel: &str, language: Language, bytes: u64, lines: u64) -> FileEntry {
        FileEntry {
            path: root.join(rel),
            name: rel.rsplit('/').next().unwrap_or(rel).to_string(),
            rel: rel.to_string(),
            language,
            bytes,
            lines,
            depth: rel.matches('/').count(),
        }
    }

    fn scan_for(root: &Path, files: Vec<FileEntry>) -> ScanResult {
        let (stats, languages) = aggregate(&files);
        ScanResult {
            root: root.to_path_buf(),
            files,
            stats,
            languages,
            truncated: false,
        }
    }

    fn frame(ctx: &egui::Context, mut draw: impl FnMut(&egui::Context)) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1_280.0, 860.0),
            )),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| draw(ctx));
    }

    #[test]
    fn hub_renders_without_panicking() {
        let ctx = egui::Context::default();
        theme::apply(&ctx, palette::ThemePreset::default());
        let root = PathBuf::from("/tmp/opencode/nodcode-headless-demo");
        let files = vec![
            entry(&root, "index.html", Language::Html, 1_234, 42),
            entry(&root, "style.css", Language::Css, 2_048, 88),
            entry(&root, "app.js", Language::Js, 4_096, 150),
            entry(&root, "src/main.rs", Language::Rust, 8_192, 320),
        ];
        let scan = scan_for(&root, files);
        let mut hub = HubState::default();
        let settings = Settings::default();

        frame(&ctx, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let action = hub_view::show(ui, &mut hub, &root, &scan, &settings, false);
                assert!(action.open_project.is_none());
                assert!(action.open_example.is_none());
            });
        });

        // The breakdown popup is an overlay area: render it explicitly.
        hub.bar.breakdown_open = true;
        frame(&ctx, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = hub_view::show(ui, &mut hub, &root, &scan, &settings, false);
            });
        });
    }

    #[test]
    fn canvas_layout_round_trips_through_disk() {
        let dir = PathBuf::from("/tmp/opencode/nodcode-canvas-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create canvas test folder");

        let files = vec![entry(&dir, "a.rs", Language::Rust, 120, 4)];
        let mut canvas = CanvasState::default();
        canvas.sync(&files);
        assert!(canvas.positions.contains_key("a.rs"));

        canvas.save(&dir);
        let raw = std::fs::read_to_string(dir.join(".nodcode").join("layout.json"))
            .expect("read layout");
        let value: serde_json::Value = serde_json::from_str(&raw).expect("parse layout");
        assert!(value["positions"]["a.rs"].is_array());

        let mut restored = CanvasState::default();
        restored.load(&dir);
        assert_eq!(restored.positions.get("a.rs"), canvas.positions.get("a.rs"));
        assert_eq!(restored.loaded_root.as_deref(), Some(dir.as_path()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn canvas_and_sidebar_render_without_panicking() {
        let ctx = egui::Context::default();
        theme::apply(&ctx, palette::ThemePreset::default());
        let root = PathBuf::from("/tmp/opencode/nodcode-headless-demo");
        let files = vec![
            entry(&root, "index.html", Language::Html, 1_234, 42),
            entry(&root, "src/main.rs", Language::Rust, 8_192, 320),
        ];
        let scan = scan_for(&root, files.clone());

        let mut canvas = CanvasState::default();
        canvas.sync(&files);
        assert_eq!(canvas.positions.len(), 2);

        frame(&ctx, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = canvas.show(ui, &files, ctx);
            });
        });

        let mut sidebar = SidebarTree::default();
        frame(&ctx, |ctx| {
            let _ = sidebar.show(ctx, &root, &scan);
        });
        assert!(sidebar.open);
    }

    #[test]
    fn editor_renders_without_panicking() {
        let ctx = egui::Context::default();
        theme::apply(&ctx, palette::ThemePreset::default());

        let dir = PathBuf::from("/tmp/opencode/nodcode-editor-test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create editor test folder");
        let path = dir.join("main.rs");
        std::fs::write(&path, "fn main() {\n    let answer = 42;\n}\n").expect("write test file");

        let mut editor = CodeEditor::default();
        editor.open(&path).expect("open test file");
        assert!(editor.is_open());
        assert_eq!(editor.language, Language::Rust);

        frame(&ctx, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let _ = editor.show(ui, ctx);
            });
        });

        editor.close();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn app_screens_render_headless() {
        let ctx = egui::Context::default();
        theme::apply(&ctx, palette::ThemePreset::default());

        let root = PathBuf::from("/tmp/opencode/nodcode-app-screen");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("create app screen folder");
        let html = root.join("index.html");
        std::fs::write(
            &html,
            "<!doctype html><html><head><title>Demo</title></head><body><button>Hi</button></body></html>",
        )
        .expect("write demo page");

        let files = vec![entry(&root, "index.html", Language::Html, 76, 1)];
        let mut app = NodCodeApp::new();
        app.scan = None;
        app.scanning = false;
        app.root = root.clone();
        app.scan_result = scan_for(&root, files.clone());
        app.canvas.sync(&files);

        frame(&ctx, |ctx| app.hub_screen(ctx));

        app.screen = Screen::Workspace;
        frame(&ctx, |ctx| app.workspace_screen(ctx));

        app.editor.open(&html).expect("open demo page in editor");
        frame(&ctx, |ctx| app.workspace_screen(ctx));

        app.activity = Activity::Settings;
        app.console.open = true;
        frame(&ctx, |ctx| {
            app.workspace_screen(ctx);
            let console = &mut app.console;
            app.runner.ui(ctx, console);
        });

        assert!(app.editor.is_open());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn every_example_bundles_into_one_document() {
        let base = PathBuf::from("/tmp/opencode/nodcode-example-bundle");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("create example base");

        for example in examples::all() {
            let folder = example.materialize(&base).expect("materialize example");
            let bundled = bundle_html(&folder.join(example.main)).expect("bundle example");
            assert!(bundled.contains("<style>"), "{} missing css", example.id);
            assert!(
                !bundled.contains("href=\"style.css\""),
                "{} still links css",
                example.id
            );
            assert!(
                !bundled.contains("src=\"app.js\""),
                "{} still links js",
                example.id
            );
            let html = std::fs::read_to_string(folder.join(example.main)).expect("read example");
            if html.contains("<script src") {
                assert!(
                    bundled.contains("alert(") || bundled.contains("console."),
                    "{} missing script",
                    example.id
                );
            }
        }

        let _ = std::fs::remove_dir_all(&base);
    }
}
