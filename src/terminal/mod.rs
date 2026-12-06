// Resizable bottom-drawer terminal with native build and run pipelines.
//
// The drawer owns its own process handle and output buffer. Commands run in the
// project root through `sh -c`, stdout and stderr are streamed line by line, and
// compiler diagnostics of the form `file.rs:12:5` become clickable so the app
// can open the file and move the editor cursor to that line.
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Instant;

use egui::{
    Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    Vec2,
};

use crate::modules::animations;
use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::storage::Language;
use crate::modules::theme::palette;

/// Terminal surface, slightly darker than the editor canvas.
pub fn surface() -> Color32 {
    palette::background()
}
/// Command input strip surface.
fn input_surface() -> Color32 {
    palette::tab_bar()
}
/// Height restored the first time the drawer opens.
const DEFAULT_HEIGHT: f32 = 280.0;
/// Smallest drawer height the resize handle allows.
const MIN_HEIGHT: f32 = 120.0;
/// Largest drawer height the resize handle allows.
const MAX_HEIGHT: f32 = 520.0;
/// Draggable strip at the top of the drawer.
const HANDLE_HEIGHT: f32 = 6.0;
/// Header strip height.
const HEADER_HEIGHT: f32 = 26.0;
/// Command input strip height.
const INPUT_HEIGHT: f32 = 30.0;
/// Hard cap on buffered output rows.
const MAX_LINES: usize = 2_000;

/// One kind of terminal output row.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    Stdout,
    Stderr,
    Info,
    Command,
}

impl OutputKind {
    fn color(self) -> Color32 {
        match self {
            OutputKind::Stdout => palette::text(),
            OutputKind::Stderr => palette::danger(),
            OutputKind::Info => palette::text_muted(),
            OutputKind::Command => palette::accent(),
        }
    }
}

/// A clickable compiler diagnostic target.
pub struct TerminalClick {
    pub file: String,
    pub line: usize,
}

/// Bottom-docked terminal drawer.
pub struct Terminal {
    open: bool,
    height: f32,
    height_target: f32,
    height_velocity: f32,
    restore_height: f32,
    dragging: bool,
    focus_input: bool,
    lines: Vec<OutputLine>,
    input: String,
    running: bool,
    process: Option<Child>,
    output_rx: Option<Receiver<(OutputKind, String)>>,
    exit_code: Option<i32>,
    bench_request: bool,
    /// When the active build started, used for the header timer badge.
    build_started: Option<Instant>,
    /// Candidate compiled binaries inspected when the build exits.
    build_targets: Vec<PathBuf>,
    /// True while the running child belongs to a build/run pipeline.
    build_active: bool,
    /// Last completed build summary rendered in the header.
    build_badge: Option<BuildBadge>,
}

/// Last completed build duration and binary weight.
#[derive(Clone)]
struct BuildBadge {
    duration_ms: u64,
    bytes: u64,
    success: bool,
}

struct OutputLine {
    kind: OutputKind,
    text: String,
}

impl Default for Terminal {
    fn default() -> Self {
        Self {
            open: false,
            height: 0.0,
            height_target: 0.0,
            height_velocity: 0.0,
            restore_height: DEFAULT_HEIGHT,
            dragging: false,
            focus_input: false,
            lines: Vec::new(),
            input: String::new(),
            running: false,
            process: None,
            output_rx: None,
            exit_code: None,
            bench_request: false,
            build_started: None,
            build_targets: Vec::new(),
            build_active: false,
            build_badge: None,
        }
    }
}

impl Terminal {
    /// True while the drawer is open or still animating shut.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// True while the drawer must be painted.
    pub fn is_visible(&self) -> bool {
        self.open || self.height > 0.5
    }

    /// Current animated drawer height in pixels.
    pub fn height(&self) -> f32 {
        self.height
    }

    /// True while a child process is alive.
    pub fn running(&self) -> bool {
        self.running
    }

    /// Consumes the Bench header button request.
    pub fn take_bench_request(&mut self) -> bool {
        std::mem::take(&mut self.bench_request)
    }

    /// Runs a raw shell command inside the drawer.
    pub fn run_raw(&mut self, command: &str, root: &Path) {
        self.open();
        self.run_command(command, root);
    }

    /// Opens the drawer, restoring the last height.
    pub fn open(&mut self) {
        if self.open {
            return;
        }
        self.open = true;
        self.height_target = self.restore_height.clamp(MIN_HEIGHT, MAX_HEIGHT);
        self.focus_input = true;
    }

    /// Toggles the drawer open or closed.
    pub fn toggle(&mut self) {
        if self.open {
            self.restore_height = self.height_target.max(MIN_HEIGHT);
            self.open = false;
            self.height_target = 0.0;
        } else {
            self.open();
        }
    }

    /// Advances the drawer height with a frame-rate independent spring.
    pub fn tick(&mut self, dt: f32) -> bool {
        if self.dragging {
            return true;
        }
        let previous = self.height;
        animations::spring_step(
            &mut self.height,
            &mut self.height_velocity,
            self.height_target,
            animations::STIFFNESS,
            dt,
        );
        if self.height < 1.0 {
            self.height = 0.0;
            self.height_velocity = 0.0;
        }
        (self.height - previous).abs() > 0.05
    }

    /// Drains streamed output and reaps a finished child process.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        let mut disconnected = false;
        let mut budget = 512;

        let receiver = self.output_rx.take();
        if let Some(rx) = receiver.as_ref() {
            while budget > 0 {
                match rx.try_recv() {
                    Ok((kind, text)) => {
                        self.push(kind, text);
                        changed = true;
                        budget -= 1;
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        if !disconnected {
            self.output_rx = receiver;
        }

        if let Some(child) = self.process.as_mut() {
            if let Ok(Some(status)) = child.try_wait() {
                if self.exit_code.is_none() {
                    self.exit_code = Some(status.code().unwrap_or(-1));
                    changed = true;
                }
            }
        }

        if disconnected {
            self.output_rx = None;
            if let Some(mut child) = self.process.take() {
                if self.exit_code.is_none() {
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            self.exit_code = Some(status.code().unwrap_or(-1));
                        }
                        Ok(None) => {
                            // The process closed its stdio but is still alive:
                            // never block the UI thread waiting for it.
                            let _ = child.kill();
                            let _ = child.wait();
                            self.exit_code = Some(-1);
                        }
                        Err(_) => {}
                    }
                }
            }
            if self.running {
                self.running = false;
                changed = true;
                if self.build_active {
                    let code = self.exit_code.unwrap_or(-1);
                    self.finish_build(code);
                }
            }
            if let Some(code) = self.exit_code.take() {
                let kind = if code == 0 {
                    OutputKind::Info
                } else {
                    OutputKind::Stderr
                };
                self.push(
                    kind,
                    format!(
                        "Process finished with code {}",
                        fmt_num(code.max(0) as u64)
                    ),
                );
            }
        }

        changed
    }

    /// Clears every output row.
    fn clear(&mut self) {
        self.lines.clear();
    }

    /// Terminates the running child process.
    fn kill(&mut self) {
        if let Some(mut child) = self.process.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.output_rx = None;
        self.build_started = None;
        self.build_targets.clear();
        self.build_active = false;
        if self.running {
            self.running = false;
            self.push(OutputKind::Info, "Process killed".to_owned());
        }
    }

    /// Runs the build and run pipeline for the given file in the project root.
    pub fn run_file(&mut self, path: &Path, root: &Path) {
        self.open();
        let language = Language::from_path(path);
        match pipeline(language, path, root) {
            Some(command) => {
                let targets = pipeline_targets(language, path, root);
                self.run_command_inner(&command, root, true, targets);
            }
            None => self.push(
                OutputKind::Stderr,
                format!("No build pipeline for {}", path.display()),
            ),
        }
    }

    /// Starts a shell command in the given working directory.
    fn run_command(&mut self, command: &str, cwd: &Path) {
        self.run_command_inner(command, cwd, false, Vec::new());
    }

    /// Starts a shell command and records build timing metadata.
    fn run_command_inner(
        &mut self,
        command: &str,
        cwd: &Path,
        is_build: bool,
        targets: Vec<PathBuf>,
    ) {
        let command = command.trim();
        if command.is_empty() {
            return;
        }
        self.kill();
        self.push(OutputKind::Command, format!("$ {command}"));
        if is_build {
            self.build_started = Some(Instant::now());
            self.build_targets = targets;
            self.build_active = true;
            self.build_badge = None;
        }

        let mut shell = Command::new("sh");
        shell
            .arg("-c")
            .arg(command)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = match shell.spawn() {
            Ok(child) => child,
            Err(error) => {
                self.build_started = None;
                self.build_targets.clear();
                self.build_active = false;
                self.push(
                    OutputKind::Stderr,
                    format!("Could not start command: {error}"),
                );
                return;
            }
        };

        let (sender, receiver) = mpsc::channel();
        self.output_rx = Some(receiver);
        if let Some(stdout) = child.stdout.take() {
            let sender = sender.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(stdout);
                for line in reader.lines().map_while(Result::ok) {
                    if sender.send((OutputKind::Stdout, line)).is_err() {
                        break;
                    }
                }
            });
        }
        if let Some(stderr) = child.stderr.take() {
            let sender = sender.clone();
            std::thread::spawn(move || {
                let reader = BufReader::new(stderr);
                for line in reader.lines().map_while(Result::ok) {
                    if sender.send((OutputKind::Stderr, line)).is_err() {
                        break;
                    }
                }
            });
        }

        self.process = Some(child);
        self.exit_code = None;
        self.running = true;
    }

    /// Finalizes the last build badge from the elapsed time and binary size.
    fn finish_build(&mut self, code: i32) {
        let Some(started) = self.build_started.take() else {
            self.build_active = false;
            return;
        };
        let duration_ms = started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        let bytes = self
            .build_targets
            .iter()
            .filter_map(|path| std::fs::metadata(path).ok())
            .map(|metadata| metadata.len())
            .max()
            .unwrap_or(0);
        self.build_targets.clear();
        self.build_active = false;
        let success = code == 0;
        self.build_badge = Some(BuildBadge {
            duration_ms,
            bytes,
            success,
        });
        let size = if bytes > 0 {
            fmt_bytes(bytes)
        } else {
            "no binary".to_owned()
        };
        self.push(
            OutputKind::Info,
            format!(
                "Build {} in {} ms · {}",
                if success { "finished" } else { "failed" },
                fmt_num(duration_ms),
                size
            ),
        );
    }

    fn push(&mut self, kind: OutputKind, text: String) {
        self.lines.push(OutputLine { kind, text });
        if self.lines.len() > MAX_LINES {
            let excess = self.lines.len() - MAX_LINES;
            self.lines.drain(0..excess);
        }
    }

    /// Paints the drawer and returns a clicked diagnostic, if any.
    pub fn ui(&mut self, ui: &mut egui::Ui, root: &Path) -> Option<TerminalClick> {
        let rect = ui.max_rect();
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, surface());
        painter.line_segment(
            [rect.left_top(), rect.right_top()],
            Stroke::new(1.0_f32, palette::border()),
        );

        let handle = Rect::from_min_size(rect.min, Vec2::new(rect.width(), HANDLE_HEIGHT));
        let response = ui.interact(handle, Id::new("nodcode_terminal_resize"), Sense::drag());
        if response.hovered() || response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            painter.line_segment(
                [handle.left_center(), handle.right_center()],
                Stroke::new(2.0_f32, palette::accent_alpha(160)),
            );
        }
        if response.dragged() {
            let next = (self.height - response.drag_delta().y).clamp(MIN_HEIGHT, MAX_HEIGHT);
            self.height = next;
            self.height_target = next;
            self.height_velocity = 0.0;
            self.restore_height = next;
            self.dragging = true;
            ui.ctx().request_repaint();
        } else {
            self.dragging = false;
        }

        if rect.height() < HANDLE_HEIGHT + HEADER_HEIGHT + INPUT_HEIGHT + 34.0 {
            return None;
        }

        let header_rect = Rect::from_min_size(
            Pos2::new(rect.left(), rect.top() + HANDLE_HEIGHT),
            Vec2::new(rect.width(), HEADER_HEIGHT),
        );
        painter.line_segment(
            [header_rect.left_bottom(), header_rect.right_bottom()],
            Stroke::new(1.0_f32, palette::border()),
        );

        ui.scope_builder(
            egui::UiBuilder::new().max_rect(header_rect.shrink2(Vec2::new(10.0, 3.0))),
            |ui| {
                ui.horizontal_centered(|ui| {
                    let (dot, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                    ui.painter().circle_filled(
                        dot.center(),
                        3.0,
                        if self.running {
                            palette::ok()
                        } else {
                            palette::text_dim()
                        },
                    );
                    ui.label(
                        RichText::new("TERMINAL")
                            .size(9.5)
                            .strong()
                            .color(palette::text_muted()),
                    );
                    let status = if self.running {
                        "running".to_owned()
                    } else {
                        format!("{} lines", fmt_num(self.lines.len() as u64))
                    };
                    ui.label(RichText::new(status).size(9.0).color(palette::text_dim()));
                    if let Some(badge) = &self.build_badge {
                        build_badge(ui, badge);
                    }
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            if tool_button(ui, "Kill", 46.0, self.running).clicked() {
                                self.kill();
                            }
                            if tool_button(ui, "Clear", 46.0, true).clicked() {
                                self.clear();
                            }
                            if tool_button(ui, "Bench", 46.0, true).clicked() {
                                self.bench_request = true;
                            }
                        },
                    );
                });
            },
        );

        let output_rect = Rect::from_min_max(
            Pos2::new(rect.left(), header_rect.bottom()),
            Pos2::new(rect.right(), rect.bottom() - INPUT_HEIGHT),
        );
        let clicked = ui
            .scope_builder(egui::UiBuilder::new().max_rect(output_rect), |ui| {
                let mut clicked = None;
                egui::ScrollArea::vertical()
                    .id_salt("nodcode_terminal_output")
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.add_space(3.0);
                        ui.spacing_mut().item_spacing.y = 1.0;
                        if self.lines.is_empty() {
                            ui.label(
                                RichText::new("No output. Run a file with the play button.")
                                    .size(10.5)
                                    .italics()
                                    .color(palette::text_dim()),
                            );
                        }
                        let width = (ui.available_width() - 10.0).max(80.0);
                        for line in &self.lines {
                            let location = if line.kind == OutputKind::Command {
                                None
                            } else {
                                parse_location(&line.text)
                            };
                            let mut job = egui::text::LayoutJob::default();
                            job.wrap.max_width = width;
                            job.wrap.break_anywhere = true;
                            job.append(
                                &line.text,
                                0.0,
                                egui::TextFormat {
                                    font_id: FontId::monospace(11.5),
                                    color: line.kind.color(),
                                    underline: if location.is_some() {
                                        Stroke::new(1.0_f32, line.kind.color())
                                    } else {
                                        Stroke::NONE
                                    },
                                    ..Default::default()
                                },
                            );
                            let sense = if location.is_some() {
                                Sense::click()
                            } else {
                                Sense::hover()
                            };
                            let response = ui.add(egui::Label::new(job).sense(sense));
                            if let Some((file, line_number)) = location {
                                if response.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if response.clicked() {
                                    clicked = Some(TerminalClick {
                                        file,
                                        line: line_number,
                                    });
                                }
                            }
                        }
                    });
                clicked
            })
            .inner;

        let input_rect = Rect::from_min_max(
            Pos2::new(rect.left(), rect.bottom() - INPUT_HEIGHT),
            rect.max,
        );
        let input_painter = ui.painter_at(input_rect);
        input_painter.rect_filled(input_rect, 0.0, input_surface());
        input_painter.line_segment(
            [input_rect.left_top(), input_rect.right_top()],
            Stroke::new(1.0_f32, palette::border()),
        );

        let mut submitted = false;
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(input_rect.shrink2(Vec2::new(10.0, 4.0))),
            |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        RichText::new(">")
                            .size(11.5)
                            .strong()
                            .color(palette::accent()),
                    );
                    let input_id = Id::new("nodcode_terminal_input");
                    if std::mem::take(&mut self.focus_input) {
                        ui.memory_mut(|memory| memory.request_focus(input_id));
                    }
                    let response = ui.add(
                        egui::TextEdit::singleline(&mut self.input)
                            .id(input_id)
                            .hint_text("Command")
                            .frame(false)
                            .desired_width(f32::INFINITY)
                            .font(FontId::monospace(11.5))
                            .text_color(palette::text()),
                    );
                    if response.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter))
                    {
                        submitted = true;
                    }
                });
            },
        );

        if submitted {
            let command = std::mem::take(&mut self.input);
            self.run_command(&command, root);
            self.focus_input = true;
            ui.ctx().request_repaint();
        }

        clicked
    }
}

/// Crisp build result pill: exact duration in milliseconds plus binary weight.
fn build_badge(ui: &mut egui::Ui, badge: &BuildBadge) {
    let text = if badge.bytes > 0 {
        format!(
            "{} ms · {}",
            fmt_num(badge.duration_ms),
            fmt_bytes(badge.bytes)
        )
    } else {
        format!("{} ms", fmt_num(badge.duration_ms))
    };
    let width = (18.0 + text.chars().count() as f32 * 5.6).min(180.0);
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(width, 16.0), Sense::hover());
    let accent = if badge.success {
        palette::accent()
    } else {
        palette::danger()
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(255), palette::tile());
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(255),
        Stroke::new(1.0_f32, accent),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(8.5),
        accent,
    );
    response.on_hover_text("Last build duration and compiled binary size");
}

/// Compact bordered text button used by the terminal header.
fn tool_button(ui: &mut egui::Ui, label: &str, width: f32, enabled: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 18.0), Sense::click());
    let hovered = enabled && response.hovered();
    let fill = if hovered {
        palette::tile_hover()
    } else {
        palette::tile()
    };
    let color = if !enabled {
        palette::text_dim()
    } else if hovered {
        palette::text()
    } else {
        palette::text_muted()
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(3), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(3),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(9.5),
        color,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if enabled {
        response
    } else {
        response.on_hover_text("No process is running")
    }
}

/// Builds the native build/run pipeline for one language.
fn pipeline(language: Language, path: &Path, root: &Path) -> Option<String> {
    let file = shell_quote(path);
    match language {
        Language::Rust => {
            if root.join("Cargo.toml").is_file() {
                Some("cargo run".to_owned())
            } else {
                Some(format!(
                    "rustc {file} -o /tmp/nodcode_out && /tmp/nodcode_out"
                ))
            }
        }
        Language::Cpp => Some(format!(
            "(clang++ -std=c++23 -O2 {file} -o /tmp/nodcode_out \
             || g++ -std=c++23 -O2 {file} -o /tmp/nodcode_out) && /tmp/nodcode_out"
        )),
        Language::C => Some(format!(
            "(clang -std=c17 -O2 {file} -o /tmp/nodcode_out \
             || gcc -std=c17 -O2 {file} -o /tmp/nodcode_out) && /tmp/nodcode_out"
        )),
        Language::Go => Some(format!("go run {file}")),
        Language::Python => Some(format!("python3 {file}")),
        Language::Kotlin => Some(format!(
            "kotlinc {file} -include-runtime -d /tmp/nodcode_kt.jar \
             && java -jar /tmp/nodcode_kt.jar"
        )),
        Language::Basic => Some(format!("fbc {file} -x /tmp/nodcode_out && /tmp/nodcode_out")),
        Language::TypeScript => {
            let stem = path
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("main");
            let compiled = shell_quote(&std::path::PathBuf::from(format!(
                "/tmp/nodcode_ts/{stem}.js"
            )));
            Some(format!(
                "if command -v bun >/dev/null 2>&1; then bun run {file}; \
                 elif command -v npx >/dev/null 2>&1; then npx tsx {file}; \
                 else tsc {file} --outDir /tmp/nodcode_ts && node {compiled}; fi"
            ))
        }
        Language::WebAssembly => {
            let stem = path
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("main");
            if root.join("index.html").is_file() {
                let output = shell_quote(&root.join(format!("{stem}.wasm")));
                Some(format!("wat2wasm {file} -o {output} && ls -lh {output}"))
            } else {
                Some(format!(
                    "wat2wasm {file} -o /tmp/nodcode_out.wasm && ls -lh /tmp/nodcode_out.wasm"
                ))
            }
        }
        Language::Assembly => {
            let is_nasm = path
                .extension()
                .and_then(|value| value.to_str())
                .map(|value| value.eq_ignore_ascii_case("asm"))
                .unwrap_or(false);
            if is_nasm {
                Some(format!(
                    "nasm -f elf64 {file} -o /tmp/nodcode_asm.o \
                     && ld /tmp/nodcode_asm.o -o /tmp/nodcode_asm && /tmp/nodcode_asm"
                ))
            } else {
                Some(format!("clang {file} -o /tmp/nodcode_s && /tmp/nodcode_s"))
            }
        }
        Language::Zig => Some(format!("zig run {file}")),
        Language::Lua => Some(format!("lua {file}")),
        Language::Shell => Some(format!("bash {file}")),
        _ => None,
    }
}

/// Candidate compiled binaries produced by one build pipeline.
fn pipeline_targets(language: Language, path: &Path, root: &Path) -> Vec<PathBuf> {
    match language {
        Language::Rust => {
            if root.join("Cargo.toml").is_file() {
                cargo_binary_targets(root)
            } else {
                vec![PathBuf::from("/tmp/nodcode_out")]
            }
        }
        Language::Cpp | Language::C => vec![PathBuf::from("/tmp/nodcode_out")],
        Language::Kotlin => vec![PathBuf::from("/tmp/nodcode_kt.jar")],
        Language::WebAssembly => {
            let stem = path
                .file_stem()
                .and_then(|value| value.to_str())
                .unwrap_or("main");
            vec![
                root.join(format!("{stem}.wasm")),
                PathBuf::from("/tmp/nodcode_out.wasm"),
            ]
        }
        Language::Assembly => vec![
            PathBuf::from("/tmp/nodcode_asm"),
            PathBuf::from("/tmp/nodcode_s"),
        ],
        _ => Vec::new(),
    }
}

/// Reads the package name from a Cargo manifest and maps its binary outputs.
fn cargo_binary_targets(root: &Path) -> Vec<PathBuf> {
    let Ok(text) = std::fs::read_to_string(root.join("Cargo.toml")) else {
        return Vec::new();
    };
    let mut name = None;
    for line in text.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("name") {
            let value = value.trim_start();
            if let Some(value) = value.strip_prefix('=') {
                let value = value.trim().trim_matches('"');
                if !value.is_empty() {
                    name = Some(value.to_owned());
                }
                break;
            }
        }
    }
    name.map(|name| {
        let target = root.join("target");
        vec![
            target.join("debug").join(&name),
            target.join("release").join(name),
        ]
    })
    .unwrap_or_default()
}

/// Single-quotes a path for the POSIX shell.
fn shell_quote(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut quoted = String::with_capacity(raw.len() + 2);
    quoted.push('\'');
    for c in raw.chars() {
        if c == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(c);
        }
    }
    quoted.push('\'');
    quoted
}

/// Extracts a `path:line:column` diagnostic target from one output row.
fn parse_location(text: &str) -> Option<(String, usize)> {
    for token in text.split_whitespace() {
        let token = token.trim_end_matches(|c: char| matches!(c, ':' | ',' | ')' | ']'));
        let parts: Vec<&str> = token.split(':').collect();
        if parts.len() < 3 {
            continue;
        }
        let count = parts.len();
        let Ok(line) = parts[count - 2].parse::<usize>() else {
            continue;
        };
        if parts[count - 1].parse::<usize>().is_err() {
            continue;
        }
        let file = parts[..count - 2].join(":");
        if file.is_empty() || !(file.contains('.') || file.contains('/')) {
            continue;
        }
        return Some((file, line.max(1)));
    }
    None
}
