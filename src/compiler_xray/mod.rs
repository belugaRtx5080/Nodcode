// Compiler X-Ray: embedded live assembly/LLVM IR explorer and binary inspector.
//
// The facade owns the active tab, forwards the current editor file to the
// assembly compiler and the binary reader, and renders the shared segmented
// header. Compilation and parsing never touch the UI thread.
pub mod asm_view;
pub mod binary_inspect;

use std::path::{Path, PathBuf};

use egui::RichText;

use crate::modules::theme::palette;

use self::asm_view::{AsmMode, AsmPane};
use self::binary_inspect::BinaryPane;

/// Tabs offered by the X-Ray pane.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum XrayTab {
    /// Intel-syntax assembly emitted for the active source file.
    #[default]
    Assembly,
    /// LLVM IR emitted for the active source file.
    Ir,
    /// Pure-Rust section inspector for `.wasm` and ELF files.
    Binary,
}

impl XrayTab {
    fn label(self) -> &'static str {
        match self {
            XrayTab::Assembly => "ASM",
            XrayTab::Ir => "LLVM IR",
            XrayTab::Binary => "Binary",
        }
    }
}

/// Embedded Compiler Explorer and binary inspector state.
pub struct XrayState {
    pub tab: XrayTab,
    asm: AsmPane,
    binary: BinaryPane,
    source: Option<PathBuf>,
}

impl Default for XrayState {
    fn default() -> Self {
        Self::new()
    }
}

impl XrayState {
    pub fn new() -> Self {
        Self {
            tab: XrayTab::Assembly,
            asm: AsmPane::default(),
            binary: BinaryPane::default(),
            source: None,
        }
    }

    /// Marks the active source as stale after a save so the next frame
    /// recompiles the assembly in the background.
    pub fn invalidate(&mut self, path: &Path) {
        self.asm.invalidate(path);
    }

    /// Advances any in-flight compile. Returns true while a frame is needed.
    pub fn poll(&mut self) -> bool {
        self.asm.poll()
    }

    /// Draws the pane for the active editor file and cursor line.
    pub fn show(&mut self, ui: &mut egui::Ui, path: Option<&Path>, line: usize) {
        let changed = self.source.as_deref() != path;
        if changed {
            self.source = path.map(Path::to_path_buf);
            self.binary.set_path(path);
        }

        self.header(ui);

        ui.add_space(2.0);
        match self.tab {
            XrayTab::Assembly => self.asm.show(ui, line),
            XrayTab::Ir => self.asm.show(ui, line),
            XrayTab::Binary => self.binary.show(ui),
        }
    }

    /// Renders the tab strip, the source name and the recompile control.
    fn header(&mut self, ui: &mut egui::Ui) {
        let mut requested: Option<AsmMode> = None;
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            for tab in [XrayTab::Assembly, XrayTab::Ir, XrayTab::Binary] {
                let selected = self.tab == tab;
                let button = ui.selectable_label(
                    selected,
                    RichText::new(tab.label())
                        .size(10.5)
                        .color(if selected {
                            palette::text()
                        } else {
                            palette::text_muted()
                        }),
                );
                if button.clicked() {
                    self.tab = tab;
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(8.0);
                let compilable = matches!(self.tab, XrayTab::Assembly | XrayTab::Ir);
                if compilable {
                    let button = ui.add(
                        egui::Button::new(
                            RichText::new("Recompile")
                                .size(10.0)
                                .color(palette::text_muted()),
                        )
                        .fill(palette::tile()),
                    );
                    if button.clicked() {
                        requested = Some(match self.tab {
                            XrayTab::Ir => AsmMode::Ir,
                            _ => AsmMode::Assembly,
                        });
                    }
                }
                let name = self
                    .source
                    .as_ref()
                    .and_then(|path| path.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "No file".to_owned());
                ui.label(
                    RichText::new(name)
                        .size(10.0)
                        .color(palette::text_dim()),
                );
            });
        });

        if let Some(path) = self.source.clone() {
            match self.tab {
                XrayTab::Assembly => self.asm.ensure(&path, AsmMode::Assembly),
                XrayTab::Ir => self.asm.ensure(&path, AsmMode::Ir),
                XrayTab::Binary => {}
            }
            if let Some(mode) = requested {
                self.asm.force(&path, mode);
            }
        }
    }
}
