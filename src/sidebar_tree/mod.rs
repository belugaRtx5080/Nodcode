// Collapsible file manager tree.
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use egui::{Align2, Color32, FontId, RichText, Sense, Stroke};

use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::fs_scanner::ScanResult;
use crate::modules::storage::Language;
use crate::modules::theme::palette;

/// Clean sidebar surface.
const SIDEBAR_BG: Color32 = Color32::from_rgb(0x16, 0x17, 0x1B);
/// Height of one tree row.
const ROW_HEIGHT: f32 = 28.0;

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
}

impl Default for SidebarTree {
    fn default() -> Self {
        Self {
            open: true,
            expanded: HashSet::new(),
            width: 240.0,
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
        }
    }
}

impl SidebarTree {
    /// Draws the sidebar and returns a file opened by double-click.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        root: &Path,
        scan: &ScanResult,
    ) -> Option<PathBuf> {
        if !self.open {
            egui::SidePanel::left("nodcode_files_rail")
                .resizable(false)
                .exact_width(44.0)
                .frame(
                    egui::Frame::new()
                        .fill(SIDEBAR_BG)
                        .inner_margin(egui::Margin::same(6)),
                )
                .show(ctx, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(6.0);
                        let expand = egui::Button::new(RichText::new(">").size(14.0))
                            .frame(false)
                            .min_size(egui::vec2(28.0, 28.0));
                        if ui.add(expand).on_hover_text("Show files").clicked() {
                            self.open = true;
                        }
                    });
                });
            return None;
        }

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
            .width_range(180.0..=440.0)
            .frame(
                egui::Frame::new()
                    .fill(SIDEBAR_BG)
                    .inner_margin(egui::Margin::symmetric(8, 8)),
            )
            .show(ctx, |ui| -> Option<PathBuf> {
                let mut opened: Option<PathBuf> = None;

                ui.horizontal(|ui| {
                    let collapse = egui::Button::new(RichText::new("<").size(12.0))
                        .frame(false)
                        .min_size(egui::vec2(18.0, 18.0));
                    if ui
                        .add(collapse)
                        .on_hover_text("Collapse files")
                        .clicked()
                    {
                        self.open = false;
                    }
                    ui.add_space(2.0);
                    let name = root
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| root.display().to_string());
                    ui.label(RichText::new(name).color(palette::TEXT).size(13.0));
                });
                ui.add_space(2.0);

                // Pinned footer with the project summary.
                egui::TopBottomPanel::bottom("nodcode_files_footer")
                    .frame(
                        egui::Frame::new()
                            .fill(SIDEBAR_BG)
                            .inner_margin(egui::Margin::symmetric(8, 6)),
                    )
                    .show_inside(ui, |ui| {
                        summary_row(
                            ui,
                            "Total files",
                            fmt_num(scan.files.len() as u64),
                        );
                        summary_row(ui, "Total weight", fmt_bytes(scan.stats.bytes));
                    });

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let row_height = ROW_HEIGHT;
                        for &index in &visible {
                            let Some(row) = self.rows.get(index) else {
                                continue;
                            };
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), row_height),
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
                            let selected =
                                self.selected.as_deref() == Some(row.rel.as_str());

                            let painter = ui.painter();
                            if selected {
                                painter.rect_filled(
                                    rect,
                                    6.0,
                                    palette::accent_alpha(30),
                                );
                            } else if response.hovered() {
                                painter.rect_filled(rect, 6.0, palette::TILE);
                            }

                            let indent = 6.0 + row.depth as f32 * 12.0;
                            let center_y = rect.center().y;

                            if row.is_dir {
                                let expanded =
                                    self.expanded.contains(&row.rel);
                                let cx = rect.left() + indent + 4.0;
                                let points = if expanded {
                                    vec![
                                        egui::pos2(cx - 3.5, center_y - 2.0),
                                        egui::pos2(cx + 3.5, center_y - 2.0),
                                        egui::pos2(cx, center_y + 2.8),
                                    ]
                                } else {
                                    vec![
                                        egui::pos2(cx - 2.0, center_y - 3.5),
                                        egui::pos2(cx - 2.0, center_y + 3.5),
                                        egui::pos2(cx + 2.8, center_y),
                                    ]
                                };
                                painter.add(egui::Shape::convex_polygon(
                                    points,
                                    palette::TEXT_MUTED,
                                    Stroke::NONE,
                                ));

                                let text_x = rect.left() + indent + 14.0;
                                let max_width =
                                    (rect.right() - 8.0 - text_x).max(8.0);
                                let galley = elided_name(
                                    ui,
                                    &row.name,
                                    palette::TEXT_MUTED,
                                    max_width,
                                );
                                painter.galley(
                                    egui::pos2(
                                        text_x,
                                        center_y - galley.size().y * 0.5,
                                    ),
                                    galley,
                                    palette::TEXT_MUTED,
                                );
                            } else {
                                let dot = egui::pos2(
                                    rect.left() + indent + 5.0,
                                    center_y,
                                );
                                painter.circle_filled(
                                    dot,
                                    3.5,
                                    row.language.color(),
                                );

                                let text_x = rect.left() + indent + 16.0;
                                let weight_text = fmt_bytes(row.bytes);
                                painter.text(
                                    egui::pos2(rect.right() - 6.0, center_y),
                                    Align2::RIGHT_CENTER,
                                    weight_text,
                                    FontId::proportional(9.5),
                                    palette::TEXT_DIM,
                                );

                                let weight_lane = 62.0;
                                let max_width =
                                    (rect.right() - weight_lane - text_x).max(8.0);
                                let galley = elided_name(
                                    ui,
                                    &row.name,
                                    palette::TEXT,
                                    max_width,
                                );
                                let x = text_x;
                                let y = center_y - galley.size().y * 0.5;
                                painter.galley(
                                    egui::pos2(x, y),
                                    galley,
                                    palette::TEXT,
                                );
                            }

                            if response.double_clicked() {
                                if !row.is_dir {
                                    self.selected = Some(row.rel.clone());
                                    if let Some(file_index) = row.file_index {
                                        if let Some(file) = scan.files.get(file_index)
                                        {
                                            opened = Some(file.path.clone());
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
                                }
                            }
                        }
                    });

                opened
            });

        self.width = shown.response.rect.width();
        self.visible = visible;
        if target.is_some() {
            self.scroll_to = None;
        }
        shown.inner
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
        let mut dirs: Vec<String> = Vec::new();
        for (index, file) in scan.files.iter().enumerate() {
            let components: Vec<&str> = file.rel.split('/').collect();
            let dir_count = components.len().saturating_sub(1);
            let common = dirs
                .iter()
                .zip(components.iter())
                .take(dir_count)
                .take_while(|(a, b)| a.as_str() == **b)
                .count();
            dirs.truncate(common);

            for (depth, component) in components
                .iter()
                .enumerate()
                .take(dir_count)
                .skip(common)
            {
                dirs.push((*component).to_string());
                self.rows.push(TreeRow {
                    depth,
                    name: (*component).to_string(),
                    rel: dirs.join("/"),
                    is_dir: true,
                    language: Language::Other,
                    bytes: 0,
                    file_index: None,
                });
            }

            self.rows.push(TreeRow {
                depth: dir_count,
                name: file.name.clone(),
                rel: file.rel.clone(),
                is_dir: false,
                language: file.language,
                bytes: file.bytes,
                file_index: Some(index),
            });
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
        ui.label(RichText::new(caption).size(11.0).color(palette::TEXT_MUTED));
        ui.with_layout(
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.label(RichText::new(value).size(11.0).color(palette::TEXT));
            },
        );
    });
}

/// Lays out a single elided sidebar label.
fn elided_name(
    ui: &egui::Ui,
    name: &str,
    color: egui::Color32,
    max_width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(
        name.to_owned(),
        FontId::proportional(12.0),
        color,
    );
    job.wrap.max_width = max_width;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    ui.fonts(|fonts| fonts.layout_job(job))
}

#[cfg(test)]
mod tests {
    use super::{ROW_HEIGHT, SIDEBAR_BG};
    use egui::Color32;

    #[test]
    fn sidebar_rows_are_28_high_on_clean_surface() {
        assert_eq!(ROW_HEIGHT, 28.0);
        assert_eq!(SIDEBAR_BG, Color32::from_rgb(0x16, 0x17, 0x1B));
    }
}
