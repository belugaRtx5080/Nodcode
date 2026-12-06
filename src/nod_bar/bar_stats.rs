// NodBar analytics: clean obsidian usage dashboard over the harness dataset.
//
// The panel is a read-only projection over the append-only global harness
// dataset at `~/.nodcode/db/harness_usage.jsonl`. `BarStats::build` folds the
// persisted records into compact aggregates once; rendering never touches the
// disk. Every section is stacked strictly top-to-bottom inside a centered
// `max_width: 960.0` column, uses borderless `#13141B` tonal cards with
// `CornerRadius::same(18)`, and every heatmap cell, chart point and table
// figure exposes the exact, unshortened number formatted by `fmt_num`
// (for example `18 316 tokens`, never `18.3k`).
use std::collections::BTreeMap;

use egui::{
    Align2, Color32, CornerRadius, FontId, Id, Layout, Rect, RichText, Sense, Stroke,
    StrokeKind, Vec2,
};

use crate::modules::animations::{self, Transition};
use crate::modules::fmt_num::fmt_num;
use crate::modules::nod_harness::harness_db::HarnessUsage;
use crate::modules::theme::palette;

/// Largest width of the centered analytics column.
const MAX_WIDTH: f32 = 960.0;
/// Borderless tonal card surface.
const CARD_BG: Color32 = Color32::from_rgb(0x13, 0x14, 0x1B);
/// Alternate table row surface.
const STRIPE: Color32 = Color32::from_rgb(0x17, 0x18, 0x21);
/// Soft grid line and empty bar track.
const HAIRLINE: Color32 = Color32::from_rgb(0x1E, 0x1F, 0x28);
/// Empty heatmap square.
const HEAT_EMPTY: Color32 = Color32::from_rgb(0x1B, 0x1C, 0x24);
/// Weekday rows of the heatmap.
const HEAT_ROWS: usize = 7;
/// Heatmap cell gap.
const CELL_GAP: f32 = 4.0;
/// Heatmap square corner radius.
const CELL_RADIUS: u8 = 4;
/// Height of the month label strip above the heatmap grid.
const MONTH_LABEL_HEIGHT: f32 = 18.0;
/// Height of the full-width token timeline chart.
const TIMELINE_HEIGHT: f32 = 160.0;
/// Number of top models rendered in the breakdown.
const TOP_MODELS: usize = 8;

/// Aggregation shown by the token activity heatmap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ActivityRange {
    /// Tokens per calendar day.
    #[default]
    Daily,
    /// Rolling seven-day token window.
    Weekly,
    /// Running total since the first recorded day.
    Cumulative,
}

impl ActivityRange {
    /// Every range in pill order.
    pub const ALL: [ActivityRange; 3] = [
        ActivityRange::Daily,
        ActivityRange::Weekly,
        ActivityRange::Cumulative,
    ];

    /// Pill label.
    pub fn label(self) -> &'static str {
        match self {
            ActivityRange::Daily => "Daily",
            ActivityRange::Weekly => "Weekly",
            ActivityRange::Cumulative => "Cumulative",
        }
    }

    /// Tooltip description of the aggregated value.
    fn description(self) -> &'static str {
        match self {
            ActivityRange::Daily => "Tokens recorded that day",
            ActivityRange::Weekly => "Tokens in the trailing 7 days",
            ActivityRange::Cumulative => "Tokens since the first record",
        }
    }
}

/// Aggregated totals for one calendar day.
#[derive(Clone)]
struct DayAgg {
    day: i64,
    tokens: u64,
    completions: u64,
}

/// One heatmap cell.
#[derive(Clone, Copy)]
struct HeatCell {
    /// Day number since the unix epoch, or -1 for a blank slot.
    day: i64,
    tokens: u64,
    runs: u64,
}

/// One model aggregate rendered by the breakdown table.
#[derive(Clone)]
struct ModelRow {
    name: String,
    provider: &'static str,
    prompt_tokens: u64,
    think_tokens: u64,
    output_tokens: u64,
    tokens: u64,
    completions: u64,
    speed_sum: f64,
    speed_count: u64,
}

/// One project aggregate rendered by the project breakdown table.
#[derive(Clone)]
struct ProjectRow {
    name: String,
    chats: u64,
    tokens: u64,
    cost: f64,
    last_timestamp: u64,
    last_date: String,
}

/// Cached analytics for the NodBar Stats tab and the Settings Usage tab.
#[derive(Clone)]
pub struct BarStats {
    completions: u64,
    total_tokens: u64,
    peak_tokens: u64,
    longest_chat_minutes: u64,
    current_streak: u64,
    longest_streak: u64,
    heat: Vec<HeatCell>,
    heat_months: Vec<(usize, &'static str)>,
    heat_weeks: usize,
    models: Vec<ModelRow>,
    projects: Vec<ProjectRow>,
    range: ActivityRange,
    by_project: bool,
    reveal: Transition,
}

impl Default for BarStats {
    fn default() -> Self {
        Self {
            completions: 0,
            total_tokens: 0,
            peak_tokens: 0,
            longest_chat_minutes: 0,
            current_streak: 0,
            longest_streak: 0,
            heat: Vec::new(),
            heat_months: Vec::new(),
            heat_weeks: 0,
            models: Vec::new(),
            projects: Vec::new(),
            range: ActivityRange::default(),
            by_project: false,
            reveal: Transition::new(0.0, 10.0),
        }
    }
}

impl BarStats {
    /// Folds persisted usage records into the cached aggregates.
    pub fn build(records: &[HarnessUsage]) -> Self {
        let mut stats = Self::default();
        let mut by_day: BTreeMap<i64, DayAgg> = BTreeMap::new();

        for record in records {
            let day = parse_date(&record.date).unwrap_or(0);
            let tokens = record
                .prompt_tokens
                .saturating_add(record.think_tokens)
                .saturating_add(record.output_tokens);
            stats.completions = stats.completions.saturating_add(1);
            stats.total_tokens = stats.total_tokens.saturating_add(tokens);

            let speed = if record.tokens_per_second > 0.0 {
                record.tokens_per_second
            } else {
                1.0
            };
            let minutes = (tokens as f64 / speed / 60.0).round() as u64;
            stats.longest_chat_minutes = stats.longest_chat_minutes.max(minutes.max(1));

            match by_day.get_mut(&day) {
                Some(entry) => {
                    entry.tokens = entry.tokens.saturating_add(tokens);
                    entry.completions = entry.completions.saturating_add(1);
                }
                None => {
                    by_day.insert(
                        day,
                        DayAgg {
                            day,
                            tokens,
                            completions: 1,
                        },
                    );
                }
            }

            let provider = if record.model.to_ascii_lowercase().contains("gguf") {
                "GGUF"
            } else {
                "Ollama"
            };
            match stats
                .models
                .iter_mut()
                .find(|model| model.name == record.model)
            {
                Some(model) => {
                    model.prompt_tokens = model
                        .prompt_tokens
                        .saturating_add(record.prompt_tokens);
                    model.think_tokens = model.think_tokens.saturating_add(record.think_tokens);
                    model.output_tokens =
                        model.output_tokens.saturating_add(record.output_tokens);
                    model.tokens = model.tokens.saturating_add(tokens);
                    model.completions = model.completions.saturating_add(1);
                    if record.tokens_per_second > 0.0 {
                        model.speed_sum += record.tokens_per_second;
                        model.speed_count = model.speed_count.saturating_add(1);
                    }
                }
                None => stats.models.push(ModelRow {
                    name: record.model.clone(),
                    provider,
                    prompt_tokens: record.prompt_tokens,
                    think_tokens: record.think_tokens,
                    output_tokens: record.output_tokens,
                    tokens,
                    completions: 1,
                    speed_sum: if record.tokens_per_second > 0.0 {
                        record.tokens_per_second
                    } else {
                        0.0
                    },
                    speed_count: if record.tokens_per_second > 0.0 { 1 } else { 0 },
                }),
            }

            match stats
                .projects
                .iter_mut()
                .find(|project| project.name == record.project)
            {
                Some(project) => {
                    project.chats = project.chats.saturating_add(1);
                    project.tokens = project.tokens.saturating_add(tokens);
                    project.cost += record.cost;
                    if record.timestamp >= project.last_timestamp {
                        project.last_timestamp = record.timestamp;
                        project.last_date = record.date.clone();
                    }
                }
                None => stats.projects.push(ProjectRow {
                    name: record.project.clone(),
                    chats: 1,
                    tokens,
                    cost: record.cost,
                    last_timestamp: record.timestamp,
                    last_date: record.date.clone(),
                }),
            }
        }

        stats
            .models
            .sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.name.cmp(&b.name)));
        stats
            .projects
            .sort_by(|a, b| b.tokens.cmp(&a.tokens).then_with(|| a.name.cmp(&b.name)));
        let days: Vec<DayAgg> = by_day.into_values().collect();
        stats.peak_tokens = days.iter().map(|day| day.tokens).max().unwrap_or(0);
        let (current, longest) = streaks(&days);
        stats.current_streak = current;
        stats.longest_streak = longest;
        stats.build_heatmap(&days);
        stats.reveal = Transition::new(0.0, 10.0);
        stats.reveal.set(1.0);
        stats
    }

    /// Number of recorded completions in the cache.
    pub fn completions(&self) -> u64 {
        self.completions
    }

    /// Active token activity aggregation.
    pub fn range(&self) -> ActivityRange {
        self.range
    }

    /// Rebuilds with a preserved activity range.
    pub fn with_range(mut self, range: ActivityRange) -> Self {
        self.range = range;
        self
    }

    /// Builds the Jan..Dec calendar heatmap of the latest recorded year.
    fn build_heatmap(&mut self, days: &[DayAgg]) {
        let Some(last) = days.last() else {
            return;
        };
        let year = year_of(last.day);
        let jan_first = days_from_civil(year, 1, 1);
        let dec_last = days_from_civil(year, 12, 31);
        let start = jan_first - weekday(jan_first);
        let span = (dec_last - start + 1).max(1) as usize;
        let weeks = span.div_ceil(HEAT_ROWS);

        let mut lookup: BTreeMap<i64, (u64, u64)> = BTreeMap::new();
        for day in days {
            lookup.insert(day.day, (day.tokens, day.completions));
        }

        self.heat_weeks = weeks;
        self.heat.clear();
        self.heat.reserve(weeks * HEAT_ROWS);
        for cell in 0..weeks * HEAT_ROWS {
            let day = start + cell as i64;
            if day < jan_first || day > dec_last {
                self.heat.push(HeatCell {
                    day: -1,
                    tokens: 0,
                    runs: 0,
                });
                continue;
            }
            let (tokens, runs) = lookup.get(&day).copied().unwrap_or((0, 0));
            self.heat.push(HeatCell { day, tokens, runs });
        }

        self.heat_months.clear();
        for month in 1..=12u32 {
            let first = days_from_civil(year, month, 1);
            let week = ((first - start) / 7).max(0) as usize;
            self.heat_months.push((week, month_name(month)));
        }
    }

    /// Renders the analytics body inside the caller's scroll area.
    pub fn body(&mut self, ui: &mut egui::Ui) {
        if self.completions == 0 {
            empty_state(ui);
            return;
        }

        let moving = self.reveal.update(animations::dt(ui.ctx()));

        column(ui, |ui| {
            // Every section stacks vertically at full content width.
            ui.vertical(|ui| {
                overview(ui, self);
                ui.add_space(24.0);
                token_activity(ui, self);
                ui.add_space(24.0);
                insights(ui, self);
                ui.add_space(24.0);
                top_models(ui, &self.models);
                ui.add_space(24.0);
                projects_table(ui, &self.projects);
            });
        });

        animations::repaint_while(ui.ctx(), moving);
    }

    /// Renders the rich analytics dashboard inside its own scroll area.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        if self.completions == 0 {
            empty_state(ui);
            return;
        }

        egui::ScrollArea::vertical()
            .id_salt("nod_bar_stats_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                self.body(ui);
            });
    }
}

/// Centers a full-width analytics column at `max_width: 960.0`.
pub fn column<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let width = ui.available_width().min(MAX_WIDTH);
    ui.with_layout(Layout::top_down(egui::Align::Center), |ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(width, 0.0),
            Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_width(width);
                add(ui)
            },
        )
        .inner
    })
    .inner
}

/// Borderless tonal card surface shared by every analytics section.
pub fn card_surface() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD_BG)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(18))
        .inner_margin(egui::Margin::same(22))
}

/// Pill action button used by the dataset controls and the range tabs.
pub fn pill_button(ui: &mut egui::Ui, label: &str, danger: bool) -> egui::Response {
    let (fill, text_color) = if danger {
        (palette::tile(), palette::danger())
    } else {
        (palette::tile_hover(), palette::text())
    };
    let response = ui.add(
        egui::Button::new(
            RichText::new(label)
                .size(11.0)
                .strong()
                .color(text_color),
        )
        .fill(fill)
        .stroke(Stroke::NONE)
        .corner_radius(CornerRadius::same(255))
        .min_size(Vec2::new(0.0, 30.0)),
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Overview row with the five reference headline counters.
fn overview(ui: &mut egui::Ui, stats: &BarStats) {
    let metrics = [
        (fmt_num(stats.total_tokens), "Lifetime tokens"),
        (fmt_num(stats.peak_tokens), "Peak tokens"),
        (
            format!("{} min", fmt_num(stats.longest_chat_minutes)),
            "Longest active chat",
        ),
        (fmt_num(stats.current_streak), "Current streak"),
        (fmt_num(stats.longest_streak), "Longest streak"),
    ];
    let gap = 14.0;
    let width = ((ui.available_width() - gap * 4.0) / 5.0).max(56.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (value, label) in metrics {
            ui.allocate_ui_with_layout(
                Vec2::new(width, 72.0),
                Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.add_space(2.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(value)
                                .size(26.0)
                                .strong()
                                .color(palette::text()),
                        )
                        .wrap_mode(egui::TextWrapMode::Extend),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(label)
                            .size(11.5)
                            .color(palette::text_muted()),
                    );
                },
            );
        }
    });
}

/// Token activity card: full-width heatmap plus the token timeline chart.
fn token_activity(ui: &mut egui::Ui, stats: &mut BarStats) {
    card_surface().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let mut chosen = None;
        let mut toggle_projects = false;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Token activity")
                    .size(15.0)
                    .strong()
                    .color(palette::text()),
            );
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                if range_pill(ui, "By Project", stats.by_project).clicked() {
                    toggle_projects = true;
                }
                for range in ActivityRange::ALL.iter().rev() {
                    if range_pill(ui, range.label(), *range == stats.range).clicked()
                        && *range != stats.range
                    {
                        chosen = Some(*range);
                    }
                }
            });
        });
        if let Some(range) = chosen {
            stats.range = range;
            ui.ctx().request_repaint();
        }
        if toggle_projects {
            stats.by_project = !stats.by_project;
            ui.ctx().request_repaint();
        }
        ui.add_space(16.0);
        heatmap(ui, stats);
        ui.add_space(16.0);
        if stats.by_project {
            project_chart(ui, &stats.projects);
        } else {
            timeline(ui, stats);
        }
    });
}

/// Daily / Weekly / Cumulative / By Project pill tab.
fn range_pill(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let (fill, text_color) = if selected {
        (palette::tile_hover(), palette::text())
    } else {
        (Color32::TRANSPARENT, palette::text_dim())
    };
    let response = ui.add(
        egui::Button::new(RichText::new(label).size(11.0).color(text_color))
            .fill(fill)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(255))
            .min_size(Vec2::new(0.0, 26.0)),
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Wide rounded-square calendar heatmap with Jan..Dec labels and exact tooltips.
fn heatmap(ui: &mut egui::Ui, stats: &BarStats) {
    if stats.heat.is_empty() {
        return;
    }
    let weeks = stats.heat_weeks.max(1);
    let width = ui.available_width();
    let cell = ((width - (weeks as f32 - 1.0) * CELL_GAP) / weeks as f32).clamp(3.0, 14.0);
    let grid_width = weeks as f32 * cell + (weeks as f32 - 1.0) * CELL_GAP;
    let height =
        MONTH_LABEL_HEIGHT + HEAT_ROWS as f32 * cell + (HEAT_ROWS as f32 - 1.0) * CELL_GAP;

    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    let origin = egui::pos2(
        rect.left() + ((width - grid_width) * 0.5).max(0.0),
        rect.top() + MONTH_LABEL_HEIGHT,
    );

    for (week, label) in &stats.heat_months {
        let x = origin.x + *week as f32 * (cell + CELL_GAP);
        painter.text(
            egui::pos2(x, rect.top()),
            Align2::LEFT_TOP,
            *label,
            FontId::proportional(10.0),
            palette::text_dim(),
        );
    }

    let max = range_max(stats);
    let grow = stats.reveal.value().clamp(0.0, 1.0);
    let mut running = 0u64;
    for week in 0..weeks {
        for row in 0..HEAT_ROWS {
            let index = week * HEAT_ROWS + row;
            let Some(data) = stats.heat.get(index).copied() else {
                continue;
            };
            if data.day >= 0 {
                running = running.saturating_add(data.tokens);
            }
            if data.day < 0 {
                continue;
            }
            let value = range_value(&stats.heat, index, running, stats.range);
            let cell_rect = Rect::from_min_size(
                egui::pos2(
                    origin.x + week as f32 * (cell + CELL_GAP),
                    origin.y + row as f32 * (cell + CELL_GAP),
                ),
                Vec2::splat(cell),
            );
            painter.rect_filled(
                cell_rect,
                CornerRadius::same(CELL_RADIUS),
                heat_color(value, max, grow),
            );
            let response = ui.interact(
                cell_rect,
                Id::new(("nod_bar_heat", week, row)),
                Sense::hover(),
            );
            if response.hovered() {
                painter.rect_stroke(
                    cell_rect,
                    CornerRadius::same(CELL_RADIUS),
                    Stroke::new(1.0_f32, palette::accent()),
                    StrokeKind::Outside,
                );
            }
            tooltip(
                response,
                &date_label(data.day),
                &format!("{} tokens", fmt_num(value)),
                &[
                    stats.range.description().to_owned(),
                    format!("{} messages", fmt_num(data.runs)),
                ],
            );
        }
    }
}

/// Full-width token timeline painted as a smooth area with exact Y-axis ticks.
fn timeline(ui: &mut egui::Ui, stats: &BarStats) {
    let points = timeline_points(stats);
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), TIMELINE_HEIGHT),
        Sense::hover(),
    );
    if points.is_empty() {
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "No token activity recorded yet",
            FontId::proportional(11.0),
            palette::text_dim(),
        );
        return;
    }

    let gutter = 74.0;
    let label_height = 16.0;
    let plot = Rect::from_min_max(
        egui::pos2(rect.left() + gutter, rect.top() + 8.0),
        egui::pos2(rect.right() - 2.0, rect.bottom() - label_height),
    );
    if plot.width() <= 1.0 || plot.height() <= 1.0 {
        return;
    }
    let painter = ui.painter().with_clip_rect(rect);
    let max = points.iter().map(|(_, value)| *value).max().unwrap_or(1).max(1);

    for step in 0..=4 {
        let fraction = step as f32 / 4.0;
        let y = plot.bottom() - plot.height() * fraction;
        painter.line_segment(
            [egui::pos2(plot.left(), y), egui::pos2(plot.right(), y)],
            Stroke::new(1.0_f32, HAIRLINE),
        );
        let tick = (max as f64 * fraction as f64).round() as u64;
        painter.text(
            egui::pos2(rect.left() + gutter - 8.0, y),
            Align2::RIGHT_CENTER,
            fmt_num(tick),
            FontId::proportional(9.0),
            palette::text_dim(),
        );
    }

    for (week, label) in &stats.heat_months {
        let t = (*week as f32 + 0.5) / stats.heat_weeks.max(1) as f32;
        let x = plot.left() + plot.width() * t;
        painter.text(
            egui::pos2(x, plot.bottom() + 4.0),
            Align2::LEFT_TOP,
            *label,
            FontId::proportional(9.0),
            palette::text_dim(),
        );
    }

    let last = (points.len() - 1).max(1) as f32;
    let position = |index: usize, value: u64| {
        let x = plot.left() + plot.width() * (index as f32 / last);
        let y = plot.bottom() - plot.height() * (value as f32 / max as f32);
        egui::pos2(x, y)
    };

    let grow = stats.reveal.value().clamp(0.0, 1.0);
    let accent = palette::accent();
    let fill = Color32::from_rgba_unmultiplied(
        accent.r(),
        accent.g(),
        accent.b(),
        (44.0 * grow) as u8,
    );
    for index in 1..points.len() {
        let previous = position(index - 1, points[index - 1].1);
        let current = position(index, points[index].1);
        painter.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(previous.x, plot.bottom()),
                previous,
                current,
                egui::pos2(current.x, plot.bottom()),
            ],
            fill,
            Stroke::NONE,
        ));
    }
    let line: Vec<egui::Pos2> = points
        .iter()
        .enumerate()
        .map(|(index, (_, value))| position(index, *value))
        .collect();
    painter.add(egui::Shape::line(line, Stroke::new(1.6_f32, accent)));
    painter.line_segment(
        [plot.left_bottom(), plot.right_bottom()],
        Stroke::new(1.0_f32, HAIRLINE),
    );

    let hover = response.hover_pos().filter(|pos| plot.contains(*pos));
    if let Some(cursor) = hover {
        let fraction = ((cursor.x - plot.left()) / plot.width()).clamp(0.0, 1.0);
        let index = ((fraction * last).round() as usize).min(points.len() - 1);
        let (day, value) = points[index];
        let point = position(index, value);
        painter.line_segment(
            [
                egui::pos2(point.x, plot.top()),
                egui::pos2(point.x, plot.bottom()),
            ],
            Stroke::new(1.0_f32, HAIRLINE),
        );
        painter.circle_filled(point, 3.5, accent);
        painter.circle_stroke(point, 3.5, Stroke::new(1.5_f32, palette::text()));
        let _ = response.on_hover_ui(|ui| {
            tooltip_frame(
                ui,
                &date_label(day),
                &format!("{} tokens", fmt_num(value)),
                &[stats.range.description().to_owned()],
            );
        });
    }
}

/// Full-width per-project token bars shown when "By Project" is active.
fn project_chart(ui: &mut egui::Ui, projects: &[ProjectRow]) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), TIMELINE_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter().with_clip_rect(rect);
    if projects.is_empty() {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "No project activity recorded yet",
            FontId::proportional(11.0),
            palette::text_dim(),
        );
        return;
    }

    let total = projects
        .iter()
        .map(|project| project.tokens)
        .sum::<u64>()
        .max(1);
    let shown: Vec<&ProjectRow> = projects.iter().take(TOP_MODELS).collect();
    let row_height = (rect.height() / shown.len() as f32).max(18.0);
    let name_width = 170.0;
    let value_width = 120.0;
    let track_left = rect.left() + name_width;
    let track_right = (rect.right() - value_width).max(track_left + 8.0);

    for (index, project) in shown.iter().enumerate() {
        let y = rect.top() + index as f32 * row_height;
        let center_y = y + row_height * 0.5;
        let name_clip = Rect::from_min_max(
            egui::pos2(rect.left(), y),
            egui::pos2(rect.left() + name_width, y + row_height),
        );
        painter.with_clip_rect(name_clip).text(
            egui::pos2(rect.left(), center_y),
            Align2::LEFT_CENTER,
            &project.name,
            FontId::proportional(10.5),
            palette::text(),
        );
        let track = Rect::from_min_max(
            egui::pos2(track_left, center_y - 3.0),
            egui::pos2(track_right, center_y + 3.0),
        );
        painter.rect_filled(track, CornerRadius::same(255), HAIRLINE);
        let ratio = (project.tokens as f32 / total as f32).clamp(0.0, 1.0);
        let fill = Rect::from_min_max(
            track.left_top(),
            egui::pos2(track.left() + track.width() * ratio, track.bottom()),
        );
        painter.rect_filled(fill, CornerRadius::same(255), palette::accent());
        painter.text(
            egui::pos2(rect.right(), center_y),
            Align2::RIGHT_CENTER,
            format!("{} tokens", fmt_num(project.tokens)),
            FontId::proportional(10.0),
            palette::text_muted(),
        );
    }
}

/// Activity insight table with alternating tonal rows.
fn insights(ui: &mut egui::Ui, stats: &BarStats) {
    card_surface().show(ui, |ui| {
        ui.set_width(ui.available_width());
        card_title(ui, "Activity insights");
        ui.add_space(10.0);

        let average = if stats.completions == 0 {
            0
        } else {
            stats.total_tokens / stats.completions
        };
        let active_days = stats
            .heat
            .iter()
            .filter(|cell| cell.day >= 0 && cell.tokens > 0)
            .count() as u64;
        let columns = [
            ("Insight", 0.0, 0.62, ColAlign::Left),
            ("Value", 0.62, 0.38, ColAlign::Right),
        ];
        table_header(ui, &columns);

        let rows = [
            ("Models", fmt_num(stats.models.len() as u64)),
            ("Average tokens per chat", fmt_num(average)),
            ("Total chats", fmt_num(stats.completions)),
            ("Active days", fmt_num(active_days)),
            ("Total tokens", fmt_num(stats.total_tokens)),
            ("Peak tokens", fmt_num(stats.peak_tokens)),
        ];
        for (index, (label, value)) in rows.iter().enumerate() {
            let row = allocate_row(ui, index % 2 == 1, 32.0);
            paint_cell(
                ui,
                row,
                0.0,
                0.62,
                ColAlign::Left,
                label,
                10.5,
                palette::text_muted(),
            );
            paint_cell(
                ui,
                row,
                0.62,
                0.38,
                ColAlign::Right,
                value,
                10.5,
                palette::text(),
            );
        }
    });
}

/// Top models table with provider, token split, speed and share pill bars.
fn top_models(ui: &mut egui::Ui, models: &[ModelRow]) {
    card_surface().show(ui, |ui| {
        ui.set_width(ui.available_width());
        card_title(ui, "Top models");
        ui.add_space(10.0);

        let columns = [
            ("Model", 0.0, 0.24, ColAlign::Left),
            ("Provider", 0.25, 0.10, ColAlign::Left),
            ("Messages", 0.36, 0.09, ColAlign::Right),
            (
                "Prompt / Think / Output Tokens",
                0.46,
                0.21,
                ColAlign::Right,
            ),
            ("Avg Speed (tok/s)", 0.68, 0.12, ColAlign::Right),
            ("Token Share", 0.81, 0.19, ColAlign::Left),
        ];
        table_header(ui, &columns);

        let shown: Vec<&ModelRow> = models.iter().take(TOP_MODELS).collect();
        if shown.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new("No model activity recorded yet.")
                    .size(11.0)
                    .color(palette::text_dim()),
            );
            return;
        }
        let total = models
            .iter()
            .map(|model| model.tokens)
            .sum::<u64>()
            .max(1);
        for (index, model) in shown.iter().enumerate() {
            let row = allocate_row(ui, index % 2 == 1, 34.0);
            paint_cell(
                ui,
                row,
                0.0,
                0.24,
                ColAlign::Left,
                &model.name,
                10.5,
                palette::text(),
            );
            paint_cell(
                ui,
                row,
                0.25,
                0.10,
                ColAlign::Left,
                model.provider,
                10.0,
                palette::text_muted(),
            );
            paint_cell(
                ui,
                row,
                0.36,
                0.09,
                ColAlign::Right,
                &fmt_num(model.completions),
                10.5,
                palette::text(),
            );
            paint_cell(
                ui,
                row,
                0.46,
                0.21,
                ColAlign::Right,
                &format!(
                    "{} / {} / {}",
                    fmt_num(model.prompt_tokens),
                    fmt_num(model.think_tokens),
                    fmt_num(model.output_tokens)
                ),
                9.5,
                palette::text_muted(),
            );
            let average = if model.speed_count == 0 {
                0.0
            } else {
                model.speed_sum / model.speed_count as f64
            };
            paint_cell(
                ui,
                row,
                0.68,
                0.12,
                ColAlign::Right,
                &format!("{} tok/s", fmt_num(average.round() as u64)),
                10.0,
                palette::text(),
            );
            paint_share(
                ui,
                row,
                0.81,
                0.19,
                model.tokens as f32 / total as f32,
            );
        }
    });
}

/// Projects breakdown table with chats, tokens, cost and last activity.
fn projects_table(ui: &mut egui::Ui, projects: &[ProjectRow]) {
    card_surface().show(ui, |ui| {
        ui.set_width(ui.available_width());
        card_title(ui, "By Project");
        ui.add_space(10.0);

        let columns = [
            ("Project Name", 0.0, 0.38, ColAlign::Left),
            ("Chats", 0.38, 0.11, ColAlign::Right),
            ("Total Tokens", 0.49, 0.19, ColAlign::Right),
            ("Simulated Cost", 0.68, 0.15, ColAlign::Right),
            ("Last Active", 0.84, 0.16, ColAlign::Right),
        ];
        table_header(ui, &columns);

        if projects.is_empty() {
            ui.add_space(6.0);
            ui.label(
                RichText::new("No project activity recorded yet.")
                    .size(11.0)
                    .color(palette::text_dim()),
            );
            return;
        }
        for (index, project) in projects.iter().enumerate() {
            let row = allocate_row(ui, index % 2 == 1, 34.0);
            paint_cell(
                ui,
                row,
                0.0,
                0.38,
                ColAlign::Left,
                &project.name,
                10.5,
                palette::text(),
            );
            paint_cell(
                ui,
                row,
                0.38,
                0.11,
                ColAlign::Right,
                &fmt_num(project.chats),
                10.5,
                palette::text(),
            );
            paint_cell(
                ui,
                row,
                0.49,
                0.19,
                ColAlign::Right,
                &fmt_num(project.tokens),
                10.5,
                palette::text(),
            );
            paint_cell(
                ui,
                row,
                0.68,
                0.15,
                ColAlign::Right,
                &fmt_cost(project.cost),
                10.0,
                palette::text_muted(),
            );
            paint_cell(
                ui,
                row,
                0.84,
                0.16,
                ColAlign::Right,
                &project.last_date,
                10.0,
                palette::text_dim(),
            );
        }
    });
}

/// Column alignment inside the painted analytics tables.
#[derive(Clone, Copy)]
enum ColAlign {
    Left,
    Right,
}

/// Allocates one table row and paints its subtle alternating surface.
fn allocate_row(ui: &mut egui::Ui, striped: bool, height: f32) -> Rect {
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    if striped {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), STRIPE);
    }
    rect
}

/// Paints one table header row.
fn table_header(ui: &mut egui::Ui, columns: &[(&str, f32, f32, ColAlign)]) {
    let row = allocate_row(ui, false, 26.0);
    for (label, start, width, align) in columns {
        paint_cell(
            ui,
            row,
            *start,
            *width,
            *align,
            label,
            9.5,
            palette::text_dim(),
        );
    }
}

/// Paints a clipped table cell.
fn paint_cell(
    ui: &egui::Ui,
    row: Rect,
    start: f32,
    width: f32,
    align: ColAlign,
    text: &str,
    size: f32,
    color: Color32,
) {
    let total = row.width();
    let left = row.left() + total * start;
    let right = left + total * width;
    let (x, align2) = match align {
        ColAlign::Left => (left, Align2::LEFT_CENTER),
        ColAlign::Right => (right - 2.0, Align2::RIGHT_CENTER),
    };
    let clip = Rect::from_min_max(
        egui::pos2(left, row.top()),
        egui::pos2(right, row.bottom()),
    );
    ui.painter().with_clip_rect(clip).text(
        egui::pos2(x, row.center().y),
        align2,
        text,
        FontId::proportional(size),
        color,
    );
}

/// Paints the horizontal token share pill bar with its grouped percentage.
fn paint_share(ui: &egui::Ui, row: Rect, start: f32, width: f32, share: f32) {
    let total = row.width();
    let left = row.left() + total * start;
    let right = left + total * width;
    let label_width = 44.0;
    let bar_right = (right - label_width).max(left + 8.0);
    let track = Rect::from_min_max(
        egui::pos2(left, row.center().y - 3.0),
        egui::pos2(bar_right, row.center().y + 3.0),
    );
    let painter = ui.painter();
    painter.rect_filled(track, CornerRadius::same(255), HAIRLINE);
    let ratio = share.clamp(0.0, 1.0);
    let fill = Rect::from_min_max(
        track.left_top(),
        egui::pos2(track.left() + track.width() * ratio, track.bottom()),
    );
    painter.rect_filled(fill, CornerRadius::same(255), palette::accent());
    painter.text(
        egui::pos2(right, row.center().y),
        Align2::RIGHT_CENTER,
        format!("{} %", fmt_num((ratio * 100.0).round() as u64)),
        FontId::proportional(9.5),
        palette::text_muted(),
    );
}

/// Section title inside a card.
fn card_title(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .size(15.0)
            .strong()
            .color(palette::text()),
    );
}

/// Builds the value series used by the full-width timeline chart.
fn timeline_points(stats: &BarStats) -> Vec<(i64, u64)> {
    let mut points = Vec::with_capacity(stats.heat.len());
    let mut running = 0u64;
    for (index, cell) in stats.heat.iter().enumerate() {
        if cell.day < 0 {
            continue;
        }
        running = running.saturating_add(cell.tokens);
        points.push((
            cell.day,
            range_value(&stats.heat, index, running, stats.range),
        ));
    }
    points
}

/// Value of one cell for the active aggregation.
fn range_value(
    heat: &[HeatCell],
    index: usize,
    running: u64,
    range: ActivityRange,
) -> u64 {
    if heat.is_empty() {
        return 0;
    }
    match range {
        ActivityRange::Daily => heat.get(index).map(|cell| cell.tokens).unwrap_or(0),
        ActivityRange::Weekly => {
            let start = index.saturating_sub(6);
            heat[start..=index.min(heat.len().saturating_sub(1))]
                .iter()
                .filter(|cell| cell.day >= 0)
                .map(|cell| cell.tokens)
                .sum()
        }
        ActivityRange::Cumulative => running,
    }
}

/// Largest aggregated value of the active range.
fn range_max(stats: &BarStats) -> u64 {
    let mut max = 1u64;
    let mut running = 0u64;
    for (index, cell) in stats.heat.iter().enumerate() {
        if cell.day < 0 {
            continue;
        }
        running = running.saturating_add(cell.tokens);
        max = max.max(range_value(&stats.heat, index, running, stats.range));
    }
    max
}

/// Dark tooltip attached to heatmap cells.
fn tooltip(response: egui::Response, title: &str, value: &str, lines: &[String]) {
    response.on_hover_ui(|ui| {
        tooltip_frame(ui, title, value, lines);
    });
}

/// Shared dark tooltip surface with the exact grouped number.
fn tooltip_frame(ui: &mut egui::Ui, title: &str, value: &str, lines: &[String]) {
    egui::Frame::new()
        .fill(Color32::from_rgb(0x0A, 0x0A, 0x0F))
        .corner_radius(CornerRadius::same(10))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(0x2A, 0x27, 0x3D)))
        .inner_margin(egui::Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_max_width(220.0);
            ui.label(
                RichText::new(title)
                    .size(9.0)
                    .color(palette::text_dim()),
            );
            ui.label(
                RichText::new(value)
                    .size(12.0)
                    .strong()
                    .color(palette::text()),
            );
            for line in lines {
                ui.label(
                    RichText::new(line)
                        .size(9.0)
                        .color(palette::text_muted()),
                );
            }
        });
}

/// Formats a simulated cost as whole dollars and cents.
fn fmt_cost(cost: f64) -> String {
    if !cost.is_finite() || cost <= 0.0 {
        return "$0.00".to_owned();
    }
    let cents = (cost * 100.0).round() as u64;
    format!("${}.{:02}", fmt_num(cents / 100), cents % 100)
}

fn empty_state(ui: &mut egui::Ui) {
    ui.vertical_centered(|ui| {
        ui.add_space(40.0);
        ui.label(
            RichText::new("No usage recorded yet")
                .size(12.0)
                .strong()
                .color(palette::text_muted()),
        );
        ui.add_space(3.0);
        ui.label(
            RichText::new("Run the agent to populate the NodCode usage analytics.")
                .size(10.0)
                .color(palette::text_dim()),
        );
    });
}

/// Current and longest consecutive-day streaks, in days.
fn streaks(days: &[DayAgg]) -> (u64, u64) {
    let active: Vec<i64> = days
        .iter()
        .filter(|day| day.tokens > 0)
        .map(|day| day.day)
        .collect();
    if active.is_empty() {
        return (0, 0);
    }
    let mut longest = 1u64;
    let mut run = 1u64;
    for pair in active.windows(2) {
        if pair[1] == pair[0] + 1 {
            run += 1;
        } else {
            run = 1;
        }
        longest = longest.max(run);
    }
    let mut current = 1u64;
    for pair in active.windows(2).rev() {
        if pair[1] == pair[0] + 1 {
            current += 1;
        } else {
            break;
        }
    }
    (current, longest)
}

/// Heatmap intensity from the empty square to the accent, faded by `grow`.
fn heat_color(tokens: u64, max: u64, grow: f32) -> Color32 {
    if tokens == 0 || max == 0 {
        return HEAT_EMPTY;
    }
    let ratio = (tokens as f32 / max as f32).powf(0.55) * grow.clamp(0.0, 1.0);
    let from = HEAT_EMPTY;
    let to = palette::accent_deep();
    let mix = |a: u8, b: u8| -> u8 {
        (a as f32 + (b as f32 - a as f32) * ratio)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color32::from_rgb(
        mix(from.r(), to.r()),
        mix(from.g(), to.g()),
        mix(from.b(), to.b()),
    )
}

/// Monday-first weekday index for a day number.
fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

/// Short month name for a month number.
fn month_name(month: u32) -> &'static str {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov",
        "Dec",
    ];
    MONTHS
        .get((month.saturating_sub(1)) as usize)
        .copied()
        .unwrap_or("Jan")
}

/// Year for a day number since the unix epoch.
fn year_of(day: i64) -> i64 {
    date_label(day)
        .get(0..4)
        .and_then(|year| year.parse::<i64>().ok())
        .unwrap_or(1970)
}

/// Parses `YYYY-MM-DD` into a day number since the unix epoch.
fn parse_date(date: &str) -> Option<i64> {
    let mut parts = date.split('-');
    let year: i64 = parts.next()?.parse().ok()?;
    let month: u32 = parts.next()?.parse().ok()?;
    let day: u32 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(days_from_civil(year, month, day))
}

/// Converts a civil date into a day number since 1970-01-01.
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = (if year >= 0 { year } else { year - 399 }) / 400;
    let year_of_era = year - era * 400;
    let shifted_month = (month as i64 + 9) % 12;
    let day_of_year = (153 * shifted_month + 2) / 5 + day as i64 - 1;
    let day_of_era =
        year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Converts a day number since the epoch into `YYYY-MM-DD`.
fn date_label(day: i64) -> String {
    let shifted = day + 719_468;
    let era = (if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    }) / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year =
        day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day_of_month = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    format!("{year:04}-{month:02}-{day_of_month:02}")
}
