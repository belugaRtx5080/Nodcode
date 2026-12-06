// Collapsible NodCode-style file manager tree with inline creation.
use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use egui::{
    Align2, Color32, CornerRadius, FontId, Margin, Pos2, RichText, Sense, Stroke, StrokeKind, Vec2,
};

use crate::modules::animations::{self, Transition};
use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::fs_scanner::ScanResult;
use crate::modules::storage::Language;
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::palette;

/// Height of one tree row.
const ROW_HEIGHT: f32 = 24.0;
/// Speed of the hover and selection glows.
const GLOW_SPEED: f32 = 22.0;

/// A request produced by the inline New File / New Folder form.
#[derive(Clone, Debug)]
pub struct CreateRequest {
    pub rel: String,
    pub folder: bool,
    pub starter: bool,
}

/// Everything the sidebar asks the app to do after one frame.
#[derive(Default)]
pub struct SidebarAction {
    pub open: Option<PathBuf>,
    pub create: Option<CreateRequest>,
}

/// Whether the inline form creates a file or a folder.
#[derive(Clone, Copy, PartialEq, Eq)]
enum NewKind {
    File,
    Folder,
}

/// One flattened tree row, cached until the scan identity changes.
struct TreeRow {
    depth: usize,
    name: String,
    rel: String,
    is_dir: bool,
    language: Language,
    bytes: u64,
    file_index: Option<usize>,
}

/// Persistent sidebar state.
pub struct SidebarTree {
    pub open: bool,
    pub expanded: HashSet<String>,
    pub width: f32,
    pub scroll_to: Option<String>,
    rows: Vec<TreeRow>,
    open_stack: Vec<bool>,
    visible: Vec<usize>,
    selected: Option<String>,
    cache_root: Option<PathBuf>,
    cache_len: usize,
    cache_bytes: u64,
    cache_first: Option<String>,
    cache_last: Option<String>,
    hover_glow: Transition,
    selected_glow: Transition,
    hover_row: Option<usize>,
    new_kind: Option<NewKind>,
    new_path: String,
    new_starter: bool,
    new_error: Option<String>,
    /// Directories created through the Explorer, including empty ones.
    extra_dirs: HashSet<String>,
}

impl Default for SidebarTree {
    fn default() -> Self {
        Self {
            open: true,
            expanded: HashSet::new(),
            width: 250.0,
            scroll_to: None,
            rows: Vec::new(),
            open_stack: Vec::new(),
            visible: Vec::new(),
            selected: None,
            cache_root: None,
            cache_len: 0,
            cache_bytes: 0,
            cache_first: None,
            cache_last: None,
            hover_glow: Transition::new(0.0, GLOW_SPEED),
            selected_glow: Transition::new(0.0, GLOW_SPEED),
            hover_row: None,
            new_kind: None,
            new_path: String::new(),
            new_starter: false,
            new_error: None,
            extra_dirs: HashSet::new(),
        }
    }
}

impl SidebarTree {
    /// Opens the inline New File form.
    pub fn begin_new_file(&mut self) {
        self.open = true;
        self.new_kind = Some(NewKind::File);
        self.new_path.clear();
        self.new_starter = false;
        self.new_error = None;
    }

    /// Opens the inline New Folder form.
    pub fn begin_new_folder(&mut self) {
        self.open = true;
        self.new_kind = Some(NewKind::Folder);
        self.new_path.clear();
        self.new_starter = false;
        self.new_error = None;
    }

    /// Remembers a folder created through the Explorer so empty folders show up.
    pub fn note_folder(&mut self, rel: String) {
        self.extra_dirs.insert(rel);
        self.cache_root = None;
    }

    /// Draws the sidebar and reports opened or created entries.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        scan: &ScanResult,
    ) -> SidebarAction {
        let mut action = SidebarAction::default();
        if !self.open {
            return action;
        }

        let dt = animations::dt(ctx);
        self.hover_glow
            .set(if self.hover_row.is_some() { 1.0 } else { 0.0 });
        self.selected_glow
            .set(if self.selected.is_some() { 1.0 } else { 0.0 });
        let mut animating = self.hover_glow.update(dt);
        animating |= self.selected_glow.update(dt);
        self.hover_row = None;

        self.ensure_rows(root, scan);

        // Expand every ancestor of a scroll target so its row becomes visible.
        let target = self.scroll_to.clone();
        if let Some(target) = &target {
            let is_dir = self
                .rows
                .iter()
                .any(|row| row.is_dir && row.rel == *target);
            let mut parts: Vec<&str> = target.split('/').collect();
            if !is_dir {
                parts.pop();
            }
            let mut prefix = String::new();
            for part in parts {
                if part.is_empty() {
                    continue;
                }
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(part);
                self.expanded.insert(prefix.clone());
            }
        }

        // Compute the visible row indices in one linear pass.
        let mut visible = std::mem::take(&mut self.visible);
        visible.clear();
        let mut open = std::mem::take(&mut self.open_stack);
        open.clear();
        for (index, row) in self.rows.iter().enumerate() {
            let is_visible = if row.depth == 0 {
                true
            } else {
                open.get(row.depth - 1).copied().unwrap_or(false)
            };
            if is_visible {
                visible.push(index);
            }
            if row.is_dir {
                if open.len() <= row.depth {
                    open.resize(row.depth + 1, false);
                }
                open.truncate(row.depth + 1);
                open[row.depth] = is_visible && self.expanded.contains(&row.rel);
            }
        }
        self.open_stack = open;

        let shown = egui::SidePanel::left("nodcode_files")
            .resizable(true)
            .default_width(self.width)
            .width_range(190.0..=460.0)
            .frame(
                egui::Frame::new()
                    .fill(palette::sidebar())
                    .stroke(Stroke::new(1.0_f32, palette::border()))
                    .inner_margin(Margin::symmetric(6, 8)),
            )
            .show(ctx, |ui| {
                self.header(ui, root);
                ui.add_space(2.0);

                if self.new_kind.is_some() {
                    self.creation_form(ui, &mut action);
                }

                // Pinned footer with the project summary.
                egui::TopBottomPanel::bottom("nodcode_files_footer")
                    .frame(
                        egui::Frame::new()
                            .fill(palette::sidebar())
                            .inner_margin(Margin::symmetric(6, 4)),
                    )
                    .show_inside(ui, |ui| {
                        summary_row(ui, "Files", fmt_num(scan.files.len() as u64));
                        summary_row(ui, "Weight", fmt_bytes(scan.stats.bytes));
                    });

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        for &index in &visible {
                            let Some(row) = self.rows.get(index) else {
                                continue;
                            };
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), ROW_HEIGHT),
                                Sense::hover(),
                            );
                            if target.as_deref() == Some(row.rel.as_str()) {
                                // Scroll before culling: the target is usually offscreen.
                                ui.scroll_to_rect(rect, Some(egui::Align::Center));
                            }
                            if !ui.is_rect_visible(rect) {
                                continue;
                            }

                            let response = ui.interact(
                                rect,
                                ui.id().with(("nodcode_tree_row", index)),
                                Sense::click(),
                            );
                            let selected = self.selected.as_deref() == Some(row.rel.as_str());
                            if response.hovered() {
                                self.hover_row = Some(index);
                            }

                            let painter = ui.painter();
                            if selected {
                                let alpha =
                                    (16.0 + 22.0 * self.selected_glow.value()) as u8;
                                painter.rect_filled(
                                    rect,
                                    CornerRadius::same(3),
                                    palette::accent_alpha(alpha),
                                );
                                painter.rect_filled(
                                    egui::Rect::from_min_size(
                                        rect.left_top() + egui::vec2(0.0, 3.0),
                                        egui::vec2(2.0, rect.height() - 6.0),
                                    ),
                                    CornerRadius::same(1),
                                    palette::accent(),
                                );
                            } else if response.hovered() {
                                painter.rect_filled(
                                    rect,
                                    CornerRadius::same(3),
                                    egui::Color32::from_rgba_unmultiplied(
                                        palette::tile_hover().r(),
                                        palette::tile_hover().g(),
                                        palette::tile_hover().b(),
                                        (self.hover_glow.value() * 255.0) as u8,
                                    ),
                                );
                            }

                            let indent = 4.0 + row.depth as f32 * 12.0;
                            let center_y = rect.center().y;

                            if row.is_dir {
                                let expanded = self.expanded.contains(&row.rel);
                                let cx = rect.left() + indent + 7.0;
                                let points = if expanded {
                                    vec![
                                        egui::pos2(cx - 3.5, center_y - 1.8),
                                        egui::pos2(cx + 3.5, center_y - 1.8),
                                        egui::pos2(cx, center_y + 2.6),
                                    ]
                                } else {
                                    vec![
                                        egui::pos2(cx - 1.8, center_y - 3.5),
                                        egui::pos2(cx - 1.8, center_y + 3.5),
                                        egui::pos2(cx + 2.6, center_y),
                                    ]
                                };
                                painter.add(egui::Shape::convex_polygon(
                                    points,
                                    if selected {
                                        palette::accent()
                                    } else {
                                        palette::text_muted()
                                    },
                                    Stroke::NONE,
                                ));

                                icons::paint(
                                    painter,
                                    egui::pos2(rect.left() + indent + 18.0, center_y),
                                    11.0,
                                    if selected {
                                        palette::accent()
                                    } else {
                                        palette::text_muted()
                                    },
                                    Icon::Folder,
                                );

                                let text_x = rect.left() + indent + 26.0;
                                let max_width = (rect.right() - 6.0 - text_x).max(8.0);
                                let galley = elided_name(
                                    ui,
                                    &row.name,
                                    if selected {
                                        palette::text()
                                    } else {
                                        palette::text_muted()
                                    },
                                    max_width,
                                );
                                let color = if selected {
                                    palette::text()
                                } else {
                                    palette::text_muted()
                                };
                                painter.galley(
                                    egui::pos2(
                                        text_x,
                                        center_y - galley.size().y * 0.5,
                                    ),
                                    galley,
                                    color,
                                );
                            } else {
                                let dot = egui::pos2(
                                    rect.left() + indent + 8.0,
                                    center_y,
                                );
                                painter.circle_filled(dot, 3.2, row.language.color());

                                let text_x = rect.left() + indent + 17.0;
                                let weight_text = fmt_bytes(row.bytes);
                                painter.text(
                                    egui::pos2(rect.right() - 4.0, center_y),
                                    Align2::RIGHT_CENTER,
                                    weight_text,
                                    FontId::proportional(9.0),
                                    palette::text_dim(),
                                );

                                let weight_lane = 58.0;
                                let max_width =
                                    (rect.right() - weight_lane - text_x).max(8.0);
                                let galley = elided_name(
                                    ui,
                                    &row.name,
                                    palette::text(),
                                    max_width,
                                );
                                painter.galley(
                                    egui::pos2(
                                        text_x,
                                        center_y - galley.size().y * 0.5,
                                    ),
                                    galley,
                                    palette::text(),
                                );
                            }

                            if response.double_clicked() {
                                if !row.is_dir {
                                    self.selected = Some(row.rel.clone());
                                    if let Some(file_index) = row.file_index {
                                        if let Some(file) = scan.files.get(file_index) {
                                            action.open = Some(file.path.clone());
                                        }
                                    }
                                }
                            } else if response.clicked() {
                                if row.is_dir {
                                    if !self.expanded.remove(&row.rel) {
                                        self.expanded.insert(row.rel.clone());
                                    }
                                } else {
                                    self.selected = Some(row.rel.clone());
                                    if let Some(file_index) = row.file_index {
                                        if let Some(file) = scan.files.get(file_index) {
                                            action.open = Some(file.path.clone());
                                        }
                                    }
                                }
                            }
                        }
                    });
            });

        self.width = shown.response.rect.width();
        self.visible = visible;
        if target.is_some() {
            self.scroll_to = None;
        }

        animations::repaint_while(
            ctx,
            animating || self.hover_glow.active() || self.selected_glow.active(),
        );
        action
    }

    /// Explorer title and the New File / New Folder header actions.
    fn header(&mut self, ui: &mut egui::Ui, root: &Path) {
        ui.horizontal(|ui| {
            let (rect, response) =
                ui.allocate_exact_size(egui::Vec2::splat(20.0), Sense::click());
            if response.hovered() {
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::same(3),
                    palette::tile_hover(),
                );
            }
            icons::paint(
                ui.painter(),
                rect.center(),
                12.0,
                palette::text_muted(),
                Icon::ChevronLeft,
            );
            if response.on_hover_text("Collapse Explorer").clicked() {
                self.open = false;
            }
            ui.add_space(2.0);
            ui.label(
                RichText::new("Explorer")
                    .size(10.5)
                    .strong()
                    .color(palette::text_muted()),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let name = root
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| root.display().to_string());
                ui.label(RichText::new(name).size(9.5).color(palette::text_dim()));
            });
        });

        ui.add_space(4.0);

        ui.horizontal(|ui| {
            let gap = ui.spacing().item_spacing.x;
            let width = ((ui.available_width() - gap) * 0.5).max(72.0);
            if side_action_button(ui, Icon::File, "New File", width).clicked() {
                self.begin_new_file();
            }
            if side_action_button(ui, Icon::Folder, "New Folder", width).clicked() {
                self.open = true;
                self.new_kind = Some(NewKind::Folder);
                self.new_path.clear();
                self.new_error = None;
            }
        });

        let (line, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 1.0),
            Sense::hover(),
        );
        ui.painter().rect_filled(line, 0.0, palette::border());
        ui.add_space(4.0);
    }

    /// Inline path + language form that creates an entry on disk immediately.
    fn creation_form(&mut self, ui: &mut egui::Ui, action: &mut SidebarAction) {
        let folder = self.new_kind == Some(NewKind::Folder);
        let title = if folder { "New Folder" } else { "New File" };
        let mut create_clicked = false;
        let mut cancel_clicked = false;

        egui::Frame::new()
            .fill(palette::tile())
            .stroke(Stroke::new(1.0_f32, palette::border()))
            .corner_radius(CornerRadius::same(palette::RADIUS_TILE))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(title)
                        .size(10.5)
                        .strong()
                        .color(palette::text()),
                );
                ui.add_space(4.0);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let edit_width = if folder {
                        ui.available_width()
                    } else {
                        (ui.available_width() - 88.0).max(90.0)
                    };
                    ui.add(
                        egui::TextEdit::singleline(&mut self.new_path)
                            .hint_text(if folder { "src/features" } else { "src/main.rs" })
                            .desired_width(edit_width)
                            .text_color(palette::text())
                            .font(FontId::proportional(11.0)),
                    );
                    if !folder {
                        language_pill(ui, Language::from_path(Path::new(self.new_path.trim())));
                    }
                });

                if !folder {
                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut self.new_starter,
                        RichText::new("Starter snippet")
                            .size(9.5)
                            .color(palette::text_muted()),
                    );
                }

                if let Some(error) = &self.new_error {
                    ui.add_space(3.0);
                    ui.label(
                        RichText::new(error)
                            .size(9.5)
                            .color(palette::danger()),
                    );
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if form_button(ui, "Cancel", false).clicked() {
                        cancel_clicked = true;
                    }
                    if form_button(ui, "Create", true).clicked() {
                        create_clicked = true;
                    }
                });
            });

        if cancel_clicked {
            self.new_kind = None;
            self.new_path.clear();
            self.new_error = None;
        }

        if create_clicked {
            match self.build_request() {
                Ok(request) => {
                    self.new_kind = None;
                    self.new_path.clear();
                    self.new_error = None;
                    action.create = Some(request);
                }
                Err(message) => self.new_error = Some(message.to_owned()),
            }
        }

        ui.add_space(6.0);
    }

    /// Validates the typed path and reports whether a starter snippet was requested.
    fn build_request(&self) -> Result<CreateRequest, &'static str> {
        let raw = self.new_path.trim();
        if raw.is_empty() {
            return Err("Enter a file or folder path");
        }
        if raw.starts_with('/') || raw.starts_with('\\') {
            return Err("Use a relative path inside the project");
        }

        let mut parts: Vec<&str> = Vec::new();
        for part in raw.split(['/', '\\']) {
            let part = part.trim();
            if part.is_empty() || part == "." {
                continue;
            }
            if part == ".." {
                return Err("Parent segments are not allowed");
            }
            parts.push(part);
        }
        if parts.is_empty() {
            return Err("Enter a file or folder path");
        }

        let folder = self.new_kind == Some(NewKind::Folder);
        let rel = parts.join("/");
        Ok(CreateRequest {
            rel,
            folder,
            starter: !folder && self.new_starter,
        })
    }

    /// Rebuilds the flattened tree when the scan identity changes.
    fn ensure_rows(&mut self, root: &Path, scan: &ScanResult) {
        let first = scan.files.first().map(|file| file.rel.as_str());
        let last = scan.files.last().map(|file| file.rel.as_str());
        let valid = self.cache_root.as_deref() == Some(root)
            && self.cache_len == scan.files.len()
            && self.cache_bytes == scan.stats.bytes
            && self.cache_first.as_deref() == first
            && self.cache_last.as_deref() == last;
        if valid {
            return;
        }

        self.rows.clear();

        // Collect every directory, including the ones created through the
        // Explorer while they are still empty.
        let mut dirs: BTreeSet<String> = BTreeSet::new();
        for file in &scan.files {
            let parts: Vec<&str> = file.rel.split('/').collect();
            let mut prefix = String::new();
            for part in parts.iter().take(parts.len().saturating_sub(1)) {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(part);
                dirs.insert(prefix.clone());
            }
        }
        for rel in &self.extra_dirs {
            if !root.join(rel).is_dir() {
                continue;
            }
            let mut prefix = String::new();
            for part in rel.split('/').filter(|part| !part.is_empty()) {
                if !prefix.is_empty() {
                    prefix.push('/');
                }
                prefix.push_str(part);
                dirs.insert(prefix.clone());
            }
        }

        // Merge directories and files into one lexicographic stream so parents
        // always precede their children.
        let mut entries: Vec<(String, Option<usize>)> =
            dirs.into_iter().map(|rel| (rel, None)).collect();
        entries.extend(
            scan.files
                .iter()
                .enumerate()
                .map(|(index, file)| (file.rel.clone(), Some(index))),
        );
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        for (rel, file_index) in entries {
            if let Some(index) = file_index {
                let file = &scan.files[index];
                self.rows.push(TreeRow {
                    depth: file.depth,
                    name: file.name.clone(),
                    rel,
                    is_dir: false,
                    language: file.language,
                    bytes: file.bytes,
                    file_index: Some(index),
                });
            } else {
                let depth = rel.matches('/').count();
                let name = rel
                    .rsplit('/')
                    .next()
                    .unwrap_or(rel.as_str())
                    .to_string();
                self.rows.push(TreeRow {
                    depth,
                    name,
                    rel,
                    is_dir: true,
                    language: Language::Other,
                    bytes: 0,
                    file_index: None,
                });
            }
        }

        // Open the first level so the tree is useful without extra clicks.
        if self.expanded.is_empty() {
            for row in &self.rows {
                if row.is_dir && row.depth == 0 {
                    self.expanded.insert(row.rel.clone());
                }
            }
        }

        self.cache_root = Some(root.to_path_buf());
        self.cache_len = scan.files.len();
        self.cache_bytes = scan.stats.bytes;
        self.cache_first = first.map(str::to_owned);
        self.cache_last = last.map(str::to_owned);
    }
}

/// One pinned footer line: muted caption on the left, value on the right.
fn summary_row(ui: &mut egui::Ui, caption: &str, value: String) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(caption).size(9.5).color(palette::text_dim()));
        ui.with_layout(
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.label(RichText::new(value).size(9.5).color(palette::text_muted()));
            },
        );
    });
}

/// One activity rail entry with an animated selection glow.
///
/// The rail lives in the app shell, but the chrome is painted here so the
/// sidebar module stays the single owner of left-edge navigation visuals.
pub fn rail_button(ui: &mut egui::Ui, icon: Icon, title: &str, glow: f32) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::Vec2::splat(38.0), Sense::click());
    let painter = ui.painter();

    if glow > 0.01 {
        painter.rect_filled(
            rect.shrink(3.0),
            CornerRadius::same(palette::RADIUS_TILE),
            egui::Color32::from_rgba_unmultiplied(
                palette::accent_deep().r(),
                palette::accent_deep().g(),
                palette::accent_deep().b(),
                (glow * 70.0) as u8,
            ),
        );
        let indicator = egui::Rect::from_min_size(
            egui::Pos2::new(rect.left(), rect.top() + 7.0),
            egui::Vec2::new(2.0, rect.height() - 14.0),
        );
        painter.rect_filled(
            indicator,
            CornerRadius::same(1),
            palette::accent_alpha((glow * 255.0) as u8),
        );
    } else if response.hovered() {
        painter.rect_filled(
            rect.shrink(3.0),
            CornerRadius::same(palette::RADIUS_TILE),
            palette::tile(),
        );
    }

    let color = if glow > 0.5 {
        palette::accent()
    } else if response.hovered() {
        palette::text()
    } else {
        palette::text_muted()
    };
    icons::paint(painter, rect.center(), 18.0, color, icon);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.on_hover_text(title)
}

/// Activity rail entry for NodHarness.
///
/// The entry is owned here so the AI spark node icon and its glow stay part of
/// the sidebar's left-edge navigation visuals.
pub fn harness_rail_button(ui: &mut egui::Ui, glow: f32) -> egui::Response {
    rail_button(ui, Icon::Harness, "NodHarness", glow)
}

/// Small icon + label button used by the Explorer header.
fn side_action_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    width: f32,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, 23.0), Sense::click());
    let fill = if response.hovered() {
        palette::tile_hover()
    } else {
        palette::tile()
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
        egui::pos2(rect.left() + 11.0, rect.center().y),
        10.0,
        if response.hovered() {
            palette::accent()
        } else {
            palette::text_muted()
        },
        icon,
    );
    ui.painter().text(
        egui::pos2(rect.left() + 20.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(10.0),
        if response.hovered() {
            palette::text()
        } else {
            palette::text_muted()
        },
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Small colored language pill shown beside the New File input.
fn language_pill(ui: &mut egui::Ui, language: Language) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(82.0, 22.0), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(palette::RADIUS_TILE), palette::tile());
    painter.rect_stroke(
        rect,
        CornerRadius::same(palette::RADIUS_TILE),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    painter.circle_filled(
        Pos2::new(rect.left() + 9.0, rect.center().y),
        3.2,
        language.color(),
    );
    painter.text(
        Pos2::new(rect.left() + 16.0, rect.center().y),
        Align2::LEFT_CENTER,
        language.name(),
        FontId::proportional(9.5),
        palette::text_muted(),
    );
}

/// Create / Cancel button used by the inline form.
fn form_button(ui: &mut egui::Ui, label: &str, accent: bool) -> egui::Response {
    let (fill, color) = if accent {
        (palette::accent_deep(), palette::text())
    } else {
        (palette::tile_hover(), palette::text_muted())
    };
    ui.add(
        egui::Button::new(RichText::new(label).size(10.5).color(color))
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, palette::border()))
            .corner_radius(CornerRadius::same(palette::RADIUS_TILE))
            .min_size(egui::vec2(58.0, 24.0)),
    )
}

/// Lays out a single elided sidebar label.
fn elided_name(
    ui: &egui::Ui,
    name: &str,
    color: Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        FontId::proportional(11.0),
        color,
    );
    job.wrap.max_width = max_width;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = None;
    ui.fonts(|fonts| fonts.layout_job(job))
}

#[cfg(test)]
mod tests {
    use super::ROW_HEIGHT;
    use crate::modules::theme::palette;

    #[test]
    fn sidebar_rows_are_24_high_on_explorer_surface() {
        assert_eq!(ROW_HEIGHT, 24.0);
        assert_eq!(palette::sidebar(), egui::Color32::from_rgb(0x10, 0x0F, 0x17));
    }
}
