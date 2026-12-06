// Telemetry statistics.
//
// Two entry points live here:
//
// - `show` renders the compact summary inside the settings card.
// - `page` renders the Statistics workspace: a minimal KPI strip, the daily
//   stacked pill bar chart with its purple trend line, the per-file history and
//   diff tracker and the embedded browser runtime analytics.
//
// Every chart is painted with `egui::Painter` and every transition goes through
// `animations`, so motion looks the same on a 280 Hz display and on a 30 Hz one.
// Numbers always pass through `fmt_num`; the view never touches the disk.
use std::collections::HashMap;
use std::sync::Arc;

use egui::{
    Align2, Color32, CornerRadius, FontId, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    Vec2,
};

use crate::modules::animations::{self, Transition};
use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::palette;

use super::loader::{DayStat, FileHistory, FilePoint, RuntimeDay, RuntimeLog, Stats};
use super::sys_monitor::SystemMonitor;

/// Dashboard card corner radius.
const CARD_RADIUS: u8 = 16;
/// Rounded pill top of a chart column.
const PILL_TOP: u8 = 10;
/// Gap between two stacked segments.
const SEGMENT_GAP: f32 = 2.0;
/// Height of the main daily chart.
const DAILY_HEIGHT: f32 = 286.0;
/// Height of the per-file pill chart.
const FILE_HEIGHT: f32 = 124.0;
/// Height of the browser runtime pill chart.
const RUNTIME_HEIGHT: f32 = 124.0;
/// Maximum daily columns kept in the stacked chart.
const MAX_DAYS: usize = 40;
/// Maximum per-file snapshots rendered as pills.
const MAX_FILE_POINTS: usize = 18;
/// Browser sessions listed below the runtime chart.
const LOG_SESSIONS: usize = 24;
/// Minimum horizontal slot of one column, used to cap the visible count.
const MIN_SLOT: f32 = 46.0;
/// Runtime project colors, cycled in stable project order.
fn runtime_colors() -> [Color32; 6] {
    [
        palette::accent(),
        palette::ok(),
        palette::warn(),
        palette::danger(),
        Color32::from_rgb(0x38, 0xBD, 0xF8),
        Color32::from_rgb(0xC5, 0x8A, 0xF9),
    ]
}

/// One language segment of a daily stacked column.
struct Segment {
    /// Language name used for the color lookup and the legend.
    lang: &'static str,
    /// Lines written that day.
    lines: u64,
    /// Tracked bytes at the end of that day.
    bytes: u64,
}

/// One fully resolved daily column.
struct DayBar {
    /// Calendar date in `YYYY-MM-DD` form.
    date: String,
    /// Lines added that day.
    added: u64,
    /// Lines removed that day.
    removed: u64,
    /// Tracked line total at the end of the day.
    total_lines: u64,
    /// Tracked byte total at the end of the day.
    total_bytes: u64,
    /// Stacked language segments, largest first.
    segments: Vec<Segment>,
}

/// Cheap identity of the inputs behind the cached columns.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Signature {
    days: usize,
    files: usize,
    points: usize,
}

/// Cached daily columns; rebuilt only when a new snapshot lands.
struct DayCache {
    signature: Signature,
    bars: Vec<DayBar>,
    languages: Vec<&'static str>,
    top: u64,
}

/// Persistent state of the Statistics page.
pub struct StatsView {
    /// Page entrance progress.
    entered: Transition,
    /// Staggered column growth progress.
    bars: Transition,
    /// Hover glow of the daily chart.
    hover: Transition,
    /// Hover glow of a file timeline point.
    point_hover: Transition,
    /// Hover glow of the runtime chart.
    runtime_hover: Transition,
    /// Index of the expanded change inside the active file.
    diff_open: Option<usize>,
    /// Expand animation of the open diff.
    diff_anim: Transition,
    /// Selected file path.
    selected_file: Option<String>,
    /// Free-text log filter.
    log_query: String,
    /// Selected log project, `None` means every project.
    log_project: Option<String>,
    /// Hovered daily chart index.
    hover_day: Option<usize>,
    /// Hovered file timeline point.
    hover_point: Option<usize>,
    /// Hovered runtime chart index.
    hover_runtime: Option<usize>,
    /// Cached daily stacked columns.
    cache: Option<DayCache>,
}

impl Default for StatsView {
    fn default() -> Self {
        Self {
            entered: Transition::new(0.0, 12.0),
            bars: Transition::new(0.0, 9.0),
            hover: Transition::new(0.0, 22.0),
            point_hover: Transition::new(0.0, 22.0),
            runtime_hover: Transition::new(0.0, 22.0),
            diff_open: None,
            diff_anim: Transition::new(0.0, 18.0),
            selected_file: None,
            log_query: String::new(),
            log_project: None,
            hover_day: None,
            hover_point: None,
            hover_runtime: None,
            cache: None,
        }
    }
}

impl StatsView {
    /// Restarts the entrance animation when the Statistics tab becomes active.
    pub fn appear(&mut self) {
        self.entered.restart_from(0.0);
        self.bars.restart_from(0.0);
    }
}

/// Renders the full Statistics page in the main workspace pane.
pub fn page(
    ui: &mut egui::Ui,
    view: &mut StatsView,
    stats: &Stats,
    days: &[DayStat],
    files: &[FileHistory],
    runtime: &[RuntimeDay],
    logs: &[RuntimeLog],
    monitor: &SystemMonitor,
) {
    let ctx = ui.ctx().clone();
    let dt = animations::dt(&ctx);

    view.entered.set(1.0);
    let entering = view.entered.update(dt);
    view.bars.set(1.0);
    let growing = view.bars.update(dt);
    let hovering = view.hover.update(dt);
    let pointing = view.point_hover.update(dt);
    let runtime_glow = view.runtime_hover.update(dt);
    view.diff_anim
        .set(if view.diff_open.is_some() { 1.0 } else { 0.0 });
    let diffing = view.diff_anim.update(dt);

    let signature = Signature {
        days: days.len(),
        files: files.len(),
        points: files.iter().map(|file| file.points.len()).sum(),
    };
    if view.cache.as_ref().map(|cache| cache.signature) != Some(signature) {
        view.cache = Some(build_cache(signature, days, files));
    }

    egui::ScrollArea::vertical()
        .id_salt("nodcode_stats_page")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let content_width = (ui.available_width() - 24.0).max(300.0);
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    ui.set_width(content_width);

                    header(ui, stats, view.entered.value());
                    ui.add_space(14.0);
                    kpi_cards(ui, stats, view.entered.value());
                    ui.add_space(12.0);
                    system_section(ui, monitor);
                    ui.add_space(12.0);

                    let cache = view.cache.take();
                    if let Some(cache) = cache.as_ref() {
                        daily_card(ui, view, cache, stats);
                        ui.add_space(12.0);
                    }

                    let gap = 12.0;
                    let total = ui.available_width();
                    if total >= 820.0 {
                        let left = ((total - gap) * 0.56).max(300.0);
                        let right = (total - gap - left).max(260.0);
                        ui.spacing_mut().item_spacing.x = gap;
                        ui.horizontal_top(|ui| {
                            ui.allocate_ui_with_layout(
                                Vec2::new(left, 0.0),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_width(left);
                                    file_card(ui, view, files);
                                },
                            );
                            ui.allocate_ui_with_layout(
                                Vec2::new(right, 0.0),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    ui.set_width(right);
                                    runtime_card(ui, view, runtime, logs);
                                },
                            );
                        });
                    } else {
                        file_card(ui, view, files);
                        ui.add_space(gap);
                        runtime_card(ui, view, runtime, logs);
                    }

                    ui.add_space(14.0);
                    view.cache = cache;
                });
            });
        });

    animations::repaint_while(
        &ctx,
        entering
            || growing
            || hovering
            || pointing
            || runtime_glow
            || diffing
            || view.hover.active()
            || view.point_hover.active()
            || view.runtime_hover.active()
            || view.diff_anim.active(),
    );
}

/// Page heading with the vector chart mark and the project count.
fn header(ui: &mut egui::Ui, stats: &Stats, alpha: f32) {
    ui.horizontal(|ui| {
        let (mark, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
        icons::paint(
            ui.painter(),
            mark.center(),
            18.0,
            palette::accent(),
            Icon::Chart,
        );
        ui.add_space(2.0);
        ui.vertical(|ui| {
            ui.label(
                RichText::new("Statistics")
                    .size(16.5)
                    .strong()
                    .color(fade(palette::text(), alpha)),
            );
            ui.label(
                RichText::new("Code activity and browser runtime")
                    .size(9.5)
                    .color(fade(palette::text_dim(), alpha)),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{} projects", fmt_num(stats.projects)))
                    .size(9.0)
                    .color(palette::text_dim()),
            );
            ui.label(
                RichText::new("EXAMPLES EXCLUDED")
                    .size(8.5)
                    .strong()
                    .color(fade(palette::accent(), alpha)),
            );
        });
    });
}

/// Four minimal lifetime KPI cards.
fn kpi_cards(ui: &mut egui::Ui, stats: &Stats, alpha: f32) {
    let gap = 10.0;
    let width = ((ui.available_width() - gap * 3.0) / 4.0 - 30.0).max(112.0);
    let net = stats.lifetime_added as i64 - stats.lifetime_removed as i64;
    let net_text = if net >= 0 {
        format!("+{}", fmt_num(net.unsigned_abs()))
    } else {
        format!("-{}", fmt_num(net.unsigned_abs()))
    };
    let net_color = if net >= 0 { palette::ok() } else { palette::danger() };

    ui.spacing_mut().item_spacing.x = gap;
    ui.horizontal_wrapped(|ui| {
        kpi_card(
            ui,
            "Total Lines",
            &fmt_num(stats.lifetime_added),
            "written all-time",
            fade(palette::accent(), alpha),
            width,
        );
        kpi_card(
            ui,
            "Net Diff +/-",
            &net_text,
            &format!(
                "+{} / -{}",
                fmt_num(stats.lifetime_added),
                fmt_num(stats.lifetime_removed)
            ),
            fade(net_color, alpha),
            width,
        );
        kpi_card(
            ui,
            "Tracked Files",
            &fmt_num(stats.tracked_files),
            &format!("{} tracked lines", fmt_num(stats.tracked_lines)),
            fade(palette::accent(), alpha),
            width,
        );
        kpi_card(
            ui,
            "Browser Runtime",
            &fmt_duration(stats.preview_seconds),
            &format!("{} sessions", fmt_num(stats.sessions)),
            fade(palette::warn(), alpha),
            width,
        );
    });
}

/// One KPI card: caption, large value and a muted sub-line.
fn kpi_card(ui: &mut egui::Ui, title: &str, value: &str, sub: &str, accent: Color32, width: f32) {
    egui::Frame::new()
        .fill(palette::card())
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.label(
                RichText::new(title)
                    .size(9.0)
                    .color(palette::text_muted()),
            );
            ui.add_space(6.0);
            ui.label(RichText::new(value).size(20.0).strong().color(accent));
            ui.add_space(2.0);
            ui.label(RichText::new(sub).size(8.5).color(palette::text_dim()));
        });
}

/// Live kernel system and dataset inventory card.
///
/// Shared by the Statistics workspace and the Settings Usage tab so both
/// surfaces read the same cached sampler without touching `/proc` again.
pub fn system_section(ui: &mut egui::Ui, monitor: &SystemMonitor) {
    card(ui, |ui| {
        header_row(
            ui,
            "System & Datasets",
            &format!(
                "{} logical cores | {} samplings",
                fmt_num(monitor.cores().len() as u64),
                fmt_num(monitor.ram_history().len() as u64),
            ),
        );
        ui.add_space(8.0);

        let gap = 8.0;
        let width = ((ui.available_width() - gap * 5.0) / 6.0 - 22.0).max(96.0);
        ui.spacing_mut().item_spacing.x = gap;
        ui.horizontal_wrapped(|ui| {
            system_pill(
                ui,
                "PID",
                &fmt_num(monitor.pid() as u64),
                palette::text_muted(),
                width,
            );
            system_pill(
                ui,
                "RAM",
                &fmt_bytes(monitor.rss_bytes()),
                palette::accent(),
                width,
            );
            system_pill(
                ui,
                "Peak RAM",
                &fmt_bytes(monitor.peak_bytes()),
                palette::warn(),
                width,
            );
            system_pill(
                ui,
                "CPU",
                &format!(
                    "{} %",
                    fmt_num(monitor.cpu_pct().round().max(0.0) as u64)
                ),
                palette::ok(),
                width,
            );
            system_pill(
                ui,
                "Datasets Size",
                &fmt_bytes(monitor.dataset_bytes()),
                palette::accent(),
                width,
            );
            system_pill(
                ui,
                "Log Lines",
                &fmt_num(monitor.dataset_lines()),
                palette::text(),
                width,
            );
        });
        ui.add_space(10.0);

        let ram: Vec<f32> = monitor
            .ram_history()
            .iter()
            .map(|bytes| *bytes as f32)
            .collect();
        let cpu: Vec<f32> = monitor.cpu_history().iter().copied().collect();
        let gap = 12.0;
        let total = ui.available_width();
        if total >= 720.0 {
            let half = ((total - gap) * 0.5).max(280.0);
            ui.spacing_mut().item_spacing.x = gap;
            ui.horizontal_top(|ui| {
                ui.allocate_ui_with_layout(
                    Vec2::new(half, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(half);
                        system_graph(ui, "RAM History", &ram, GraphUnit::Bytes, palette::accent());
                    },
                );
                ui.allocate_ui_with_layout(
                    Vec2::new(half, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(half);
                        system_graph(ui, "CPU History", &cpu, GraphUnit::Percent, palette::ok());
                    },
                );
            });
        } else {
            system_graph(ui, "RAM History", &ram, GraphUnit::Bytes, palette::accent());
            ui.add_space(10.0);
            system_graph(ui, "CPU History", &cpu, GraphUnit::Percent, palette::ok());
        }

        ui.add_space(10.0);
        dataset_table(ui, monitor);
    });
}

/// Compact KPI pill with a caption and a strong value.
fn system_pill(ui: &mut egui::Ui, label: &str, value: &str, accent: Color32, width: f32) {
    egui::Frame::new()
        .fill(palette::tile())
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(11, 7))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.label(RichText::new(label).size(8.5).color(palette::text_dim()));
            ui.add_space(2.0);
            ui.label(RichText::new(value).size(13.0).strong().color(accent));
        });
}

/// Axis unit of one system history graph.
#[derive(Clone, Copy)]
enum GraphUnit {
    Bytes,
    Percent,
}

impl GraphUnit {
    /// Grouped axis label for one value.
    fn label(self, value: f32) -> String {
        match self {
            GraphUnit::Bytes => fmt_bytes(value.max(0.0) as u64),
            GraphUnit::Percent => format!("{} %", fmt_num(value.round() as u64)),
        }
    }
}

/// Smooth area/line history graph with a `130 px` plot.
fn system_graph(
    ui: &mut egui::Ui,
    title: &str,
    samples: &[f32],
    unit: GraphUnit,
    color: Color32,
) {
    ui.label(
        RichText::new(title)
            .size(9.0)
            .color(palette::text_muted()),
    );
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 130.0),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(10), palette::tile());
    if rect.width() < 90.0 || rect.height() < 60.0 {
        return;
    }
    let plot = Rect::from_min_max(
        rect.min + Vec2::new(52.0, 10.0),
        rect.max - Vec2::new(10.0, 10.0),
    );

    let current = samples.last().copied().unwrap_or(0.0);
    let max = samples.iter().copied().fold(0.0_f32, f32::max);
    let top = if max > 0.0 { max * 1.08 } else { 1.0 };
    for step in 0..=2 {
        let fraction = step as f32 / 2.0;
        let y = plot.bottom() - plot.height() * fraction;
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0_f32, fade(palette::border(), 0.8)),
        );
        painter.text(
            Pos2::new(plot.left() - 8.0, y),
            Align2::RIGHT_CENTER,
            unit.label(top * fraction),
            FontId::proportional(8.0),
            palette::text_dim(),
        );
    }

    if samples.len() < 2 {
        painter.text(
            plot.center(),
            Align2::CENTER_CENTER,
            "Collecting kernel samples",
            FontId::proportional(9.0),
            palette::text_dim(),
        );
        return;
    }

    let count = samples.len();
    let points: Vec<Pos2> = samples
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let x = plot.left() + plot.width() * index as f32 / (count - 1) as f32;
            let y = plot.bottom()
                - (value.clamp(0.0, top) / top).max(0.0) * plot.height();
            Pos2::new(x, y)
        })
        .collect();
    let fill = fade(color, 0.12);
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if b.x <= a.x {
            continue;
        }
        painter.add(egui::Shape::convex_polygon(
            vec![
                a,
                b,
                Pos2::new(b.x, plot.bottom()),
                Pos2::new(a.x, plot.bottom()),
            ],
            fill,
            Stroke::NONE,
        ));
    }
    painter.add(egui::Shape::line(
        points.clone(),
        Stroke::new(1.6_f32, color),
    ));
    if let Some(last) = points.last() {
        painter.circle_filled(*last, 3.4, fade(color, 0.28));
        painter.circle_filled(*last, 1.8, palette::text());
        painter.text(
            Pos2::new(plot.right(), plot.top() - 2.0),
            Align2::RIGHT_BOTTOM,
            unit.label(current),
            FontId::proportional(8.5),
            color,
        );
    }
}

/// Inventory table of every dataset record file with lines and byte weight.
fn dataset_table(ui: &mut egui::Ui, monitor: &SystemMonitor) {
    let datasets = monitor.datasets();
    if datasets.is_empty() {
        empty_chart(ui, 54.0, "No dataset files found in .nodcode/db");
        return;
    }

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Dataset File")
                .size(8.5)
                .color(palette::text_dim()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!(
                    "{} lines | {}",
                    fmt_num(monitor.dataset_lines()),
                    fmt_bytes(monitor.dataset_bytes())
                ))
                .size(8.5)
                .color(palette::text_dim()),
            );
        });
    });
    ui.add_space(3.0);
    for file in datasets {
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), 22.0),
            Sense::hover(),
        );
        if response.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::same(6), palette::tile());
        }
        ui.painter().text(
            Pos2::new(rect.left() + 4.0, rect.center().y),
            Align2::LEFT_CENTER,
            &file.label,
            FontId::proportional(9.0),
            palette::text(),
        );
        ui.painter().text(
            Pos2::new(rect.right() - 112.0, rect.center().y),
            Align2::RIGHT_CENTER,
            format!("{} lines", fmt_num(file.lines)),
            FontId::proportional(8.5),
            palette::text_muted(),
        );
        ui.painter().text(
            Pos2::new(rect.right() - 4.0, rect.center().y),
            Align2::RIGHT_CENTER,
            fmt_bytes(file.bytes),
            FontId::proportional(8.5),
            palette::text_muted(),
        );
        response.on_hover_text(&file.path);
    }
}

/// Main dashboard card: stacked pill columns with the purple trend line.
fn daily_card(ui: &mut egui::Ui, view: &mut StatsView, cache: &DayCache, stats: &Stats) {
    card(ui, |ui| {
        header_row(
            ui,
            "Daily Code Activity",
            &format!(
                "{} snapshots | {} bytes tracked",
                fmt_num(stats.snapshots),
                fmt_bytes(stats.tracked_bytes)
            ),
        );
        ui.add_space(2.0);
        legend_row(
            ui,
            &cache
                .languages
                .iter()
                .take(7)
                .map(|lang| (*lang, palette::language_color(lang)))
                .collect::<Vec<_>>(),
        );
        ui.add_space(6.0);
        daily_chart(ui, view, cache);
    });
}

/// Daily stacked columns plus the trend line across their tops.
fn daily_chart(ui: &mut egui::Ui, view: &mut StatsView, cache: &DayCache) {
    if cache.bars.is_empty() {
        empty_chart(ui, DAILY_HEIGHT, "No code snapshots recorded yet");
        return;
    }

    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), DAILY_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    let plot = Rect::from_min_max(
        rect.min + Vec2::new(58.0, 14.0),
        rect.max - Vec2::new(10.0, 26.0),
    );
    if plot.width() < 48.0 || plot.height() < 40.0 {
        return;
    }

    let visible = ((plot.width() / MIN_SLOT) as usize).clamp(1, cache.bars.len());
    let bars = &cache.bars[cache.bars.len() - visible..];
    let count = bars.len();
    let slot = plot.width() / count as f32;
    let bar_width = (slot * 0.58).clamp(24.0, 32.0).min(slot * 0.88);
    let top = cache.top.max(1);

    for step in 0..=4u64 {
        let fraction = step as f32 / 4.0;
        let y = plot.bottom() - plot.height() * fraction;
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0_f32, if step == 0 { palette::border() } else { fade(palette::border(), 0.82) }),
        );
        painter.text(
            Pos2::new(plot.left() - 10.0, y),
            Align2::RIGHT_CENTER,
            fmt_num((top as f64 * fraction as f64).round() as u64),
            FontId::proportional(8.5),
            palette::text_dim(),
        );
    }

    let hovered = response
        .hover_pos()
        .filter(|pos| pos.x >= plot.left() - 6.0 && pos.x <= plot.right() + 6.0)
        .map(|pos| (((pos.x - plot.left()) / slot) as usize).min(count - 1));
    view.hover_day = hovered;
    view.hover.set(if hovered.is_some() { 1.0 } else { 0.0 });
    let glow = view.hover.value();

    if let Some(index) = view.hover_day {
        let left = plot.left() + slot * index as f32;
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(left + 1.0, plot.top()),
                Pos2::new(left + slot - 1.0, plot.bottom()),
            ),
            CornerRadius::same(10),
            fade(palette::accent(), 0.06 * glow),
        );
    }

    let progress = view.bars.value();
    let stagger = count as f32 + 6.0;
    let mut tops = Vec::with_capacity(count);
    for (index, bar) in bars.iter().enumerate() {
        let grow = eased(((progress * stagger) - index as f32) / 6.0);
        let center = plot.left() + slot * (index as f32 + 0.5);
        let left = center - bar_width * 0.5;
        let mut base = plot.bottom();
        let segments: Vec<(Color32, f32)> = bar
            .segments
            .iter()
            .filter(|segment| segment.lines > 0)
            .map(|segment| {
                let height = (segment.lines as f32 / top as f32) * plot.height() * grow;
                (palette::language_color(segment.lang), height)
            })
            .collect();
        let last = segments.len().saturating_sub(1);
        for (position, (color, height)) in segments.iter().enumerate() {
            let bottom = if position == 0 { base } else { base - SEGMENT_GAP };
            let top_y = base - height;
            if bottom - top_y >= 1.0 {
                let radius = if position == last {
                    CornerRadius {
                        nw: PILL_TOP,
                        ne: PILL_TOP,
                        sw: 2,
                        se: 2,
                    }
                } else {
                    CornerRadius::same(2)
                };
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(left, top_y),
                        Pos2::new(left + bar_width, bottom),
                    ),
                    radius,
                    *color,
                );
            }
            base -= height;
        }
        tops.push(Pos2::new(center, base.clamp(plot.top(), plot.bottom())));
    }

    if tops.len() > 1 {
        for pair in tops.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            let t = ((a.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
            let color = mix(palette::accent_deep(), palette::accent(), t);
            painter.line_segment([a, b], Stroke::new(7.0_f32, fade(color, 0.10)));
            painter.line_segment([a, b], Stroke::new(2.5_f32, color));
        }
    }
    if let Some(last) = tops.last() {
        painter.circle_filled(*last, 4.5, fade(palette::accent(), 0.22));
        painter.circle_filled(*last, 2.2, palette::text());
    }

    let step = (count / 7).max(1);
    for index in (0..count).step_by(step) {
        let x = plot.left() + slot * (index as f32 + 0.5);
        painter.text(
            Pos2::new(x, plot.bottom() + 8.0),
            Align2::CENTER_TOP,
            short_date(&bars[index].date),
            FontId::proportional(8.5),
            palette::text_dim(),
        );
    }

    if let Some(index) = view.hover_day {
        let bar = &bars[index];
        let mut rows: Vec<(Option<Color32>, String)> = bar
            .segments
            .iter()
            .filter(|segment| segment.lines > 0)
            .take(6)
            .map(|segment| {
                (
                    Some(palette::language_color(segment.lang)),
                    format!(
                        "{}  {} lines  {}",
                        segment.lang,
                        fmt_num(segment.lines),
                        fmt_bytes(segment.bytes)
                    ),
                )
            })
            .collect();
        rows.push((Some(palette::ok()), format!("+{}", fmt_num(bar.added))));
        rows.push((Some(palette::danger()), format!("-{}", fmt_num(bar.removed))));
        rows.push((
            None,
            format!(
                "tracked {} lines | {}",
                fmt_num(bar.total_lines),
                fmt_bytes(bar.total_bytes)
            ),
        ));
        tooltip(&painter, rect, tops[index].x, &bar.date, &rows, glow);
    }
}

/// File history and unified diff tracker card.
fn file_card(ui: &mut egui::Ui, view: &mut StatsView, files: &[FileHistory]) {
    card(ui, |ui| {
        header_row(
            ui,
            "File History & Git Diff",
            &format!("{} tracked files", fmt_num(files.len() as u64)),
        );
        ui.add_space(6.0);
        if files.is_empty() {
            empty_chart(ui, 120.0, "No tracked files yet");
            return;
        }

        let active = view
            .selected_file
            .clone()
            .filter(|path| files.iter().any(|file| &file.path == path))
            .or_else(|| files.first().map(|file| file.path.clone()));
        if active != view.selected_file {
            view.selected_file = active.clone();
            view.diff_open = None;
            view.hover_point = None;
        }
        let Some(path) = active else {
            return;
        };
        let Some(file) = files.iter().find(|file| file.path == path) else {
            return;
        };

        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("nodcode_stats_file_picker")
                .width((ui.available_width() - 128.0).clamp(140.0, 320.0))
                .selected_text(
                    RichText::new(compact_path(&file.path, 36))
                        .size(10.0)
                        .color(palette::text()),
                )
                .show_ui(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("nodcode_stats_file_picker_list")
                        .max_height(260.0)
                        .show(ui, |ui| {
                            for candidate in files {
                                let selected = candidate.path == file.path;
                                if ui
                                    .selectable_label(selected, compact_path(&candidate.path, 64))
                                    .clicked()
                                {
                                    view.selected_file = Some(candidate.path.clone());
                                    view.diff_open = None;
                                    view.hover_point = None;
                                }
                            }
                        });
                });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some(point) = file.points.last() {
                    ui.label(
                        RichText::new(format!(
                            "{} lines | {}",
                            fmt_num(point.lines),
                            fmt_bytes(point.bytes)
                        ))
                        .size(8.5)
                        .color(palette::text_dim()),
                    );
                }
            });
        });
        ui.add_space(6.0);

        legend_row(
            ui,
            &[
                ("lines", palette::accent()),
                ("weight", fade(palette::ok(), 0.6)),
            ],
        );
        ui.add_space(4.0);
        file_chart(ui, view, file);
        ui.add_space(6.0);
        label(ui, "Changes", palette::text_muted(), 9.0);
        ui.add_space(2.0);
        changes_list(ui, view, file);
    });
}

/// Pill columns for one file: line count and byte weight growth.
fn file_chart(ui: &mut egui::Ui, view: &mut StatsView, file: &FileHistory) {
    let points = &file.points;
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), FILE_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    if points.is_empty() {
        return;
    }

    let start = points.len().saturating_sub(MAX_FILE_POINTS);
    let window = &points[start..];
    let plot = Rect::from_min_max(
        rect.min + Vec2::new(42.0, 10.0),
        rect.max - Vec2::new(8.0, 20.0),
    );
    if plot.width() < 24.0 || plot.height() < 20.0 {
        return;
    }

    let max_lines = window.iter().map(|point| point.lines).max().unwrap_or(0).max(1);
    let max_bytes = window.iter().map(|point| point.bytes).max().unwrap_or(0).max(1);

    for step in 0..=2 {
        let fraction = step as f32 / 2.0;
        let y = plot.bottom() - plot.height() * fraction;
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0_f32, if step == 0 { palette::border() } else { fade(palette::border(), 0.8) }),
        );
        painter.text(
            Pos2::new(plot.left() - 8.0, y),
            Align2::RIGHT_CENTER,
            fmt_num((max_lines as f64 * fraction as f64).round() as u64),
            FontId::proportional(8.0),
            palette::text_dim(),
        );
    }

    let count = window.len();
    let slot = plot.width() / count as f32;
    let bar = (slot * 0.26).clamp(2.5, 7.0);
    let progress = view.bars.value();
    let mut tops = Vec::with_capacity(count);
    for (index, point) in window.iter().enumerate() {
        let grow = eased(((progress * (count as f32 + 6.0)) - index as f32) / 6.0);
        let center = plot.left() + slot * (index as f32 + 0.5);
        let line_height = (point.lines as f32 / max_lines as f32) * plot.height() * grow;
        if line_height > 0.5 {
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(center - bar - 1.0, plot.bottom() - line_height),
                    Pos2::new(center - 1.0, plot.bottom()),
                ),
                CornerRadius {
                    nw: 4,
                    ne: 4,
                    sw: 1,
                    se: 1,
                },
                palette::accent(),
            );
        }
        let weight_height = (point.bytes as f32 / max_bytes as f32) * plot.height() * grow;
        if weight_height > 0.5 {
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(center + 1.0, plot.bottom() - weight_height),
                    Pos2::new(center + bar + 1.0, plot.bottom()),
                ),
                CornerRadius {
                    nw: 4,
                    ne: 4,
                    sw: 1,
                    se: 1,
                },
                fade(palette::ok(), 0.55),
            );
        }
        tops.push(Pos2::new(
            center,
            (plot.bottom() - line_height).clamp(plot.top(), plot.bottom()),
        ));
    }

    let hovered = response
        .hover_pos()
        .filter(|pos| plot.expand(6.0).contains(*pos))
        .map(|pos| (((pos.x - plot.left()) / slot) as usize).min(count - 1));
    view.hover_point = hovered;
    view.point_hover.set(if hovered.is_some() { 1.0 } else { 0.0 });
    let glow = view.point_hover.value();

    if let Some(index) = view.hover_point {
        let point = &window[index];
        let anchor = tops[index];
        painter.line_segment(
            [
                Pos2::new(anchor.x, plot.top()),
                Pos2::new(anchor.x, plot.bottom()),
            ],
            Stroke::new(1.0_f32, fade(palette::accent(), 0.30 * glow)),
        );
        painter.circle_filled(anchor, 2.6 + 1.4 * glow, palette::text());
        let rows = vec![
            (
                Some(palette::accent()),
                format!("{} lines", fmt_num(point.lines)),
            ),
            (Some(palette::ok()), format!("{}", fmt_bytes(point.bytes))),
            (Some(palette::ok()), format!("+{}", fmt_num(point.added))),
            (Some(palette::danger()), format!("-{}", fmt_num(point.removed))),
        ];
        tooltip(&painter, rect, anchor.x, &point.date, &rows, glow);
    }
}

/// Expandable list of stored snapshots with their unified diff.
fn changes_list(ui: &mut egui::Ui, view: &mut StatsView, file: &FileHistory) {
    egui::ScrollArea::vertical()
        .id_salt("nodcode_stats_file_changes")
        .max_height(214.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            for (index, point) in file.points.iter().enumerate().rev() {
                let open = view.diff_open == Some(index);
                let (rect, response) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 25.0),
                    Sense::click(),
                );
                let fill = if open {
                    palette::accent_alpha(20 + (view.diff_anim.value() * 14.0) as u8)
                } else if response.hovered() {
                    palette::tile()
                } else {
                    Color32::TRANSPARENT
                };
                if fill != Color32::TRANSPARENT {
                    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
                }

                icons::paint(
                    ui.painter(),
                    Pos2::new(rect.left() + 9.0, rect.center().y),
                    8.0,
                    palette::text_muted(),
                    if open {
                        Icon::ChevronUp
                    } else {
                        Icon::ChevronDown
                    },
                );
                ui.painter().text(
                    Pos2::new(rect.left() + 19.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    &point.date,
                    FontId::proportional(9.0),
                    palette::text_muted(),
                );
                ui.painter().text(
                    Pos2::new(rect.right() - 6.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    format!("+{}  -{}", fmt_num(point.added), fmt_num(point.removed)),
                    FontId::proportional(8.5),
                    if point.removed > 0 {
                        palette::danger()
                    } else {
                        palette::ok()
                    },
                );
                if response.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if response.clicked() {
                    if open {
                        view.diff_open = None;
                    } else {
                        view.diff_open = Some(index);
                        view.diff_anim.restart_from(0.0);
                    }
                }

                if open {
                    diff_body(ui, index, point, view.diff_anim.value());
                }
            }
        });
}

/// One color-coded unified diff body, expanded under its change row.
fn diff_body(ui: &mut egui::Ui, index: usize, point: &FilePoint, alpha: f32) {
    let visible = alpha.clamp(0.0, 1.0);
    egui::Frame::new()
        .fill(palette::tab_bar())
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if point.diff.is_empty() {
                ui.label(
                    RichText::new(if point.added == 0 && point.removed == 0 {
                        "No line change recorded for this snapshot"
                    } else {
                        "No unified diff stored for this scan snapshot"
                    })
                    .size(9.0)
                    .color(fade(palette::text_dim(), visible)),
                );
                return;
            }
            egui::ScrollArea::both()
                .id_salt(("nodcode_stats_diff", index))
                .max_height(150.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for line in point.diff.lines() {
                        ui.add(
                            egui::Label::new(
                                RichText::new(line)
                                    .monospace()
                                    .size(9.0)
                                    .color(fade(diff_color(line), visible)),
                            )
                            .wrap_mode(egui::TextWrapMode::Extend),
                        );
                    }
                });
        });
    ui.add_space(2.0);
}

/// Embedded browser runtime card: chart plus session logs.
fn runtime_card(ui: &mut egui::Ui, view: &mut StatsView, runtime: &[RuntimeDay], logs: &[RuntimeLog]) {
    card(ui, |ui| {
        let total: u64 = runtime.iter().map(|day| day.seconds).sum();
        header_row(
            ui,
            "Embedded Browser Runtime",
            &format!("{} total", fmt_duration(total)),
        );
        ui.add_space(6.0);
        runtime_chart(ui, view, runtime);
        ui.add_space(8.0);
        logs_viewer(ui, view, logs);
    });
}

/// Stacked runtime columns per day and project, pill-topped like the main chart.
fn runtime_chart(ui: &mut egui::Ui, view: &mut StatsView, runtime: &[RuntimeDay]) {
    if runtime.is_empty() {
        empty_chart(ui, RUNTIME_HEIGHT, "No preview runtime recorded yet");
        return;
    }

    let mut dates: Vec<&str> = runtime.iter().map(|day| day.date.as_str()).collect();
    dates.sort_unstable();
    dates.dedup();
    let mut projects: Vec<&str> = runtime.iter().map(|day| day.project.as_str()).collect();
    projects.sort_unstable();
    projects.dedup();

    let totals: Vec<u64> = dates
        .iter()
        .map(|date| {
            runtime
                .iter()
                .filter(|day| &day.date == date)
                .map(|day| day.seconds)
                .sum()
        })
        .collect();
    let max_seconds = totals.iter().copied().max().unwrap_or(0).max(1);
    let top = nice_top(max_seconds).max(1) as f32;

    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), RUNTIME_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    let plot = Rect::from_min_max(
        rect.min + Vec2::new(52.0, 12.0),
        rect.max - Vec2::new(8.0, 20.0),
    );
    if plot.width() < 36.0 || plot.height() < 30.0 {
        return;
    }

    for step in 0..=2u64 {
        let fraction = step as f32 / 2.0;
        let y = plot.bottom() - plot.height() * fraction;
        painter.line_segment(
            [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
            Stroke::new(1.0_f32, if step == 0 { palette::border() } else { fade(palette::border(), 0.8) }),
        );
        painter.text(
            Pos2::new(plot.left() - 8.0, y),
            Align2::RIGHT_CENTER,
            fmt_duration((top as f64 * fraction as f64).round().max(0.0) as u64),
            FontId::proportional(8.0),
            palette::text_dim(),
        );
    }

    let visible = ((plot.width() / MIN_SLOT) as usize).clamp(1, dates.len());
    let window = &dates[dates.len() - visible..];
    let count = window.len();
    let slot = plot.width() / count as f32;
    let bar_width = (slot * 0.58).clamp(24.0, 32.0).min(slot * 0.88);
    let progress = view.bars.value();
    let mut tops = Vec::with_capacity(count);
    for (index, date) in window.iter().copied().enumerate() {
        let grow = eased(((progress * (count as f32 + 6.0)) - index as f32) / 6.0);
        let center = plot.left() + slot * (index as f32 + 0.5);
        let left = center - bar_width * 0.5;
        let segments: Vec<(Color32, f32)> = projects
            .iter()
            .filter_map(|project| {
                let seconds: u64 = runtime
                    .iter()
                    .filter(|day| day.date == date && day.project == *project)
                    .map(|day| day.seconds)
                    .sum();
                if seconds == 0 {
                    None
                } else {
                    Some((
                        project_color(project, &projects),
                        (seconds as f32 / top) * plot.height() * grow,
                    ))
                }
            })
            .collect();
        let mut base = plot.bottom();
        let last = segments.len().saturating_sub(1);
        for (position, (color, height)) in segments.iter().enumerate() {
            let bottom = if position == 0 { base } else { base - SEGMENT_GAP };
            let top_y = base - height;
            if bottom - top_y >= 1.0 {
                let radius = if position == last {
                    CornerRadius {
                        nw: PILL_TOP,
                        ne: PILL_TOP,
                        sw: 2,
                        se: 2,
                    }
                } else {
                    CornerRadius::same(2)
                };
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(left, top_y),
                        Pos2::new(left + bar_width, bottom),
                    ),
                    radius,
                    *color,
                );
            }
            base -= height;
        }
        tops.push(Pos2::new(center, base.clamp(plot.top(), plot.bottom())));
    }

    let hovered = response
        .hover_pos()
        .filter(|pos| pos.x >= plot.left() - 6.0 && pos.x <= plot.right() + 6.0)
        .map(|pos| (((pos.x - plot.left()) / slot) as usize).min(count - 1));
    view.hover_runtime = hovered;
    view.runtime_hover.set(if hovered.is_some() { 1.0 } else { 0.0 });
    let glow = view.runtime_hover.value();

    if let Some(index) = view.hover_runtime {
        let date = window[index];
        let left = plot.left() + slot * index as f32;
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(left + 1.0, plot.top()),
                Pos2::new(left + slot - 1.0, plot.bottom()),
            ),
            CornerRadius::same(10),
            fade(palette::accent(), 0.06 * glow),
        );
        let mut rows: Vec<(Option<Color32>, String)> = runtime
            .iter()
            .filter(|day| day.date == date)
            .take(4)
            .map(|day| {
                (
                    Some(project_color(&day.project, &projects)),
                    format!("{}  {}", day.project, fmt_duration(day.seconds)),
                )
            })
            .collect();
        let sessions: u64 = runtime
            .iter()
            .filter(|day| day.date == date)
            .map(|day| day.sessions)
            .sum();
        rows.push((None, format!("{} sessions", fmt_num(sessions))));
        tooltip(&painter, rect, tops[index].x, date, &rows, glow);
    }

    let step = (count / 5).max(1);
    for index in (0..count).step_by(step) {
        let x = plot.left() + slot * (index as f32 + 0.5);
        painter.text(
            Pos2::new(x, plot.bottom() + 8.0),
            Align2::CENTER_TOP,
            short_date(window[index]),
            FontId::proportional(8.0),
            palette::text_dim(),
        );
    }
}

/// Filterable `browser_runtime.db` session and log viewer.
fn logs_viewer(ui: &mut egui::Ui, view: &mut StatsView, logs: &[RuntimeLog]) {
    if logs.is_empty() {
        empty_chart(ui, 72.0, "No browser sessions recorded yet");
        return;
    }

    let mut projects: Vec<String> = logs.iter().map(|log| log.project.clone()).collect();
    projects.sort();
    projects.dedup();
    let query = view.log_query.trim().to_lowercase();
    let filtered: Vec<&RuntimeLog> = logs
        .iter()
        .filter(|log| {
            let project_ok = view
                .log_project
                .as_deref()
                .map(|project| project == log.project)
                .unwrap_or(true);
            let query_ok = query.is_empty()
                || log.date.contains(&query)
                || log.project.to_lowercase().contains(&query)
                || log
                    .lines
                    .iter()
                    .any(|line| line.to_lowercase().contains(&query));
            project_ok && query_ok
        })
        .collect();

    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut view.log_query)
                .hint_text("Filter logs")
                .desired_width((ui.available_width() - 150.0).clamp(90.0, 170.0))
                .font(FontId::proportional(10.0)),
        );
        egui::ComboBox::from_id_salt("nodcode_stats_log_project")
            .width(130.0)
            .selected_text(
                RichText::new(
                    view.log_project
                        .clone()
                        .unwrap_or_else(|| "All projects".to_owned()),
                )
                .size(9.5),
            )
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(view.log_project.is_none(), "All projects")
                    .clicked()
                {
                    view.log_project = None;
                }
                for project in &projects {
                    let selected = view.log_project.as_deref() == Some(project.as_str());
                    if ui.selectable_label(selected, project).clicked() {
                        view.log_project = Some(project.clone());
                    }
                }
            });
    });
    ui.add_space(6.0);

    egui::ScrollArea::vertical()
        .id_salt("nodcode_stats_logs")
        .max_height(244.0)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            for log in filtered.iter().take(LOG_SESSIONS) {
                egui::Frame::new()
                    .fill(palette::tile())
                    .stroke(Stroke::new(1.0_f32, palette::border()))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(10, 7))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&log.date)
                                    .size(9.0)
                                    .strong()
                                    .color(palette::text()),
                            );
                            ui.label(
                                RichText::new(&log.project)
                                    .size(9.0)
                                    .color(palette::accent()),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "{} | {} FPS | {} lines",
                                            fmt_duration(log.seconds),
                                            fmt_num(log.peak_fps.round().max(0.0) as u64),
                                            fmt_num(log.lines.len() as u64)
                                        ))
                                        .size(8.0)
                                        .color(palette::text_dim()),
                                    );
                                },
                            );
                        });

                        if log.lines.is_empty() {
                            ui.label(
                                RichText::new("No runtime output")
                                    .size(8.5)
                                    .italics()
                                    .color(palette::text_dim()),
                            );
                        } else {
                            ui.add_space(2.0);
                            let mut shown = 0usize;
                            for line in &log.lines {
                                if !query.is_empty() && !line.to_lowercase().contains(&query) {
                                    continue;
                                }
                                if shown >= 8 {
                                    break;
                                }
                                shown += 1;
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(line)
                                            .monospace()
                                            .size(8.5)
                                            .color(log_color(line)),
                                    )
                                    .wrap_mode(egui::TextWrapMode::Extend),
                                );
                            }
                            let hidden = log.lines.len().saturating_sub(shown);
                            if hidden > 0 {
                                ui.label(
                                    RichText::new(format!(
                                        "{} more lines",
                                        fmt_num(hidden as u64)
                                    ))
                                    .size(8.0)
                                    .color(palette::text_dim()),
                                );
                            }
                        }
                    });
            }
            if filtered.len() > LOG_SESSIONS {
                ui.label(
                    RichText::new(format!(
                        "Showing {} of {} sessions",
                        fmt_num(LOG_SESSIONS as u64),
                        fmt_num(filtered.len() as u64)
                    ))
                    .size(8.0)
                    .color(palette::text_dim()),
                );
            }
        });
}

/// Builds the stacked daily columns, cached until the next stored snapshot.
fn build_cache(signature: Signature, days: &[DayStat], files: &[FileHistory]) -> DayCache {
    if days.is_empty() {
        return DayCache {
            signature,
            bars: Vec::new(),
            languages: Vec::new(),
            top: 1,
        };
    }

    let mut ordered: Vec<&DayStat> = days.iter().collect();
    ordered.reverse();
    let start = ordered.len().saturating_sub(MAX_DAYS);
    let ordered = &ordered[start..];

    let index_by_date: HashMap<&str, usize> = ordered
        .iter()
        .enumerate()
        .map(|(index, day)| (day.date.as_str(), index))
        .collect();

    let mut segments: Vec<Vec<Segment>> = Vec::with_capacity(ordered.len());
    segments.resize_with(ordered.len(), Vec::new);

    for file in files {
        let lang = language_of(&file.path);
        for point in &file.points {
            let Some(&day) = index_by_date.get(point.date.as_str()) else {
                continue;
            };
            if point.added == 0 {
                continue;
            }
            let mut found = false;
            for segment in &mut segments[day] {
                if segment.lang == lang {
                    segment.lines = segment.lines.saturating_add(point.added);
                    found = true;
                    break;
                }
            }
            if !found {
                segments[day].push(Segment {
                    lang,
                    lines: point.added,
                    bytes: 0,
                });
            }
        }
    }

    let mut cursor = vec![0usize; files.len()];
    for (index, day) in ordered.iter().enumerate() {
        for (file_index, file) in files.iter().enumerate() {
            let points = &file.points;
            if points.is_empty() {
                continue;
            }
            while cursor[file_index] + 1 < points.len()
                && points[cursor[file_index] + 1].date <= day.date
            {
                cursor[file_index] += 1;
            }
            let point = &points[cursor[file_index]];
            if point.date > day.date {
                continue;
            }
            let lang = language_of(&file.path);
            let mut found = false;
            for segment in &mut segments[index] {
                if segment.lang == lang {
                    segment.bytes = segment.bytes.saturating_add(point.bytes);
                    found = true;
                    break;
                }
            }
            if !found {
                segments[index].push(Segment {
                    lang,
                    lines: 0,
                    bytes: point.bytes,
                });
            }
        }
    }

    let mut languages: Vec<&'static str> = Vec::new();
    let mut max_total = 0u64;
    let mut bars = Vec::with_capacity(ordered.len());
    for (index, day) in ordered.iter().enumerate() {
        let mut list = std::mem::take(&mut segments[index]);
        list.retain(|segment| segment.lines > 0 || segment.bytes > 0);
        list.sort_by(|a, b| b.lines.cmp(&a.lines).then_with(|| a.lang.cmp(b.lang)));
        for segment in &list {
            if !languages.contains(&segment.lang) {
                languages.push(segment.lang);
            }
        }
        let total: u64 = list.iter().map(|segment| segment.lines).sum();
        max_total = max_total.max(total);
        bars.push(DayBar {
            date: day.date.clone(),
            added: day.added,
            removed: day.removed,
            total_lines: day.total_lines,
            total_bytes: day.total_bytes,
            segments: list,
        });
    }

    let mut weighted: Vec<(&'static str, u64)> = languages
        .iter()
        .map(|lang| {
            let total: u64 = bars
                .iter()
                .flat_map(|bar| bar.segments.iter())
                .filter(|segment| segment.lang == *lang)
                .map(|segment| segment.lines)
                .sum();
            (*lang, total)
        })
        .collect();
    weighted.sort_by(|a, b| b.1.cmp(&a.1));

    DayCache {
        signature,
        bars,
        languages: weighted.into_iter().map(|(lang, _)| lang).collect(),
        top: nice_top(max_total),
    }
}

/// Lowercase language name derived from a forward-slash path.
fn language_of(path: &str) -> &'static str {
    let extension = path
        .rsplit_once('.')
        .map(|(_, extension)| extension.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "rs" => "Rust",
        "py" => "Python",
        "cpp" | "cc" | "cxx" | "hpp" | "hxx" => "C++",
        "c" | "h" => "C",
        "go" => "Go",
        "kt" | "kts" => "Kotlin",
        "bas" | "bi" => "Basic",
        "html" | "htm" => "HTML",
        "css" => "CSS",
        "js" | "mjs" | "cjs" => "JS",
        "json" => "JSON",
        "md" | "markdown" => "Markdown",
        _ => "Other",
    }
}

/// Rounded top of the Y axis, always a clean multiple of four steps.
fn nice_top(max: u64) -> u64 {
    if max == 0 {
        return 4;
    }
    let raw = ((max as f64) / 4.0).ceil().max(1.0) as u64;
    nice_step(raw) * 4
}

/// Picks a 1 / 2 / 5 step that is at least `raw`.
fn nice_step(raw: u64) -> u64 {
    let raw = raw.max(1);
    let mut magnitude = 1u64;
    while magnitude.saturating_mul(10) <= raw {
        magnitude *= 10;
    }
    for factor in [1u64, 2, 5, 10] {
        let candidate = factor * magnitude;
        if candidate >= raw {
            return candidate;
        }
    }
    magnitude.saturating_mul(10)
}

/// Stable color for one project in the runtime chart.
fn project_color(project: &str, projects: &[&str]) -> Color32 {
    let index = projects
        .iter()
        .position(|candidate| *candidate == project)
        .unwrap_or(0);
    let colors = runtime_colors();
    colors[index % colors.len()]
}

/// Color of one unified diff line.
fn diff_color(line: &str) -> Color32 {
    if line.starts_with("@@") {
        palette::accent()
    } else if line.starts_with('+') {
        palette::ok()
    } else if line.starts_with('-') {
        palette::danger()
    } else {
        palette::text_muted()
    }
}

/// Color of one runtime console line.
fn log_color(line: &str) -> Color32 {
    let lower = line.to_lowercase();
    if lower.contains("error") {
        palette::danger()
    } else if lower.contains("warn") {
        palette::warn()
    } else {
        palette::text_muted()
    }
}

/// Card frame shared by every dashboard block.
fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(palette::card())
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .corner_radius(CornerRadius::same(CARD_RADIUS))
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// Card heading with a right-aligned muted meta label.
fn header_row(ui: &mut egui::Ui, title: &str, meta: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(title).size(11.5).strong().color(palette::text()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(meta).size(8.5).color(palette::text_dim()));
        });
    });
}

/// Horizontal row of color chips, painted until the width runs out.
fn legend_row(ui: &mut egui::Ui, items: &[(&str, Color32)]) {
    if items.is_empty() {
        return;
    }
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 14.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let font = FontId::proportional(8.5);
    let mut x = rect.left();
    for (label, color) in items {
        let galley = painter.layout_no_wrap((*label).to_owned(), font.clone(), palette::text_dim());
        let needed = 16.0 + galley.size().x + 10.0;
        if x + needed > rect.right() {
            break;
        }
        painter.circle_filled(Pos2::new(x + 3.5, rect.center().y), 3.5, *color);
        painter.galley(
            Pos2::new(x + 11.0, rect.center().y - galley.size().y * 0.5),
            galley.clone(),
            palette::text_dim(),
        );
        x += needed;
    }
}

/// Paints a floating dark tooltip clamped inside the chart bounds.
fn tooltip(
    painter: &egui::Painter,
    bounds: Rect,
    anchor_x: f32,
    title: &str,
    rows: &[(Option<Color32>, String)],
    alpha: f32,
) {
    let alpha = alpha.clamp(0.0, 1.0).max(0.62);
    let title_galley = painter.layout_no_wrap(
        title.to_owned(),
        FontId::proportional(9.5),
        fade(palette::text(), alpha),
    );
    let title_height = title_galley.size().y;
    let row_font = FontId::proportional(9.0);
    let mut layout: Vec<(Option<Color32>, Arc<egui::Galley>, f32)> = Vec::with_capacity(rows.len());
    let mut width = title_galley.size().x;
    for (color, text) in rows {
        let galley = painter.layout_no_wrap(
            text.clone(),
            row_font.clone(),
            fade(palette::text_muted(), alpha),
        );
        let offset = if color.is_some() { 11.0 } else { 0.0 };
        width = width.max(galley.size().x + offset);
        layout.push((*color, galley, offset));
    }

    let pad = 10.0;
    let line = 13.0;
    let width = width + pad * 2.0;
    let height = pad * 2.0 + title_height + 4.0 + line * layout.len() as f32;
    let left = (anchor_x - width * 0.5)
        .clamp(bounds.left() + 6.0, (bounds.right() - width - 6.0).max(bounds.left() + 6.0));
    let top = (bounds.top() + 6.0).min((bounds.bottom() - height - 6.0).max(bounds.top() + 6.0));
    let rect = Rect::from_min_size(Pos2::new(left, top), Vec2::new(width, height));

    painter.rect_filled(
        rect.translate(Vec2::new(0.0, 2.0)),
        CornerRadius::same(8),
        Color32::from_rgba_unmultiplied(0, 0, 0, (90.0 * alpha) as u8),
    );
    painter.rect_filled(
        rect,
        CornerRadius::same(8),
        Color32::from_rgb(0x0F, 0x0E, 0x17),
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    painter.galley(
        Pos2::new(rect.left() + pad, rect.top() + pad),
        title_galley,
        palette::text(),
    );

    let mut y = rect.top() + pad + title_height + 4.0;
    for (color, galley, offset) in layout {
        if let Some(color) = color {
            painter.circle_filled(
                Pos2::new(rect.left() + pad + 2.5, y + line * 0.5),
                2.5,
                fade(color, alpha),
            );
        }
        painter.galley(
            Pos2::new(rect.left() + pad + offset, y),
            galley,
            palette::text_muted(),
        );
        y += line;
    }
}

/// Placeholder block used by charts without data.
fn empty_chart(ui: &mut egui::Ui, height: f32, message: &str) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), height.max(48.0)),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(10), palette::tile());
    painter.rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        message,
        FontId::proportional(9.5),
        palette::text_dim(),
    );
}

/// Converts seconds into a grouped duration label.
fn fmt_duration(seconds: u64) -> String {
    if seconds >= 3_600 {
        format!(
            "{} h {} m",
            fmt_num(seconds / 3_600),
            fmt_num((seconds % 3_600) / 60)
        )
    } else if seconds >= 60 {
        format!("{} m {} s", fmt_num(seconds / 60), fmt_num(seconds % 60))
    } else {
        format!("{} s", fmt_num(seconds))
    }
}

/// `YYYY-MM-DD` into the compact `MM-DD` axis label.
fn short_date(date: &str) -> &str {
    date.get(5..).unwrap_or(date)
}

/// Keeps the tail of a long path so the file name stays readable.
fn compact_path(path: &str, max: usize) -> String {
    let count = path.chars().count();
    if count <= max {
        return path.to_owned();
    }
    let tail: String = path.chars().skip(count - (max - 3)).collect();
    format!("...{tail}")
}

/// Cubic ease-in-out used by the staggered column growth.
fn eased(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    value * value * (3.0 - 2.0 * value)
}

/// Applies a fractional alpha to a palette color.
fn fade(color: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        (alpha.clamp(0.0, 1.0) * 255.0) as u8,
    )
}

/// Linear RGB interpolation used by the trend line gradient.
fn mix(from: Color32, to: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let channel = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
    Color32::from_rgb(
        channel(from.r(), to.r()),
        channel(from.g(), to.g()),
        channel(from.b(), to.b()),
    )
}

/// Left-aligned label that never wraps vertically.
fn label(ui: &mut egui::Ui, text: &str, color: Color32, size: f32) {
    ui.add(
        egui::Label::new(RichText::new(text).size(size).color(color))
            .wrap_mode(egui::TextWrapMode::Extend),
    );
}

