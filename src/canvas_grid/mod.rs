// Infinite draggable 2D architecture canvas.
use std::collections::BTreeMap;
use std::path::Path;

use egui::{Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::modules::fmt_num::{fmt_bytes, fmt_num, fmt_zoom};
use crate::modules::fs_scanner::FileEntry;
use crate::modules::theme::palette;

/// Canvas tile size in canvas units at 100% zoom.
const TILE_SIZE: Vec2 = Vec2::new(230.0, 106.0);
/// Corner radius of file tiles.
const TILE_RADIUS: u8 = 16;
/// Spacing between auto-placed columns.
const GRID_STEP: Vec2 = Vec2::new(262.0, 140.0);
/// Auto-placement columns before a new row starts.
const AUTO_COLUMNS: usize = 5;
/// Spacing of the dotted background in canvas units.
const DOT_SPACING: f32 = 32.0;
/// Minimum zoom factor.
const MIN_ZOOM: f32 = 0.35;
/// Maximum zoom factor.
const MAX_ZOOM: f32 = 2.5;
/// Multiplicative step used by the toolbar zoom buttons.
const ZOOM_STEP: f32 = 1.2;
/// Toolbar button widths: "-", zoom readout, "+", "Reset", "Auto-Arrange", "+ File", "+ Block".
const TOOLBAR_WIDTHS: [f32; 7] = [36.0, 64.0, 36.0, 60.0, 112.0, 62.0, 70.0];
/// Toolbar pill height.
const TOOLBAR_HEIGHT: f32 = 36.0;
/// Gap between toolbar controls.
const TOOLBAR_GAP: f32 = 4.0;
/// Inner padding of the toolbar pill.
const TOOLBAR_PAD: f32 = 6.0;
/// Distance between the toolbar and the bottom edge of the canvas.
const TOOLBAR_BOTTOM: f32 = 20.0;
/// Group block corner radius.
const BLOCK_RADIUS: u8 = 18;
/// Group block header height in canvas units.
const BLOCK_HEADER: f32 = 32.0;
/// Minimum group block size in canvas units.
const BLOCK_MIN: Vec2 = Vec2::new(180.0, 130.0);
/// Group block fill (#1B1C22, translucent).
const BLOCK_FILL_RGB: (u8, u8, u8) = (0x1B, 0x1C, 0x22);
/// Group block fill alpha.
const BLOCK_FILL_ALPHA: u8 = 170;
/// Resting group block border.
const BLOCK_LINE: Color32 = Color32::from_rgb(0x2C, 0x2E, 0x36);

/// Canvas background.
const CANVAS_BG: Color32 = Color32::from_rgb(0x11, 0x12, 0x14);
/// Tile surface.
const TILE_FILL: Color32 = Color32::from_rgb(0x1E, 0x20, 0x26);
/// Tile surface while hovered or dragged.
const TILE_FILL_ACTIVE: Color32 = Color32::from_rgb(0x26, 0x28, 0x2F);
/// Hover and drag border.
const BORDER_ACCENT: Color32 = Color32::from_rgb(0xA8, 0xC7, 0xFA);
/// Floating toolbar surface.
const TOOLBAR_FILL: Color32 = Color32::from_rgb(0x1B, 0x1C, 0x20);
/// Toolbar button hover surface.
const TOOLBAR_HOVER: Color32 = Color32::from_rgb(0x2C, 0x2E, 0x33);
/// Soft drop shadow under every tile.
const TILE_SHADOW: egui::Shadow = egui::Shadow {
    offset: [0, 6],
    blur: 18,
    spread: 0,
    color: Color32::from_black_alpha(110),
};

#[derive(serde::Serialize, serde::Deserialize)]
struct LayoutFile {
    #[serde(default)]
    positions: BTreeMap<String, [f32; 2]>,
    #[serde(default)]
    blocks: Vec<Block>,
}

/// Persisted, draggable architecture group block.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Block {
    pub id: String,
    pub title: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// What one frame of canvas interaction asks the app to do.
#[derive(Default)]
pub struct CanvasOutcome {
    /// File opened by double-click.
    pub open: Option<std::path::PathBuf>,
    /// Relative path of a file to create on disk.
    pub create_file: Option<String>,
    /// Old and new relative path of a file to rename on disk.
    pub rename_file: Option<(String, String)>,
}

/// Item selected for renaming.
enum RenameTarget {
    Block(usize),
    File(String),
}

/// Inline rename modal state.
struct RenameState {
    target: RenameTarget,
    buffer: String,
}

/// Persistent canvas state.
pub struct CanvasState {
    pub pan: Vec2,
    pub zoom: f32,
    pub positions: BTreeMap<String, Pos2>,
    pub blocks: Vec<Block>,
    pub loaded_root: Option<std::path::PathBuf>,
    pub dirty: bool,
    /// Last root seen by `load`, used when `loaded_root` was not set.
    last_root: Option<std::path::PathBuf>,
    /// Tile highlighted by the last single click.
    selected: Option<String>,
    /// Block currently being dragged.
    drag_block: Option<usize>,
    /// File tiles carried by the dragged block.
    drag_members: Vec<String>,
    /// Rename modal state.
    rename: Option<RenameState>,
    /// "+ File" modal buffer.
    file_new: Option<String>,
    /// Monotonic block id counter.
    block_seq: u32,
}

impl Default for CanvasState {
    fn default() -> Self {
        Self {
            pan: Vec2::ZERO,
            zoom: 1.0,
            positions: BTreeMap::new(),
            blocks: Vec::new(),
            loaded_root: None,
            dirty: false,
            last_root: None,
            selected: None,
            drag_block: None,
            drag_members: Vec::new(),
            rename: None,
            file_new: None,
            block_seq: 0,
        }
    }
}

impl CanvasState {
    /// Loads persisted tile coordinates and group blocks.
    pub fn load(&mut self, root: &Path) {
        self.positions.clear();
        self.blocks.clear();
        self.loaded_root = Some(root.to_path_buf());
        self.last_root = Some(root.to_path_buf());
        self.dirty = false;

        let path = root.join(".nodcode").join("layout.json");
        let Ok(raw) = std::fs::read_to_string(path) else {
            return;
        };
        let Ok(layout) = serde_json::from_str::<LayoutFile>(&raw) else {
            return;
        };
        for (rel, [x, y]) in layout.positions {
            self.positions.insert(rel, Pos2::new(x, y));
        }
        self.block_seq = layout.blocks.len() as u32;
        self.blocks = layout.blocks;
    }

    /// Saves tile coordinates and group blocks.
    pub fn save(&self, root: &Path) {
        let mut positions = BTreeMap::new();
        for (rel, pos) in &self.positions {
            positions.insert(rel.clone(), [pos.x, pos.y]);
        }
        let layout = LayoutFile {
            positions,
            blocks: self.blocks.clone(),
        };
        let Ok(json) = serde_json::to_string_pretty(&layout) else {
            return;
        };
        let dir = root.join(".nodcode");
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let _ = std::fs::write(dir.join("layout.json"), json);
    }

    /// Adds and removes tiles to match the scanned files.
    pub fn sync(&mut self, files: &[FileEntry]) {
        let existing: std::collections::HashSet<&str> =
            files.iter().map(|file| file.rel.as_str()).collect();

        let before = self.positions.len();
        self.positions
            .retain(|rel, _| existing.contains(rel.as_str()));
        if self.positions.len() != before {
            self.dirty = true;
        }

        for file in files {
            if self.positions.contains_key(&file.rel) {
                continue;
            }
            let index = self.positions.len();
            let position = self.free_slot(index);
            self.positions.insert(file.rel.clone(), position);
            self.dirty = true;
        }
    }

    /// Finds a grid slot that does not overlap an existing tile.
    fn free_slot(&self, start: usize) -> Pos2 {
        let limit = start + self.positions.len() + 4096;
        let mut index = start;
        loop {
            let column = index % AUTO_COLUMNS;
            let row = index / AUTO_COLUMNS;
            let candidate = Pos2::new(
                32.0 + column as f32 * GRID_STEP.x,
                32.0 + row as f32 * GRID_STEP.y,
            );
            let overlaps = self.positions.values().any(|other| {
                (other.x - candidate.x).abs() < TILE_SIZE.x
                    && (other.y - candidate.y).abs() < TILE_SIZE.y
            });
            if !overlaps || index >= limit {
                return candidate;
            }
            index += 1;
        }
    }

    /// Re-places every tile on a fresh grid in file order.
    fn auto_arrange(&mut self, files: &[FileEntry]) {
        self.positions.clear();
        self.sync(files);
        self.dirty = true;
    }

    /// Zooms by `factor` while keeping the world point under `anchor` fixed.
    fn zoom_at(&mut self, area: Rect, anchor: Pos2, factor: f32) {
        let world = (anchor - area.min - self.pan) / self.zoom;
        let zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if (zoom - self.zoom).abs() > f32::EPSILON {
            self.zoom = zoom;
            self.pan = anchor - area.min - world * zoom;
        }
    }

    /// Draws the canvas and reports file open, creation and rename intents.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        files: &[FileEntry],
        ctx: &egui::Context,
    ) -> CanvasOutcome {
        let mut outcome = CanvasOutcome::default();
        let area = ui.available_rect_before_wrap();
        if area.width() < 2.0 || area.height() < 2.0 {
            return outcome;
        }

        // Allocate the background first so tile widgets are hit-tested on top.
        let background = ui.allocate_rect(area, Sense::click_and_drag());

        // Zoom around the pointer with the wheel or a pinch gesture.
        let pointer = ctx.pointer_hover_pos().filter(|pos| area.contains(*pos));
        if let Some(anchor) = pointer {
            let (scroll_y, pinch) =
                ui.input(|input| (input.smooth_scroll_delta.y, input.zoom_delta()));
            let factor = if pinch != 1.0 && pinch > 0.0 {
                pinch
            } else if scroll_y.abs() > 0.01 {
                (scroll_y * 0.0022).exp()
            } else {
                1.0
            };
            if (factor - 1.0).abs() > f32::EPSILON {
                self.zoom_at(area, anchor, factor);
            }
        }

        // Pan by dragging empty space; tiles win hit-testing so they never pan.
        if background.dragged() {
            self.pan += background.drag_delta();
        }
        if background.clicked() {
            self.selected = None;
        }

        let painter = ui.painter_at(area);
        painter.rect_filled(area, 0, CANVAS_BG);

        // Dotted grid, culled to the visible area.
        let spacing = DOT_SPACING * self.zoom;
        if spacing >= 4.0 {
            let dot_radius = (1.1 * self.zoom).clamp(0.6, 1.6);
            let origin = area.min + self.pan;
            let mut x = origin.x + ((area.left() - origin.x) / spacing).floor() * spacing;
            while x <= area.right() {
                let mut y = origin.y + ((area.top() - origin.y) / spacing).floor() * spacing;
                while y <= area.bottom() {
                    painter.circle_filled(Pos2::new(x, y), dot_radius, palette::GRID_DOT);
                    y += spacing;
                }
                x += spacing;
            }
        }

        let mut hovered_tile = false;
        let mut dragging_tile = false;
        let mut hovered_block = false;

        // Group blocks sit behind file tiles.
        let mut index = 0;
        while index < self.blocks.len() {
            let block = self.blocks[index].clone();
            let world = Rect::from_min_size(
                Pos2::new(block.x, block.y),
                Vec2::new(block.w, block.h),
            );
            let rect = Rect::from_min_size(
                area.min + self.pan + world.min.to_vec2() * self.zoom,
                world.size() * self.zoom,
            );
            let header_height = (BLOCK_HEADER * self.zoom).clamp(20.0, BLOCK_HEADER);
            let header = Rect::from_min_size(
                rect.min,
                Vec2::new(rect.width(), header_height),
            );
            let response = ui.interact(
                header,
                egui::Id::new(("nodcode_block", block.id.as_str())),
                Sense::click_and_drag(),
            );

            if response.drag_started() {
                self.drag_block = Some(index);
                self.drag_members = self
                    .positions
                    .iter()
                    .filter(|(_, pos)| {
                        world.contains(**pos + TILE_SIZE * 0.5)
                    })
                    .map(|(rel, _)| rel.clone())
                    .collect();
            }
            if response.dragged() && self.drag_block == Some(index) {
                let delta = ui.input(|input| input.pointer.delta()) / self.zoom;
                self.blocks[index].x += delta.x;
                self.blocks[index].y += delta.y;
                for rel in &self.drag_members {
                    if let Some(pos) = self.positions.get_mut(rel) {
                        *pos += delta;
                    }
                }
                self.dirty = true;
            }
            if response.drag_stopped() {
                self.drag_block = None;
                self.drag_members.clear();
            }
            if response.secondary_clicked() || response.double_clicked() {
                self.rename = Some(RenameState {
                    target: RenameTarget::Block(index),
                    buffer: block.title.clone(),
                });
            }

            // Repaint at the updated geometry so drags feel immediate.
            let block = self.blocks[index].clone();
            let world = Rect::from_min_size(
                Pos2::new(block.x, block.y),
                Vec2::new(block.w, block.h),
            );
            let rect = Rect::from_min_size(
                area.min + self.pan + world.min.to_vec2() * self.zoom,
                world.size() * self.zoom,
            );
            let header_height = (BLOCK_HEADER * self.zoom).clamp(20.0, BLOCK_HEADER);
            let active = response.hovered() || response.dragged();
            if active {
                hovered_block = true;
            }

            painter.rect_filled(
                rect,
                CornerRadius::same(BLOCK_RADIUS),
                Color32::from_rgba_unmultiplied(
                    BLOCK_FILL_RGB.0,
                    BLOCK_FILL_RGB.1,
                    BLOCK_FILL_RGB.2,
                    BLOCK_FILL_ALPHA,
                ),
            );
            painter.rect_stroke(
                rect,
                CornerRadius::same(BLOCK_RADIUS),
                Stroke::new(
                    if active { 1.2_f32 } else { 1.0_f32 },
                    if active { BORDER_ACCENT } else { BLOCK_LINE },
                ),
                StrokeKind::Inside,
            );

            let pad = (14.0 * self.zoom).clamp(6.0, 16.0);
            painter.text(
                Pos2::new(rect.left() + pad, rect.top() + header_height * 0.5),
                egui::Align2::LEFT_CENTER,
                &block.title,
                FontId::proportional((13.0 * self.zoom).clamp(9.0, 14.0)),
                if active { palette::TEXT } else { palette::TEXT_MUTED },
            );

            // Bottom-right resize handle.
            let handle_size = (14.0 * self.zoom).clamp(9.0, 16.0);
            let handle = Rect::from_min_size(
                rect.max - Vec2::splat(handle_size),
                Vec2::splat(handle_size),
            );
            let resize = ui.interact(
                handle,
                egui::Id::new(("nodcode_block_resize", block.id.as_str())),
                Sense::drag(),
            );
            if resize.hovered() || resize.dragged() {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                hovered_block = true;
            }
            if resize.dragged() {
                let delta = ui.input(|input| input.pointer.delta()) / self.zoom;
                self.blocks[index].w = (self.blocks[index].w + delta.x).max(BLOCK_MIN.x);
                self.blocks[index].h = (self.blocks[index].h + delta.y).max(BLOCK_MIN.y);
                self.dirty = true;
            }
            painter.rect_filled(
                handle.shrink(handle_size * 0.28),
                CornerRadius::same(3),
                if resize.hovered() { BORDER_ACCENT } else { BLOCK_LINE },
            );

            index += 1;
        }

        for file in files {
            let Some(position) = self.positions.get(&file.rel).copied() else {
                continue;
            };
            let rect = tile_rect(area, self.pan, self.zoom, position);
            if !rect.intersects(area.expand(8.0)) {
                continue;
            }

            let response = ui.interact(
                rect,
                egui::Id::new(("nodcode_tile", file.rel.as_str())),
                Sense::click_and_drag(),
            );

            if response.dragged() {
                let delta = response.drag_delta() / self.zoom;
                if let Some(stored) = self.positions.get_mut(&file.rel) {
                    *stored += delta;
                    self.dirty = true;
                }
                dragging_tile = true;
            }
            if response.hovered() || response.dragged() {
                hovered_tile = true;
            }
            if response.clicked() {
                self.selected = Some(file.rel.clone());
            }
            if response.double_clicked() {
                self.selected = Some(file.rel.clone());
                outcome.open = Some(file.path.clone());
            }
            if response.secondary_clicked() {
                self.selected = Some(file.rel.clone());
                self.rename = Some(RenameState {
                    target: RenameTarget::File(file.rel.clone()),
                    buffer: file.rel.clone(),
                });
            }

            // Paint at the updated position so drags feel immediate.
            let position = self.positions.get(&file.rel).copied().unwrap_or(position);
            let rect = tile_rect(area, self.pan, self.zoom, position);
            let selected = self.selected.as_deref() == Some(file.rel.as_str());
            let active = response.hovered() || response.dragged();
            let fill = if active { TILE_FILL_ACTIVE } else { TILE_FILL };
            let radius = CornerRadius::same(TILE_RADIUS);

            painter.add(TILE_SHADOW.as_shape(rect, radius));
            painter.rect_filled(rect, radius, fill);
            if active || selected {
                painter.rect_stroke(
                    rect,
                    radius,
                    Stroke::new(1.5_f32, BORDER_ACCENT),
                    StrokeKind::Inside,
                );
            }

            if rect.height() > 40.0 && rect.width() > 60.0 {
                draw_tile_content(ui, &painter, rect, file, self.zoom);
            }
        }

        // Floating bottom-center toolbar.
        let actions = toolbar(ui, &painter, area, self.zoom);
        if actions.zoom_out {
            self.zoom_at(area, area.center(), 1.0 / ZOOM_STEP);
        }
        if actions.zoom_in {
            self.zoom_at(area, area.center(), ZOOM_STEP);
        }
        if actions.reset {
            self.zoom = 1.0;
            self.pan = Vec2::ZERO;
        }
        if actions.auto_arrange {
            self.auto_arrange(files);
        }
        if actions.new_block {
            self.add_block(area);
        }
        if actions.new_file {
            self.file_new = Some(String::new());
        }

        self.rename_modal(ctx, &mut outcome);
        self.file_modal(ctx, &mut outcome);

        if files.is_empty() && self.blocks.is_empty() {
            painter.text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                "No files to arrange",
                FontId::proportional(15.0),
                palette::TEXT_MUTED,
            );
        }

        if dragging_tile || background.dragged() || self.drag_block.is_some() {
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if hovered_tile || hovered_block {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        } else if background.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::Grab);
        }

        // Persist the layout once the user releases a drag.
        let dragging = dragging_tile || background.dragged() || self.drag_block.is_some();
        if self.dirty && !dragging {
            if let Some(root) = self
                .loaded_root
                .clone()
                .or_else(|| self.last_root.clone())
            {
                self.save(&root);
                self.dirty = false;
            }
        }

        outcome
    }

    /// Adds a group block in the middle of the visible canvas.
    fn add_block(&mut self, area: Rect) {
        let size = Vec2::new(420.0, 260.0);
        let center = (area.center() - area.min - self.pan) / self.zoom;
        let world = center - size * 0.5;
        self.block_seq += 1;
        self.blocks.push(Block {
            id: format!("block-{}", self.block_seq),
            title: format!("Block {}", fmt_num(self.block_seq as u64)),
            x: world.x,
            y: world.y,
            w: size.x,
            h: size.y,
        });
        self.dirty = true;
    }

    /// Draws the compact rename modal and applies its result.
    fn rename_modal(&mut self, ctx: &egui::Context, outcome: &mut CanvasOutcome) {
        let Some(mut state) = self.rename.take() else {
            return;
        };
        let mut close = false;
        let mut submit = false;

        let frame = egui::Frame::new()
            .fill(TOOLBAR_FILL)
            .corner_radius(CornerRadius::same(16))
            .inner_margin(egui::Margin::same(16));
        egui::Window::new("nodcode_rename_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(320.0);
                ui.label(
                    egui::RichText::new("Rename")
                        .size(14.0)
                        .color(palette::TEXT),
                );
                ui.add_space(8.0);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut state.buffer)
                        .desired_width(f32::INFINITY)
                        .text_color(palette::TEXT),
                );
                if !response.has_focus() {
                    response.request_focus();
                }
                if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
                if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if modal_button(ui, "Rename", true).clicked() {
                            submit = true;
                        }
                        if modal_button(ui, "Cancel", false).clicked() {
                            close = true;
                        }
                    });
                });
            });

        if close {
            return;
        }

        if submit {
            let value = state.buffer.trim().to_string();
            if !value.is_empty() {
                match &state.target {
                    RenameTarget::Block(index) => {
                        if let Some(block) = self.blocks.get_mut(*index) {
                            block.title = value;
                            self.dirty = true;
                        }
                        return;
                    }
                    RenameTarget::File(old) => {
                        let normalized = value.replace('\\', "/");
                        if normalized != *old
                            && !normalized.starts_with('/')
                            && !normalized.contains("..")
                        {
                            outcome.rename_file = Some((old.clone(), normalized));
                            return;
                        }
                    }
                }
            }
        }

        self.rename = Some(state);
    }

    /// Draws the "+ File" modal and creates the requested relative path.
    fn file_modal(&mut self, ctx: &egui::Context, outcome: &mut CanvasOutcome) {
        let Some(mut buffer) = self.file_new.take() else {
            return;
        };
        let mut close = false;
        let mut submit = false;

        let frame = egui::Frame::new()
            .fill(TOOLBAR_FILL)
            .corner_radius(CornerRadius::same(16))
            .inner_margin(egui::Margin::same(16));
        egui::Window::new("nodcode_new_file_modal")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(340.0);
                ui.label(
                    egui::RichText::new("New File")
                        .size(14.0)
                        .color(palette::TEXT),
                );
                ui.add_space(8.0);
                let response = ui.add(
                    egui::TextEdit::singleline(&mut buffer)
                        .hint_text("src/ui.rs")
                        .desired_width(f32::INFINITY)
                        .text_color(palette::TEXT),
                );
                if !response.has_focus() {
                    response.request_focus();
                }
                if ui.input(|input| input.key_pressed(egui::Key::Enter)) {
                    submit = true;
                }
                if ui.input(|input| input.key_pressed(egui::Key::Escape)) {
                    close = true;
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if modal_button(ui, "Create", true).clicked() {
                            submit = true;
                        }
                        if modal_button(ui, "Cancel", false).clicked() {
                            close = true;
                        }
                    });
                });
            });

        if close {
            return;
        }

        if submit {
            let value = buffer.trim().replace('\\', "/");
            if !value.is_empty() && !value.starts_with('/') && !value.contains("..") {
                outcome.create_file = Some(value);
                return;
            }
        }

        self.file_new = Some(buffer);
    }
}

/// Compact accent button shared by the canvas modals.
fn modal_button(ui: &mut egui::Ui, label: &str, accent: bool) -> egui::Response {
    let (fill, color) = if accent {
        (palette::ACCENT_DEEP, palette::ACCENT)
    } else {
        (TOOLBAR_HOVER, palette::TEXT_MUTED)
    };
    ui.add(
        egui::Button::new(egui::RichText::new(label).size(12.5).color(color))
            .fill(fill)
            .corner_radius(CornerRadius::same(palette::RADIUS_PILL))
            .min_size(Vec2::new(0.0, 28.0)),
    )
}

/// Button presses produced by the floating toolbar in one frame.
#[derive(Default)]
struct ToolbarActions {
    zoom_out: bool,
    zoom_in: bool,
    reset: bool,
    auto_arrange: bool,
    new_file: bool,
    new_block: bool,
}

/// Draws the floating pill toolbar and reports which controls were pressed.
fn toolbar(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    area: Rect,
    zoom: f32,
) -> ToolbarActions {
    let mut actions = ToolbarActions::default();
    let bar = toolbar_bar_rect(area);
    painter.rect_filled(bar, palette::RADIUS_PILL, TOOLBAR_FILL);

    let mut x = bar.left() + TOOLBAR_PAD;
    for (index, width) in TOOLBAR_WIDTHS.iter().enumerate() {
        let rect = Rect::from_min_size(
            Pos2::new(x, bar.top()),
            Vec2::new(*width, TOOLBAR_HEIGHT),
        );
        x += width + TOOLBAR_GAP;

        // The zoom readout is informational only.
        if index == 1 {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                fmt_zoom(zoom),
                FontId::proportional(12.5),
                palette::ACCENT,
            );
            continue;
        }

        let (id, label) = match index {
            0 => ("nodcode_toolbar_out", "-"),
            2 => ("nodcode_toolbar_in", "+"),
            3 => ("nodcode_toolbar_reset", "Reset"),
            4 => ("nodcode_toolbar_arrange", "Auto-Arrange"),
            5 => ("nodcode_toolbar_file", "+ File"),
            _ => ("nodcode_toolbar_block", "+ Block"),
        };
        let response = ui.interact(rect, egui::Id::new(id), Sense::click());
        let accent = index >= 5;
        if accent {
            painter.rect_filled(rect, palette::RADIUS_PILL, palette::ACCENT_DEEP);
        }
        if response.hovered() {
            painter.rect_filled(rect, palette::RADIUS_PILL, TOOLBAR_HOVER);
        }
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            FontId::proportional(12.5),
            if accent { palette::ACCENT } else { palette::TEXT },
        );
        if response.clicked() {
            match index {
                0 => actions.zoom_out = true,
                2 => actions.zoom_in = true,
                3 => actions.reset = true,
                4 => actions.auto_arrange = true,
                5 => actions.new_file = true,
                _ => actions.new_block = true,
            }
        }
    }
    actions
}

/// Paints the language line, file name and "lines · size" line of one tile.
fn draw_tile_content(
    ui: &egui::Ui,
    painter: &egui::Painter,
    rect: Rect,
    file: &FileEntry,
    zoom: f32,
) {
    let pad = (14.0 * zoom).clamp(7.0, 16.0);
    let inner_width = (rect.width() - pad * 2.0).max(8.0);

    // Top row: colored dot and language name.
    let language_font = FontId::proportional((11.5 * zoom).clamp(8.0, 12.5));
    let language = elided(
        ui,
        &file.language.name(),
        language_font,
        palette::TEXT_MUTED,
        (inner_width - 12.0).max(8.0),
    );
    let language_height = language.size().y;
    let top = rect.top() + pad;
    painter.circle_filled(
        Pos2::new(rect.left() + pad + 4.0, top + language_height * 0.5),
        4.0,
        file.language.color(),
    );
    painter.galley(
        Pos2::new(rect.left() + pad + 12.0, top),
        language,
        palette::TEXT_MUTED,
    );

    // Bottom row: lines and size, anchored above the padding.
    let detail = elided(
        ui,
        &tile_detail(file),
        FontId::proportional((12.5 * zoom).clamp(8.0, 13.0)),
        palette::TEXT_MUTED,
        inner_width,
    );
    let detail_top = rect.bottom() - pad - detail.size().y;
    let detail_left = rect.left() + pad;
    painter.galley(Pos2::new(detail_left, detail_top), detail, palette::TEXT_MUTED);

    // Middle: the file name, vertically centred between the two rows.
    let name = elided(
        ui,
        &file.name,
        FontId::proportional((15.5 * zoom).clamp(9.0, 16.5)),
        palette::TEXT,
        inner_width,
    );
    let name_top = (top + language_height + detail_top) * 0.5 - name.size().y * 0.5;
    // egui's default font has no bold weight, so the name is painted twice with a
    // sub-pixel offset to thicken the strokes into a visibly bold 15.5 px title.
    let name_left = rect.left() + pad;
    painter.galley(
        Pos2::new(name_left, name_top),
        name.clone(),
        palette::TEXT,
    );
    painter.galley(
        Pos2::new(name_left + 0.6_f32, name_top),
        name,
        palette::TEXT,
    );
}

/// Bottom line of a tile: "lines · size", both grouped with `fmt_num`.
fn tile_detail(file: &FileEntry) -> String {
    format!(
        "{} lines · {}",
        fmt_num(file.lines),
        fmt_bytes(file.bytes)
    )
}

/// Floating toolbar pill, centred horizontally above the bottom edge of `area`.
fn toolbar_bar_rect(area: Rect) -> Rect {
    let gaps = TOOLBAR_GAP * (TOOLBAR_WIDTHS.len() as f32 - 1.0);
    let total = TOOLBAR_WIDTHS.iter().sum::<f32>() + gaps + TOOLBAR_PAD * 2.0;
    Rect::from_min_size(
        Pos2::new(
            area.center().x - total * 0.5,
            area.bottom() - TOOLBAR_BOTTOM - TOOLBAR_HEIGHT,
        ),
        Vec2::new(total, TOOLBAR_HEIGHT),
    )
}

/// Computes a tile rectangle for a canvas-space position.
fn tile_rect(area: Rect, pan: Vec2, zoom: f32, position: Pos2) -> Rect {
    Rect::from_min_size(
        area.min + pan + position.to_vec2() * zoom,
        TILE_SIZE * zoom,
    )
}

/// Lays out a single elided line of text.
fn elided(
    ui: &egui::Ui,
    text: &str,
    font: FontId,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap.max_width = max_width;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    ui.fonts(|fonts| fonts.layout_job(job))
}

#[cfg(test)]
mod tests {
    use super::{
        tile_detail, tile_rect, toolbar_bar_rect, Color32, FileEntry, Pos2, Rect, Vec2,
        BORDER_ACCENT, CANVAS_BG, TILE_FILL, TILE_RADIUS, TILE_SIZE, TOOLBAR_WIDTHS,
        TOOLBAR_HEIGHT, TOOLBAR_BOTTOM,
    };
    use crate::modules::storage::Language;
    use std::path::{Path, PathBuf};

    fn sample_file(lines: u64, bytes: u64) -> FileEntry {
        FileEntry {
            path: PathBuf::from("index.html"),
            rel: "index.html".to_string(),
            name: "index.html".to_string(),
            language: Language::from_path(Path::new("index.html")),
            bytes,
            lines,
            depth: 0,
        }
    }

    #[test]
    fn tile_is_230_by_106_at_full_zoom() {
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 800.0));
        let rect = tile_rect(area, Vec2::ZERO, 1.0, Pos2::new(40.0, 40.0));
        assert_eq!(rect.size(), Vec2::new(230.0, 106.0));
        assert_eq!(TILE_SIZE, Vec2::new(230.0, 106.0));
    }

    #[test]
    fn tile_scales_with_zoom() {
        let area = Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 800.0));
        let rect = tile_rect(area, Vec2::ZERO, 2.0, Pos2::ZERO);
        assert_eq!(rect.size(), Vec2::new(460.0, 212.0));
    }

    #[test]
    fn tile_radius_and_colours_match_spec() {
        assert_eq!(TILE_RADIUS, 16);
        assert_eq!(TILE_FILL, Color32::from_rgb(0x1E, 0x20, 0x26));
        assert_eq!(BORDER_ACCENT, Color32::from_rgb(0xA8, 0xC7, 0xFA));
    }

    #[test]
    fn canvas_background_is_subtle_dot_grid_colour() {
        assert_eq!(CANVAS_BG, Color32::from_rgb(0x11, 0x12, 0x14));
    }

    #[test]
    fn toolbar_is_a_bottom_centre_pill_with_seven_controls() {
        let area = Rect::from_min_size(Pos2::new(200.0, 100.0), Vec2::new(1000.0, 700.0));
        let bar = toolbar_bar_rect(area);
        assert_eq!(TOOLBAR_WIDTHS.len(), 7);
        assert_eq!(bar.height(), TOOLBAR_HEIGHT);
        assert!((bar.center().x - area.center().x).abs() < 0.01);
        assert!((bar.bottom() - (area.bottom() - TOOLBAR_BOTTOM)).abs() < 0.01);
        assert!(bar.width() < area.width());
    }

    #[test]
    fn tile_detail_is_grouped_lines_and_size() {
        let file = sample_file(1_048_576, 2_048);
        let text = tile_detail(&file);
        assert!(text.starts_with("1 048 576 lines · "), "got: {text}");
    }
}
