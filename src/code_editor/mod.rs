// Dark code editor widget.
use std::path::{Path, PathBuf};

use egui::text::{CCursor, CCursorRange};
use egui::{Align, Align2, FontId, Layout, Pos2, Rect, RichText, Sense};

use crate::modules::fmt_num::fmt_num;
use crate::modules::fs_scanner;
use crate::modules::highlight;
use crate::modules::storage::Language;
use crate::modules::theme::palette;

/// Run button fill.
const RUN_FILL: egui::Color32 = egui::Color32::from_rgb(0x6C, 0x5C, 0xE7);
/// Run button fill while hovered.
const RUN_FILL_HOVER: egui::Color32 = egui::Color32::from_rgb(0x7E, 0x70, 0xF0);
/// Run button edge length.
const RUN_SIZE: f32 = 48.0;
/// Run button corner radius.
const RUN_RADIUS: u8 = 14;
/// Gap between the run button and the editor's bottom-right corner.
const RUN_MARGIN: f32 = 16.0;

/// Bottom-right anchor for the run button, sitting above the status bar.
fn run_button_rect(editor_rect: Rect) -> Rect {
    Rect::from_min_size(
        Pos2::new(
            editor_rect.right() - RUN_SIZE - RUN_MARGIN,
            editor_rect.bottom() - RUN_SIZE - RUN_MARGIN,
        ),
        egui::vec2(RUN_SIZE, RUN_SIZE),
    )
}

#[cfg(test)]
mod tests {
    use super::{run_button_rect, Pos2, Rect, RUN_MARGIN, RUN_RADIUS, RUN_SIZE};

    #[test]
    fn run_button_is_48_square_with_radius_14() {
        assert_eq!(RUN_SIZE, 48.0);
        assert_eq!(RUN_RADIUS, 14);
        let editor = Rect::from_min_size(Pos2::ZERO, egui::vec2(640.0, 400.0));
        let run = run_button_rect(editor);
        assert_eq!(run.size(), egui::vec2(48.0, 48.0));
    }

    #[test]
    fn run_button_is_anchored_bottom_right_above_status_bar() {
        // The editor pane ends where the status bar begins, so the button must stay above it.
        let editor = Rect::from_min_size(Pos2::new(10.0, 20.0), egui::vec2(640.0, 400.0));
        let run = run_button_rect(editor);
        assert!((run.right() - (editor.right() - RUN_MARGIN)).abs() < 0.01);
        assert!((run.bottom() - (editor.bottom() - RUN_MARGIN)).abs() < 0.01);
        assert!(run.bottom() <= editor.bottom());
    }
}

/// Actions requested by the editor UI.
#[derive(Default)]
pub struct EditorAction {
    pub run: bool,
    pub close: bool,
}

/// Editor state for the currently opened file.
pub struct CodeEditor {
    pub path: Option<PathBuf>,
    pub text: String,
    pub language: Language,
    pub dirty: bool,
    pub error: Option<String>,
    /// Clears the stored text cursor the next time the editor is shown.
    reset_cursor: bool,
}

impl Default for CodeEditor {
    fn default() -> Self {
        Self {
            path: None,
            text: String::new(),
            language: Language::Other,
            dirty: false,
            error: None,
            reset_cursor: false,
        }
    }
}

impl CodeEditor {
    /// Opens a file and loads its contents.
    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        match fs_scanner::load_file(path) {
            Ok(text) => {
                self.path = Some(path.to_path_buf());
                self.text = text;
                self.language = Language::from_path(path);
                self.dirty = false;
                self.error = None;
                self.reset_cursor = true;
                Ok(())
            }
            Err(error) => {
                self.error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Saves the current buffer.
    pub fn save(&mut self) -> Result<(), String> {
        let Some(path) = self.path.clone() else {
            let error = "No file is open".to_owned();
            self.error = Some(error.clone());
            return Err(error);
        };
        match std::fs::write(&path, &self.text) {
            Ok(()) => {
                self.dirty = false;
                self.error = None;
                Ok(())
            }
            Err(error) => {
                let message = format!("Could not save {}: {error}", path.display());
                self.error = Some(message.clone());
                Err(message)
            }
        }
    }

    /// True when a file is loaded.
    pub fn is_open(&self) -> bool {
        self.path.is_some()
    }

    /// Closes the current file.
    pub fn close(&mut self) {
        self.path = None;
        self.text.clear();
        self.language = Language::Other;
        self.dirty = false;
        self.error = None;
        self.reset_cursor = true;
    }

    /// Title shown in the editor header.
    pub fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_owned())
    }

    /// Draws the editor.
    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> EditorAction {
        let mut action = EditorAction::default();
        let text_id = egui::Id::new("nodcode_code_editor_text");
        let font_id = FontId::monospace(13.0);
        let row_height = ui.fonts(|fonts| fonts.row_height(&font_id));

        // Cmd/Ctrl+S saves the buffer.
        if ctx.input(|input| input.modifiers.command && input.key_pressed(egui::Key::S)) {
            let _ = self.save();
        }

        // Header: title, dirty dot, language, close pill.
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(self.title())
                    .color(palette::TEXT)
                    .size(14.0),
            );
            if self.dirty {
                ui.label(RichText::new("●").color(palette::ACCENT).size(9.0));
            }
            ui.label(
                RichText::new(self.language.name())
                    .color(palette::TEXT_MUTED)
                    .size(11.0),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let close = egui::Button::new(RichText::new("✕").size(11.0))
                    .frame(false)
                    .min_size(egui::vec2(20.0, 20.0));
                if ui.add(close).on_hover_text("Close file").clicked() {
                    action.close = true;
                }
            });
        });

        if let Some(error) = &self.error {
            ui.label(RichText::new(error).color(palette::DANGER).size(11.0));
        }

        // Load the persisted cursor; reset it when a new file was opened.
        let mut state = egui::text_edit::TextEditState::load(ctx, text_id).unwrap_or_default();
        if self.reset_cursor {
            state
                .cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(0))));
            state.clone().store(ctx, text_id);
            self.reset_cursor = false;
        }
        let cursor_index = state
            .cursor
            .char_range()
            .map(|range| range.primary.index)
            .unwrap_or_else(|| self.text.chars().count());

        // Quick-insert symbol pills.
        let mut insert: Option<&'static str> = None;
        ui.horizontal_wrapped(|ui| {
            for symbol in highlight::quick_symbols() {
                let button = egui::Button::new(
                    RichText::new(*symbol).monospace().size(12.0),
                )
                .fill(palette::TILE)
                .corner_radius(palette::RADIUS_PILL)
                .min_size(egui::vec2(24.0, 22.0));
                if ui.add(button).clicked() {
                    insert = Some(symbol);
                }
            }
        });
        if let Some(symbol) = insert {
            let byte_index = self
                .text
                .char_indices()
                .nth(cursor_index)
                .map(|(byte, _)| byte)
                .unwrap_or(self.text.len());
            self.text.insert_str(byte_index, symbol);
            let new_index = cursor_index + symbol.chars().count();
            state
                .cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(new_index))));
            state.clone().store(ctx, text_id);
            ctx.memory_mut(|memory| memory.request_focus(text_id));
            self.dirty = true;
        }

        let full = ui.available_rect_before_wrap();
        if full.height() < 40.0 || full.width() < 40.0 {
            return action;
        }
        let status_height = 26.0;
        let editor_height = (full.height() - status_height).max(60.0);
        let editor_rect =
            Rect::from_min_size(full.min, egui::vec2(full.width(), editor_height));
        let status_rect = Rect::from_min_size(
            Pos2::new(full.left(), full.top() + editor_height),
            egui::vec2(full.width(), status_height),
        );

        let line_count = self.text.split('\n').count().max(1);
        let mut cursor = (1usize, 1usize);

        ui.scope_builder(
            egui::UiBuilder::new().max_rect(editor_rect),
            |ui| {
                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            let digits = fmt_num(line_count as u64).chars().count();
                            let char_width =
                                ui.fonts(|fonts| fonts.glyph_width(&font_id, '0'));
                            let gutter_width = char_width * digits as f32 + 14.0;
                            let gutter_height = (line_count as f32 * row_height + 8.0)
                                .max(editor_height - 6.0);
                            let (gutter_rect, _) = ui.allocate_exact_size(
                                egui::vec2(gutter_width, gutter_height),
                                Sense::hover(),
                            );

                            // Paint only the line numbers inside the clip rect.
                            let top = gutter_rect.top() + 2.0;
                            let clip = ui.clip_rect();
                            let first = (((clip.top() - top) / row_height).floor())
                                .max(0.0) as usize;
                            let last = (((clip.bottom() - top) / row_height).ceil())
                                .max(0.0)
                                as usize
                                + 1;
                            let last = last.min(line_count);
                            let painter =
                                ui.painter_at(gutter_rect.intersect(clip));
                            for line in first..last {
                                let y = top
                                    + line as f32 * row_height
                                    + row_height * 0.5;
                                painter.text(
                                    Pos2::new(gutter_rect.right() - 6.0, y),
                                    Align2::RIGHT_CENTER,
                                    fmt_num((line + 1) as u64),
                                    font_id.clone(),
                                    palette::TEXT_DIM,
                                );
                            }

                            let language = self.language;
                            let mut layouter =
                                |ui: &egui::Ui, text: &str, _wrap_width: f32| {
                                    // Keep code on single visual rows so the gutter stays aligned;
                                    // the surrounding scroll area handles long lines.
                                    let job = highlight::layout_job(
                                        text,
                                        language,
                                        font_id.clone(),
                                        f32::INFINITY,
                                    );
                                    ui.fonts(|fonts| fonts.layout_job(job))
                                };

                            let output = egui::TextEdit::multiline(&mut self.text)
                                .id(text_id)
                                .font(font_id.clone())
                                .code_editor()
                                .frame(false)
                                .desired_width(f32::INFINITY)
                                .margin(egui::Margin::symmetric(8, 2))
                                .min_size(egui::vec2(
                                    0.0,
                                    (editor_height - 6.0).max(row_height * 3.0),
                                ))
                                .layouter(&mut layouter)
                                .show(ui);

                            if output.response.changed() {
                                self.dirty = true;
                            }
                            if let Some(range) = output.cursor_range {
                                cursor = highlight::line_of_offset(
                                    &self.text,
                                    range.primary.ccursor.index,
                                );
                            }
                        });
                    });
            },
        );

        // Bottom status bar.
        if let Some(saved) = egui::text_edit::TextEditState::load(ctx, text_id) {
            if let Some(range) = saved.cursor.char_range() {
                cursor = highlight::line_of_offset(&self.text, range.primary.index);
            }
        }
        let lines = self.text.split('\n').count().max(1);
        let chars = self.text.chars().count();
        let valid = highlight::balanced(&self.text);
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(status_rect),
            |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Line {}, Col {}",
                            fmt_num(cursor.0 as u64),
                            fmt_num(cursor.1 as u64)
                        ))
                        .size(11.0)
                        .color(palette::TEXT_MUTED),
                    );
                    ui.label(
                        RichText::new(format!("{} lines", fmt_num(lines as u64)))
                            .size(11.0)
                            .color(palette::TEXT_DIM),
                    );
                    ui.label(
                        RichText::new(format!("{} chars", fmt_num(chars as u64)))
                            .size(11.0)
                            .color(palette::TEXT_DIM),
                    );

                    let (badge_rect, _) = ui.allocate_exact_size(
                        egui::vec2(54.0, 16.0),
                        Sense::hover(),
                    );
                    let (badge_fill, badge_text) = if valid {
                        (palette::OK.linear_multiply(0.28), palette::OK)
                    } else {
                        (palette::DANGER.linear_multiply(0.28), palette::DANGER)
                    };
                    ui.painter().rect_filled(
                        badge_rect,
                        palette::RADIUS_PILL,
                        badge_fill,
                    );
                    ui.painter().text(
                        badge_rect.center(),
                        Align2::CENTER_CENTER,
                        if valid { "Valid" } else { "Invalid" },
                        FontId::proportional(10.0),
                        badge_text,
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(self.language.name())
                                .size(11.0)
                                .color(palette::TEXT_MUTED),
                        );
                    });
                });
            },
        );

        // Purple-blue run button anchored bottom-right of the editor pane,
        // directly above the status bar.
        if self.language.is_web() {
            let run_rect = run_button_rect(editor_rect);
            let response = ui.interact(
                run_rect,
                egui::Id::new("nodcode_editor_run"),
                Sense::click(),
            );
            let fill = if response.hovered() {
                RUN_FILL_HOVER
            } else {
                RUN_FILL
            };
            ui.painter()
                .rect_filled(run_rect, egui::CornerRadius::same(RUN_RADIUS), fill);
            ui.painter().text(
                run_rect.center(),
                Align2::CENTER_CENTER,
                "▶",
                FontId::proportional(20.0),
                egui::Color32::WHITE,
            );
            if response.clicked() {
                action.run = true;
            }
        }

        action
    }
}
