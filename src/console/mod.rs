// Live console output panel.
use egui::{FontId, RichText, TextFormat};

use crate::modules::theme::palette;

/// Hard cap on the buffered rows so long preview sessions stay cheap.
const MAX_LINES: usize = 2_000;

/// Severity of one console line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Log,
    Info,
    Warn,
    Error,
}

/// One console entry.
#[derive(Clone, Debug)]
pub struct Line {
    pub level: Level,
    pub text: String,
}

/// Console buffer and view state.
#[derive(Default)]
pub struct ConsoleState {
    pub lines: Vec<Line>,
    pub open: bool,
    pub errors: u64,
    pub auto_scroll: bool,
}

impl ConsoleState {
    /// Appends a line.
    pub fn push(&mut self, level: Level, text: impl Into<String>) {
        if level == Level::Error {
            self.errors = self.errors.saturating_add(1);
        }
        self.lines.push(Line {
            level,
            text: text.into(),
        });
        if self.lines.len() > MAX_LINES {
            let excess = self.lines.len() - MAX_LINES;
            self.lines.drain(0..excess);
        }
        self.auto_scroll = true;
    }

    /// Clears the buffer.
    pub fn clear(&mut self) {
        self.lines.clear();
        self.errors = 0;
        self.auto_scroll = true;
    }

    /// Draws the console rows.
    pub fn ui(&mut self, ui: &mut egui::Ui) {
        if self.lines.is_empty() {
            ui.add_space(4.0);
            ui.label(
                RichText::new("No output")
                    .color(palette::text_dim())
                    .italics()
                    .size(12.0),
            );
            ui.add_space(4.0);
            return;
        }

        egui::ScrollArea::vertical()
            .id_salt("nodcode_console_rows")
            .stick_to_bottom(self.auto_scroll)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 3.0;
                let font = FontId::monospace(12.0);
                for line in &self.lines {
                    let dot_color = level_color(line.level);
                    let mut job = egui::text::LayoutJob::default();
                    job.wrap.max_width = ui.available_width().max(48.0);
                    job.wrap.break_anywhere = true;
                    job.append(
                        "| ",
                        0.0,
                        TextFormat {
                            font_id: font.clone(),
                            color: dot_color,
                            ..Default::default()
                        },
                    );
                    job.append(
                        &line.text,
                        0.0,
                        TextFormat {
                            font_id: font.clone(),
                            color: palette::text(),
                            ..Default::default()
                        },
                    );
                    ui.label(job);
                }
            });
    }
}

/// Color of the level dot.
fn level_color(level: Level) -> egui::Color32 {
    match level {
        Level::Log => palette::text_dim(),
        Level::Info => palette::accent(),
        Level::Warn => palette::warn(),
        Level::Error => palette::danger(),
    }
}
