// Application entry point and root state.
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use crate::modules::browser_runner::Runner;
use crate::modules::canvas_grid::{CanvasOutcome, CanvasState};
use crate::modules::code_editor::CodeEditor;
use crate::modules::console::{ConsoleState, Level};
use crate::modules::fmt_num::fmt_num;
use crate::modules::fs_scanner::{Scan, ScanEvent, ScanResult};
use crate::modules::hub_view::{self, examples, HubAction, HubState};
use crate::modules::settings::Settings;
use crate::modules::sidebar_tree::SidebarTree;
use crate::modules::theme;
use crate::modules::theme::palette;

/// Which top-level screen is visible.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Hub,
    Workspace,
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
            theme::apply(&cc.egui_ctx);
            Ok(Box::new(NodCodeApp::new()))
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
    screen: Screen,
    show_settings: bool,
    picker: Option<Receiver<Option<PathBuf>>>,
    last_scan_root: Option<PathBuf>,
}

impl NodCodeApp {
    /// Builds the app around the current working directory.
    pub fn new() -> Self {
        let root = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let settings = Settings::load(&root);
        let mut app = Self {
            settings,
            home_root: root.clone(),
            root: root.clone(),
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
            screen: Screen::Hub,
            show_settings: false,
            picker: None,
            last_scan_root: None,
        };
        app.start_scan(root);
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
        self.runner.stop();
        self.editor.close();
        self.canvas.loaded_root = None;
        self.canvas.positions.clear();
        self.console.clear();
        self.settings = Settings::load(&path);
        self.start_scan(path);
        self.screen = screen;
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
                self.load_root(path, Screen::Hub);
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
            self.show_settings = true;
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

    /// Creates a relative path on disk, rescans and opens it in the editor.
    fn create_file(&mut self, rel: String) {
        self.scanning = false;
        let path = self.root.join(&rel);
        let created = path
            .parent()
            .map(|parent| std::fs::create_dir_all(parent))
            .unwrap_or_else(|| Ok(()))
            .and_then(|_| std::fs::write(&path, ""));
        match created {
            Ok(()) => {
                self.open_editor_file(path);
                self.start_scan(self.root.clone());
            }
            Err(error) => {
                self.console.push(Level::Error, format!("Could not create {rel}: {error}"));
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
        if self.runner.run(&self.root, &main, &mut self.console).is_err() {
            self.console.open = true;
        }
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

    /// Opens a file in the editor, surfacing load errors in the console.
    fn open_editor_file(&mut self, path: PathBuf) {
        if let Err(error) = self.editor.open(&path) {
            self.console.push(Level::Error, error);
            self.console.open = true;
        }
    }

    /// Name of the current root folder.
    fn root_name(&self) -> String {
        self.root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.root.display().to_string())
    }

    /// Draws the hub screen.
    fn hub_screen(&mut self, ctx: &egui::Context) {
        let frame = egui::Frame::new()
            .fill(palette::BACKGROUND)
            .inner_margin(egui::Margin::same(24));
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

    /// Draws the workspace screen.
    fn workspace_screen(&mut self, ctx: &egui::Context) {
        let mut go_home = false;
        let mut open_settings = false;

        let bar_frame = egui::Frame::new()
            .fill(palette::BACKGROUND)
            .inner_margin(egui::Margin::symmetric(12, 8));
        egui::TopBottomPanel::top("nodcode_workspace_bar")
            .frame(bar_frame)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if pill(ui, "‹", true).clicked() {
                        go_home = true;
                    }
                    ui.add_space(2.0);
                    ui.label(
                        egui::RichText::new(self.root_name())
                            .color(palette::TEXT)
                            .size(13.0)
                            .strong(),
                    );
                    if self.scanning {
                        ui.label(
                            egui::RichText::new(format!(
                                "Scanning {}",
                                fmt_num(self.found_so_far)
                            ))
                            .color(palette::TEXT_DIM)
                            .size(11.0),
                        );
                    }
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if pill(ui, "⚙", false).clicked() {
                                open_settings = true;
                            }
                        },
                    );
                });
            });

        let sidebar_clicked = self.sidebar.show(ctx, &self.root, &self.scan_result);

        let mut opened: Option<PathBuf> = None;
        let mut run_preview = false;
        let mut canvas_outcome = CanvasOutcome::default();
        let main_frame = egui::Frame::new()
            .fill(palette::BACKGROUND)
            .inner_margin(egui::Margin::same(8));
        egui::CentralPanel::default()
            .frame(main_frame)
            .show(ctx, |ui| {
                if self.editor.is_open() {
                    let action = self.editor.show(ui, ctx);
                    if action.close {
                        self.editor.close();
                    }
                    if action.run {
                        run_preview = true;
                    }
                } else {
                    canvas_outcome = self.canvas.show(ui, &self.scan_result.files, ctx);
                }
            });

        if let Some(path) = sidebar_clicked {
            opened = Some(path);
        }
        if let Some(path) = canvas_outcome.open {
            opened = Some(path);
        }
        if let Some(rel) = canvas_outcome.create_file {
            self.create_file(rel);
        }
        if let Some((old, new)) = canvas_outcome.rename_file {
            self.rename_file(old, new);
        }
        if let Some(path) = opened {
            self.open_editor_file(path);
        }
        if run_preview {
            self.run_from_editor();
        }
        if open_settings {
            self.show_settings = true;
        }
        if go_home {
            self.runner.stop();
            self.editor.close();
            if self.root != self.home_root {
                self.load_root(self.home_root.clone(), Screen::Hub);
            } else {
                self.screen = Screen::Hub;
            }
        }
    }

    /// Draws the settings card window when requested.
    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }

        let mut open = self.show_settings;
        let mut changed = false;
        let root = self.root.clone();

        egui::Window::new("nodcode_settings")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .frame(theme::card_frame())
            .show(ctx, |ui| {
                ui.set_width(360.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Settings")
                            .color(palette::TEXT)
                            .size(16.0)
                            .strong(),
                    );
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if pill(ui, "×", false).clicked() {
                                open = false;
                            }
                        },
                    );
                });
                ui.add_space(6.0);
                changed = self.settings.ui(ui);
            });

        if changed {
            self.settings.save(&root);
        }
        self.show_settings = open;
    }
}

impl Default for NodCodeApp {
    fn default() -> Self {
        Self::new()
    }
}

impl eframe::App for NodCodeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_scan();
        self.poll_picker();
        self.runner.drain(&mut self.console);

        match self.screen {
            Screen::Hub => self.hub_screen(ctx),
            Screen::Workspace => self.workspace_screen(ctx),
        }

        self.settings_window(ctx);

        if self.runner.running() || self.console.open {
            self.runner.ui(ctx, &mut self.console);
        }

        if self.scanning || self.runner.running() || self.picker.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.runner.stop();
        self.canvas.save(&self.root);
        self.settings.save(&self.root);
    }
}

/// True for an HTML file path.
fn is_html(path: &Path) -> bool {
    path.extension()
        .map(|extension| {
            extension.eq_ignore_ascii_case("html") || extension.eq_ignore_ascii_case("htm")
        })
        .unwrap_or(false)
}

/// Draws one compact pill button.
fn pill(ui: &mut egui::Ui, label: &str, accent: bool) -> egui::Response {
    let (fill, color) = if accent {
        (palette::ACCENT_DEEP, palette::ACCENT)
    } else {
        (palette::TILE, palette::TEXT_MUTED)
    };
    ui.add(
        egui::Button::new(egui::RichText::new(label).size(13.0).color(color))
            .fill(fill)
            .corner_radius(egui::CornerRadius::same(palette::RADIUS_PILL))
            .min_size(egui::vec2(0.0, 26.0)),
    )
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
        theme::apply(&ctx);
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
        theme::apply(&ctx);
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
        theme::apply(&ctx);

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
        theme::apply(&ctx);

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

        app.show_settings = true;
        app.console.open = true;
        frame(&ctx, |ctx| {
            app.workspace_screen(ctx);
            app.settings_window(ctx);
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
