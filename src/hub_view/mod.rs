// Project overview: storage bar, examples and project grid.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use egui::{Align2, Color32, CornerRadius, FontId, Margin, RichText, Sense, Stroke, StrokeKind, Vec2};

use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::fs_scanner::{FileEntry, ScanResult, MAX_FILES};
use crate::modules::settings::Settings;
use crate::modules::storage::{Language, StorageStats};
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::palette;

pub mod examples;
pub mod storage_bar;

/// Maximum width of the centered home column.
const COLUMN_WIDTH: f32 = 1080.0;
/// Vertical spacing between top-level home sections.
const SECTION_SPACING: f32 = 20.0;
/// Project tile size.
const PROJECT_SIZE: Vec2 = Vec2::new(250.0, 96.0);
/// Summary card for one project folder.
#[derive(Clone, Debug)]
pub struct ProjectCard {
    pub name: String,
    pub path: PathBuf,
    pub stats: StorageStats,
    pub top: Language,
}

/// Running totals for one project folder.
#[derive(Default)]
struct ProjectGroup {
    stats: StorageStats,
    languages: std::collections::HashMap<Language, u64>,
}

impl ProjectGroup {
    fn add(&mut self, file: &FileEntry) {
        self.stats.files += 1;
        self.stats.lines += file.lines;
        self.stats.bytes += file.bytes;
        *self.languages.entry(file.language).or_insert(0) += file.bytes;
    }

    fn top_language(&self) -> Language {
        self.languages
            .iter()
            .max_by_key(|(_, bytes)| **bytes)
            .map(|(language, _)| *language)
            .unwrap_or_default()
    }
}

/// Groups scanned files into first-level project cards.
pub fn group_projects(root: &Path, files: &[FileEntry]) -> Vec<ProjectCard> {
    let mut groups: BTreeMap<String, ProjectGroup> = BTreeMap::new();
    let mut root_group = ProjectGroup::default();
    let mut has_root_files = false;

    for file in files {
        let group = match file.rel.split_once('/') {
            Some((dir, _)) if !dir.is_empty() => groups.entry(dir.to_string()).or_default(),
            _ => {
                has_root_files = true;
                &mut root_group
            }
        };
        group.add(file);
    }

    let mut cards: Vec<ProjectCard> = groups
        .into_iter()
        .map(|(name, group)| ProjectCard {
            path: root.join(&name),
            name,
            stats: group.stats,
            top: group.top_language(),
        })
        .collect();

    if cards.is_empty() && has_root_files {
        cards.push(ProjectCard {
            name: folder_name(root),
            path: root.to_path_buf(),
            stats: root_group.stats,
            top: root_group.top_language(),
        });
    }

    cards.sort_by_key(|card| std::cmp::Reverse(card.stats.bytes));
    cards
}

/// Starter files written into a new project.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Template {
    Web,
    TypeScript,
    WebAssembly,
    Assembly,
    Rust,
    Cpp,
    Zig,
    RustWasm,
    CppWasm,
    Embedded,
    Empty,
}

impl Template {
    fn all() -> [Template; 11] {
        [
            Template::Web,
            Template::TypeScript,
            Template::WebAssembly,
            Template::Assembly,
            Template::Rust,
            Template::Cpp,
            Template::Zig,
            Template::RustWasm,
            Template::CppWasm,
            Template::Embedded,
            Template::Empty,
        ]
    }

    fn label(&self) -> &'static str {
        match self {
            Template::Web => "Web (HTML/JS)",
            Template::TypeScript => "TypeScript",
            Template::WebAssembly => "WebAssembly",
            Template::Assembly => "Assembly (x86_64)",
            Template::Rust => "Rust",
            Template::Cpp => "C++",
            Template::Zig => "Zig",
            Template::RustWasm => "Rust -> Wasm App",
            Template::CppWasm => "C++ -> Wasm App",
            Template::Embedded => "Embedded RISC-V / ARM",
            Template::Empty => "Empty",
        }
    }

    fn files(&self) -> &'static [(&'static str, &'static str)] {
        const HTML: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"utf-8\">\n  <title>New Project</title>\n  <link rel=\"stylesheet\" href=\"style.css\">\n</head>\n<body>\n  <h1>Hello, NodCode</h1>\n  <script src=\"app.js\"></script>\n</body>\n</html>\n";
        const CSS: &str = "body {\n  margin: 0;\n  font-family: system-ui, sans-serif;\n  background: #131314;\n  color: #f2f3f5;\n}\n";
        const JS: &str = "console.log(\"Ready.\");\n";
        const TS: &str = "function greet(name: string): string {\n  return `Hello, ${name}!`;\n}\n\nconsole.log(greet(\"NodCode\"));\n";
        const TSCONFIG: &str = "{\n  \"compilerOptions\": {\n    \"target\": \"ES2022\",\n    \"module\": \"ESNext\",\n    \"strict\": true,\n    \"skipLibCheck\": true,\n    \"outDir\": \"dist\"\n  },\n  \"include\": [\"*.ts\"]\n}\n";
        const PACKAGE: &str = "{\n  \"name\": \"nodcode-typescript\",\n  \"private\": true,\n  \"version\": \"0.1.0\",\n  \"type\": \"module\"\n}\n";
        const WAT: &str = "(module\n  (func (export \"add\") (param $a i32) (param $b i32) (result i32)\n    local.get $a\n    local.get $b\n    i32.add)\n)\n";
        const WASM_HTML: &str = "<!doctype html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"utf-8\">\n  <title>WebAssembly Runner</title>\n  <style>\n    body {\n      margin: 0;\n      font-family: system-ui, sans-serif;\n      background: #131314;\n      color: #f2f3f5;\n    }\n    main { padding: 32px; }\n    output { font-size: 24px; color: #a78bfa; }\n  </style>\n</head>\n<body>\n  <main>\n    <h1>WebAssembly</h1>\n    <output id=\"result\">Loading math.wasm...</output>\n  </main>\n  <script>\n    WebAssembly.instantiateStreaming(fetch(\"math.wasm\"), {})\n      .then(({ instance }) => {\n        const sum = instance.exports.add(20, 22);\n        document.getElementById(\"result\").textContent = `add(20, 22) = ${sum}`;\n        console.log(\"add(20, 22) =\", sum);\n      })\n      .catch((error) => {\n        document.getElementById(\"result\").textContent = \"Build math.wat first: \" + error;\n        console.error(error);\n      });\n  </script>\n</body>\n</html>\n";
        const ASM: &str = "section .data\n    msg db \"Hello from NodCode ASM\", 10\n    len equ $ - msg\n\nsection .text\n    global _start\n\n_start:\n    mov rax, 1\n    mov rdi, 1\n    mov rsi, msg\n    mov rdx, len\n    syscall\n\n    mov rax, 60\n    xor rdi, rdi\n    syscall\n";
        const RUST: &str = "fn main() {\n    println!(\"Hello, NodCode\");\n}\n";
        const CPP: &str = "#include <iostream>\n\nint main() {\n    std::cout << \"Hello, NodCode\\n\";\n    return 0;\n}\n";
        const ZIG: &str = "const std = @import(\"std\");\n\npub fn main() void {\n    std.debug.print(\"Hello, NodCode\\n\", .{});\n}\n";
        const RUST_WASM: &str = r#"// Build: rustc --target wasm32-unknown-unknown -O --crate-type cdylib lib.rs -o app.wasm
#[no_mangle]
pub extern "C" fn add(a: i32, b: i32) -> i32 {
    a + b
}

#[no_mangle]
pub extern "C" fn fib(n: u32) -> u64 {
    let (mut a, mut b) = (0_u64, 1_u64);
    for _ in 0..n {
        let next = a + b;
        a = b;
        b = next;
    }
    a
}
"#;
        const RUST_WASM_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Rust WebAssembly</title>
  <style>
    body { margin: 0; font-family: system-ui, sans-serif; background: #131314; color: #f2f3f5; padding: 32px; }
    output { color: #a78bfa; font-size: 22px; }
  </style>
</head>
<body>
  <h1>Rust WebAssembly</h1>
  <output id="result">Loading app.wasm...</output>
  <script>
    WebAssembly.instantiateStreaming(fetch("app.wasm"), {})
      .then(({ instance }) => {
        const add = instance.exports.add(20, 22);
        const fib = instance.exports.fib(20);
        document.getElementById("result").textContent = `add(20, 22) = ${add} · fib(20) = ${fib}`;
      })
      .catch((error) => {
        document.getElementById("result").textContent = "Build app.wasm first: " + error;
      });
  </script>
</body>
</html>
"#;
        const CPP_WASM: &str = r#"// Build: clang++ --target=wasm32 -O3 -nostdlib -Wl,--no-entry -Wl,--export-all engine.cpp -o engine.wasm
extern "C" {

int add(int a, int b) {
    return a + b;
}

int fib(int n) {
    int a = 0;
    int b = 1;
    for (int i = 0; i < n; ++i) {
        int next = a + b;
        a = b;
        b = next;
    }
    return a;
}

}
"#;
        const CPP_WASM_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>C++ WebAssembly</title>
  <style>
    body { margin: 0; font-family: system-ui, sans-serif; background: #131314; color: #f2f3f5; padding: 32px; }
    output { color: #5c9cf5; font-size: 22px; }
  </style>
</head>
<body>
  <h1>C++ WebAssembly</h1>
  <output id="result">Loading engine.wasm...</output>
  <script>
    WebAssembly.instantiateStreaming(fetch("engine.wasm"), {})
      .then(({ instance }) => {
        const add = instance.exports.add(20, 22);
        const fib = instance.exports.fib(20);
        document.getElementById("result").textContent = `add(20, 22) = ${add} · fib(20) = ${fib}`;
      })
      .catch((error) => {
        document.getElementById("result").textContent = "Build engine.wasm first: " + error;
      });
  </script>
</body>
</html>
"#;
        const EMBEDDED_C: &str = r#"/* Bare-metal hello world for QEMU.
 * RISC-V virt: UART at 0x10000000, load address 0x80000000.
 * ARM virt: PL011 UART at 0x101f1000, load address 0x8000. */
#include <stdint.h>

#if defined(__riscv)
#define LOAD_ADDR 0x80000000UL
#define UART_ADDR 0x10000000UL
#else
#define LOAD_ADDR 0x00008000UL
#define UART_ADDR 0x101f1000UL
#endif

static void uart_putc(char c) {
#if defined(__riscv)
    *(volatile uint8_t *)UART_ADDR = (uint8_t)c;
#else
    *(volatile uint32_t *)UART_ADDR = (uint32_t)c;
#endif
}

static void uart_puts(const char *text) {
    while (*text) {
        uart_putc(*text++);
    }
}

void _start(void) {
    uart_puts("Hello from NodCode bare-metal\n");
    for (;;) {
        __asm__ volatile("nop");
    }
}
"#;
        const EMBEDDED_LD: &str = r#"/* Minimal linker script for a bare-metal kernel in QEMU. */
ENTRY(_start)

SECTIONS
{
    . = DEFINED(LOAD_ADDR) ? LOAD_ADDR : 0x80000000;
    .text : { *(.text*) }
    .rodata : { *(.rodata*) }
    .data : { *(.data*) }
    .bss : { *(.bss*) *(COMMON) }
}
"#;
        const EMBEDDED_MAKEFILE: &str = "ARCH ?= riscv\n\nifeq ($(ARCH),arm)\nCROSS   = arm-none-eabi-\nQEMU    = qemu-system-arm -M versatilepb -kernel kernel.elf\nLOAD    = 0x8000\nMARCH   =\nelse\nCROSS   = riscv64-linux-gnu-\nQEMU    = qemu-system-riscv64 -M virt -bios none -kernel kernel.elf\nLOAD    = 0x80000000\nMARCH   = -march=rv32imac -mabi=ilp32\nendif\n\nCC      = $(CROSS)gcc\nCFLAGS  = -O2 -ffreestanding -nostdlib -Wall -Wextra $(MARCH)\nLDFLAGS = -T linker.ld -nostdlib -Wl,--build-id=none -Wl,--defsym=LOAD_ADDR=$(LOAD)\n\nall: kernel.elf\n\nkernel.elf: main.c linker.ld\n\t$(CC) $(CFLAGS) main.c $(LDFLAGS) -o kernel.elf\n\nrun: kernel.elf\n\t$(QEMU)\n\nclean:\n\trm -f kernel.elf\n";
        match self {
            Template::Web => &[("index.html", HTML), ("style.css", CSS), ("app.js", JS)],
            Template::TypeScript => &[
                ("index.ts", TS),
                ("tsconfig.json", TSCONFIG),
                ("package.json", PACKAGE),
            ],
            Template::WebAssembly => &[("math.wat", WAT), ("index.html", WASM_HTML)],
            Template::Assembly => &[("main.asm", ASM)],
            Template::Rust => &[("main.rs", RUST)],
            Template::Cpp => &[("main.cpp", CPP)],
            Template::Zig => &[("main.zig", ZIG)],
            Template::RustWasm => &[("lib.rs", RUST_WASM), ("index.html", RUST_WASM_HTML)],
            Template::CppWasm => &[("engine.cpp", CPP_WASM), ("index.html", CPP_WASM_HTML)],
            Template::Embedded => &[
                ("main.c", EMBEDDED_C),
                ("linker.ld", EMBEDDED_LD),
                ("Makefile", EMBEDDED_MAKEFILE),
            ],
            Template::Empty => &[],
        }
    }
}

impl Default for Template {
    fn default() -> Self {
        Template::Web
    }
}

/// Persistent hub state.
#[derive(Default)]
pub struct HubState {
    pub bar: storage_bar::BarState,
    /// Text typed into the home search pill.
    search: String,
    projects: Vec<ProjectCard>,
    projects_key: Option<(PathBuf, usize, u64, u64)>,
    /// New project modal visibility.
    pub new_project_open: bool,
    /// Project name typed into the modal.
    pub project_name: String,
    /// Parent folder for the new project.
    pub project_dir: PathBuf,
    /// Selected starter template.
    pub template: Template,
    /// Inline modal error.
    pub project_error: Option<String>,
    /// Background folder picker for the modal.
    location_picker: Option<Receiver<Option<PathBuf>>>,
}

impl HubState {
    /// Opens the new project modal with a clean form.
    pub fn open_new_project(&mut self, default_dir: &Path) {
        self.new_project_open = true;
        self.project_name.clear();
        self.project_error = None;
        self.template = Template::Web;
        if self.project_dir.as_os_str().is_empty() {
            self.project_dir = default_dir.to_path_buf();
        }
    }
}

/// User intent produced by the hub.
#[derive(Default)]
pub struct HubAction {
    pub open_project: Option<PathBuf>,
    pub open_example: Option<&'static examples::Example>,
    pub open_settings: bool,
    pub pick_folder: bool,
    /// The floating action button was pressed.
    pub new_project: bool,
    /// A fresh project folder was created on disk and must be opened.
    pub create_project: Option<PathBuf>,
}

/// Draws the full home screen.
pub fn show(
    ui: &mut egui::Ui,
    state: &mut HubState,
    root: &Path,
    scan: &ScanResult,
    settings: &Settings,
    scanning: bool,
) -> HubAction {
    let mut action = HubAction::default();
    let folder = folder_name(root);

    // Project cards only change when the scan changes, so keep them between frames.
    let stale = match &state.projects_key {
        Some((cached_root, files, bytes, lines)) => {
            cached_root.as_path() != root
                || *files != scan.files.len()
                || *bytes != scan.stats.bytes
                || *lines != scan.stats.lines
        }
        None => true,
    };
    if stale {
        state.projects = group_projects(root, &scan.files);
        state.projects_key = Some((
            root.to_path_buf(),
            scan.files.len(),
            scan.stats.bytes,
            scan.stats.lines,
        ));
    }
    let projects = std::mem::take(&mut state.projects);
    let query = state.search.trim().to_lowercase();

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.set_max_width(COLUMN_WIDTH);
                ui.spacing_mut().item_spacing.y = SECTION_SPACING;
                ui.add_space(8.0);

                top_bar(ui, &mut state.search, &mut action);

                // The storage bar draws its own card, so it is not wrapped again.
                storage_bar::show(
                    ui,
                    &mut state.bar,
                    &scan.stats,
                    settings.storage_limit_bytes,
                    &scan.languages,
                    settings.animations,
                );
                if scan.truncated {
                    ui.label(
                        RichText::new(format!(
                            "Showing the first {} files",
                            fmt_num(MAX_FILES as u64)
                        ))
                        .size(11.0)
                        .color(palette::text_dim()),
                    );
                }
                if scanning {
                    progress_line(ui);
                }

                section_label(ui, "Quick Examples", None);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                    for example in examples::all() {
                        if examples::card(ui, example) {
                            action.open_example = Some(example);
                        }
                    }
                });

                let totals = format!(
                    "{} files  |  {} lines  |  {}",
                    fmt_num(scan.stats.files),
                    fmt_num(scan.stats.lines),
                    fmt_bytes(scan.stats.bytes)
                );
                section_label(ui, "Projects", Some(totals));

                let visible: Vec<&ProjectCard> = projects
                    .iter()
                    .filter(|project| {
                        query.is_empty() || project.name.to_lowercase().contains(&query)
                    })
                    .collect();

                if projects.is_empty() {
                    ui.label(
                        RichText::new("No files yet. Open a folder or start from an example.")
                            .size(13.0)
                            .color(palette::text_muted()),
                    );
                    if folder_pill(ui, &folder).clicked() {
                        action.pick_folder = true;
                    }
                } else if visible.is_empty() {
                    ui.label(
                        RichText::new("No projects match your search.")
                            .size(13.0)
                            .color(palette::text_muted()),
                    );
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                        for project in visible {
                            if project_card(ui, project) {
                                action.open_project = Some(project.path.clone());
                            }
                        }
                    });
                }

                ui.add_space(24.0);
            });
        });

    state.projects = projects;

    if state.project_dir.as_os_str().is_empty() {
        state.project_dir = root.to_path_buf();
    }

    let ctx = ui.ctx().clone();
    new_project_fab(&ctx, &mut action);
    new_project_modal(&ctx, state, &mut action);
    action
}

/// Floating "+ New Project" button anchored to the bottom-right corner.
fn new_project_fab(ctx: &egui::Context, action: &mut HubAction) {
    egui::Area::new(egui::Id::new("nodcode_new_project_fab"))
        .order(egui::Order::Foreground)
        .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-24.0, -24.0))
        .show(ctx, |ui| {
            let button = egui::Button::new(
                RichText::new("+ New Project")
                    .size(14.0)
                    .color(Color32::WHITE),
            )
            .fill(palette::run())
            .corner_radius(CornerRadius::same(palette::RADIUS_TILE))
            .min_size(Vec2::new(0.0, 42.0));
            let response = ui.add(button).on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.clicked() {
                action.new_project = true;
            }
        });
}

/// Draws the NodCode new project modal when open.
fn new_project_modal(ctx: &egui::Context, state: &mut HubState, action: &mut HubAction) {
    if !state.new_project_open {
        return;
    }

    if let Some(receiver) = state.location_picker.as_ref() {
        match receiver.try_recv() {
            Ok(Some(path)) => {
                state.project_dir = path;
                state.location_picker = None;
            }
            Ok(None) => state.location_picker = None,
            Err(TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(100)),
            Err(TryRecvError::Disconnected) => state.location_picker = None,
        }
    }

    let mut open = true;
    let mut create = false;
    let frame = egui::Frame::new()
        .fill(palette::card())
        .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .inner_margin(Margin::same(20));

    egui::Window::new("nodcode_new_project_modal")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(420.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("New Project")
                        .size(18.0)
                        .strong()
                        .color(palette::text()),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if hub_icon_button(ui, Icon::Close, 22.0).clicked() {
                        open = false;
                    }
                });
            });
            ui.add_space(14.0);

            ui.label(RichText::new("Project name").size(11.5).color(palette::text_muted()));
            ui.add_space(4.0);
            ui.add(
                egui::TextEdit::singleline(&mut state.project_name)
                    .hint_text("my-project")
                    .desired_width(f32::INFINITY)
                    .text_color(palette::text()),
            );
            ui.add_space(14.0);

            ui.label(
                RichText::new("Location on Disk")
                    .size(11.5)
                    .color(palette::text_muted()),
            );
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let path = state.project_dir.display().to_string();
                ui.add(
                    egui::Label::new(RichText::new(path).size(12.0).color(palette::text()))
                        .truncate(),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if modal_pill(ui, "Browse...", false).clicked()
                        && state.location_picker.is_none()
                    {
                        let (sender, receiver) = mpsc::channel();
                        std::thread::spawn(move || {
                            let picked = rfd::FileDialog::new().pick_folder();
                            let _ = sender.send(picked);
                        });
                        state.location_picker = Some(receiver);
                    }
                });
            });
            ui.add_space(14.0);

            ui.label(
                RichText::new("Starter template")
                    .size(11.5)
                    .color(palette::text_muted()),
            );
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for template in Template::all() {
                    let active = state.template == template;
                    if modal_pill(ui, template.label(), active).clicked() {
                        state.template = template;
                    }
                }
            });

            if let Some(error) = &state.project_error {
                ui.add_space(10.0);
                ui.label(RichText::new(error).size(11.5).color(palette::danger()));
            }

            ui.add_space(18.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if modal_pill(ui, "Create", true).clicked() {
                        create = true;
                    }
                    if modal_pill(ui, "Cancel", false).clicked() {
                        open = false;
                    }
                });
            });
        });

    if create {
        match create_project(state) {
            Ok(folder) => {
                state.new_project_open = false;
                state.project_error = None;
                action.create_project = Some(folder);
            }
            Err(error) => state.project_error = Some(error),
        }
    }
    state.new_project_open = state.new_project_open && open;
}

/// Writes the new project folder and starter files to disk.
fn create_project(state: &mut HubState) -> Result<PathBuf, String> {
    let name = state.project_name.trim();
    if name.is_empty() {
        return Err("Enter a project name".to_string());
    }
    if name.contains('/') || name.contains('\\') {
        return Err("Project name cannot contain path separators".to_string());
    }
    if state.project_dir.as_os_str().is_empty() {
        return Err("Pick a location on disk".to_string());
    }

    let folder = state.project_dir.join(name);
    std::fs::create_dir_all(&folder)
        .map_err(|error| format!("Could not create folder: {error}"))?;
    for (file, contents) in state.template.files() {
        std::fs::write(folder.join(file), contents)
            .map_err(|error| format!("Could not write {file}: {error}"))?;
    }
    Ok(folder)
}

/// Small modal button; `accent` fills it with the NodCode purple.
fn modal_pill(ui: &mut egui::Ui, label: &str, accent: bool) -> egui::Response {
    let (fill, color) = if accent {
        (palette::run(), Color32::WHITE)
    } else {
        (palette::tile(), palette::text())
    };
    ui.add(
        egui::Button::new(RichText::new(label).size(12.5).color(color))
            .fill(fill)
            .corner_radius(CornerRadius::same(palette::RADIUS_PILL))
            .min_size(Vec2::new(0.0, 30.0)),
    )
}

/// Top bar: wordmark, pill search and a vector settings button.
fn top_bar(ui: &mut egui::Ui, search: &mut String, action: &mut HubAction) {
    const BAR_HEIGHT: f32 = 38.0;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("NodCode")
                .size(21.0)
                .strong()
                .color(palette::text()),
        );

        // The search field takes every pixel left between the wordmark and the gear.
        let gap = ui.spacing().item_spacing.x;
        let search_width = (ui.available_width() - BAR_HEIGHT - gap).max(160.0);
        ui.allocate_ui_with_layout(
            Vec2::new(search_width, BAR_HEIGHT),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                egui::Frame::new()
                    .fill(palette::card())
                    .stroke(Stroke::new(1.0_f32, palette::border()))
                    .corner_radius(CornerRadius::same(palette::RADIUS_TILE))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(search_width - 24.0);
                        let (icon_rect, _) = ui.allocate_exact_size(
                            Vec2::splat(12.0),
                            Sense::hover(),
                        );
                        icons::paint(
                            ui.painter(),
                            icon_rect.center(),
                            11.0,
                            palette::text_dim(),
                            Icon::Search,
                        );
                        ui.add(
                            egui::TextEdit::singleline(search)
                                .frame(false)
                                .hint_text("Search projects")
                                .desired_width(f32::INFINITY)
                                .text_color(palette::text()),
                        );
                    });
            },
        );

        if hub_icon_button(ui, Icon::Gear, BAR_HEIGHT).clicked() {
            action.open_settings = true;
        }
    });
}

/// Small square vector button used by the hub chrome.
fn hub_icon_button(ui: &mut egui::Ui, icon: Icon, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let fill = if response.hovered() {
        palette::tile_hover()
    } else {
        palette::card()
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(palette::RADIUS_TILE), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(palette::RADIUS_TILE),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    icons::paint(
        ui.painter(),
        rect.center(),
        size * 0.55,
        if response.hovered() {
            palette::accent()
        } else {
            palette::text_muted()
        },
        icon,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Section caption with an optional muted detail on the right.
fn section_label(ui: &mut egui::Ui, title: &str, detail: Option<String>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(12.0).color(palette::text_dim()));
        if let Some(detail) = detail {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(detail).size(11.0).color(palette::text_muted()));
            });
        }
    });
}

/// Pill showing the current workspace folder.
fn folder_pill(ui: &mut egui::Ui, name: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(name).size(12.0).color(palette::accent()))
            .fill(palette::card())
            .corner_radius(palette::RADIUS_PILL)
            .min_size(Vec2::new(0.0, 28.0)),
    )
}

/// Thin indeterminate line shown while a scan is running.
fn progress_line(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 3.0), Sense::hover());
    let radius = CornerRadius::same(2);
    ui.painter().rect_filled(rect, radius, palette::tile());

    let phase = (ui.input(|input| input.time) as f32 * 0.6).fract();
    let width = rect.width() * 0.28;
    let left = rect.left() + (rect.width() - width) * phase;
    let segment = egui::Rect::from_min_size(
        egui::pos2(left, rect.top()),
        Vec2::new(width, rect.height()),
    );
    ui.painter()
        .rect_filled(segment, radius, palette::accent_alpha(150));
}

/// One clickable project tile.
fn project_card(ui: &mut egui::Ui, project: &ProjectCard) -> bool {
    let (rect, response) = ui.allocate_exact_size(PROJECT_SIZE, Sense::click());
    let hovered = response.hovered();
    let fill = if hovered { palette::tile_hover() } else { palette::card() };

    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, CornerRadius::same(palette::RADIUS_CARD), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(palette::RADIUS_CARD),
        Stroke::new(1.0_f32, if hovered { palette::accent_deep() } else { palette::border() }),
        StrokeKind::Inside,
    );

    let inner = rect.shrink2(Vec2::new(16.0, 14.0));
    painter.circle_filled(
        egui::pos2(inner.left() + 4.0, inner.top() + 9.0),
        4.0,
        project.top.color(),
    );
    painter.text(
        egui::pos2(inner.left() + 16.0, inner.top() + 1.0),
        Align2::LEFT_TOP,
        &project.name,
        FontId::proportional(15.5),
        palette::text(),
    );

    let summary = format!(
        "{} files  |  {} lines  |  {}",
        fmt_num(project.stats.files),
        fmt_num(project.stats.lines),
        fmt_bytes(project.stats.bytes)
    );
    painter.text(
        egui::pos2(inner.left(), rect.bottom() - 14.0),
        Align2::LEFT_BOTTOM,
        summary,
        FontId::proportional(11.5),
        palette::text_muted(),
    );

    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Folder display name with a sane fallback for roots.
fn folder_name(root: &Path) -> String {
    if let Some(name) = root
        .file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
    {
        return name.to_string();
    }
    std::env::current_dir()
        .ok()
        .and_then(|dir| {
            dir.file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| root.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::{palette, COLUMN_WIDTH, PROJECT_SIZE, SECTION_SPACING};
    use egui::Color32;

    #[test]
    fn home_column_is_1080_wide_with_20_spacing() {
        assert_eq!(COLUMN_WIDTH, 1080.0);
        assert_eq!(SECTION_SPACING, 20.0);
    }

    #[test]
    fn home_surfaces_match_spec() {
        assert_eq!(palette::card(), Color32::from_rgb(0x16, 0x15, 0x1F));
        assert_eq!(PROJECT_SIZE, egui::vec2(250.0, 96.0));
    }
}
