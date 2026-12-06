#![allow(dead_code)]

// NodCode-style AI model usage and token analytics for NodHarness.
//
// The panel is a read-only projection over the append-only global usage
// dataset at `~/.nodcode/db/harness_usage.jsonl`. It never touches the disk:
// `HarnessDb` loads the records and `StatsView::build` turns them into compact
// aggregates.
//
// Every bar, pill and timeline column is animated through `animations` with the
// global 280 Hz frame delta, so filter changes and live completions settle at
// the same speed on every display. Every number is rendered with `fmt_num`.
use std::collections::BTreeSet;

use egui::{
    Align, Color32, CornerRadius, Layout, Rect, RichText, Sense, Stroke, Vec2,
};

use crate::modules::animations::{self, Transition};
use crate::modules::fmt_num::fmt_num;
use crate::modules::theme::palette;

use super::harness_db::{HarnessTotals, HarnessUsage};

/// Output token color.
const OUTPUT_COLOR: Color32 = Color32::from_rgb(0x22, 0xD3, 0xEE);
/// Transition speed for chart growth.
const BAR_SPEED: f32 = 9.0;
/// Transition speed for the scope pills.
const PILL_SPEED: f32 = 18.0;

/// Timeframe scope of the analytics dashboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    /// One timeline column per calendar day.
    #[default]
    Daily,
    /// One timeline column per project.
    ByProject,
    /// One combined all-time column.
    AllTime,
}

impl Scope {
    /// Pills in display order.
    pub const ALL: [Scope; 3] = [Scope::Daily, Scope::ByProject, Scope::AllTime];

    pub fn label(self) -> &'static str {
        match self {
            Scope::Daily => "Daily",
            Scope::ByProject => "By Project",
            Scope::AllTime => "All-Time",
        }
    }
}

/// Backend family used by the model breakdown legend.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ModelFamily {
    /// A `.gguf` file dropped into the window or opened from disk.
    Gguf,
    /// A model served by Ollama.
    Ollama,
    /// A model served by llama.cpp.
    #[default]
    LlamaCpp,
}

impl ModelFamily {
    pub const ALL: [ModelFamily; 3] =
        [ModelFamily::Gguf, ModelFamily::Ollama, ModelFamily::LlamaCpp];

    pub fn label(self) -> &'static str {
        match self {
            ModelFamily::Gguf => "custom .gguf",
            ModelFamily::Ollama => "Ollama",
            ModelFamily::LlamaCpp => "llama.cpp",
        }
    }

    pub fn color(self) -> Color32 {
        match self {
            ModelFamily::Gguf => palette::accent(),
            ModelFamily::Ollama => palette::ok(),
            ModelFamily::LlamaCpp => palette::warn(),
        }
    }

    pub fn index(self) -> usize {
        match self {
            ModelFamily::Gguf => 0,
            ModelFamily::Ollama => 1,
            ModelFamily::LlamaCpp => 2,
        }
    }

    /// Infers the family from the model name recorded in the dataset.
    pub fn detect(name: &str) -> Self {
        let lower = name.to_ascii_lowercase();
        if lower.contains("gguf") || lower.starts_with("local:") {
            ModelFamily::Gguf
        } else if lower.starts_with("ollama") || lower.contains(':') {
            ModelFamily::Ollama
        } else {
            ModelFamily::LlamaCpp
        }
    }
}

/// Per-model aggregate rendered by the breakdown bars.
#[derive(Clone, Debug)]
pub struct ModelStat {
    pub model: String,
    pub family: ModelFamily,
    pub completions: u64,
    pub prompt_tokens: u64,
    pub think_tokens: u64,
    pub output_tokens: u64,
    pub cost: f64,
    pub speed_sum: f64,
    pub speed_count: u64,
    pub tool_calls: u64,
}

impl Default for ModelStat {
    fn default() -> Self {
        Self {
            model: String::new(),
            family: ModelFamily::LlamaCpp,
            completions: 0,
            prompt_tokens: 0,
            think_tokens: 0,
            output_tokens: 0,
            cost: 0.0,
            speed_sum: 0.0,
            speed_count: 0,
            tool_calls: 0,
        }
    }
}

impl ModelStat {
    /// Total tokens across prompt, reasoning and output.
    pub fn tokens(&self) -> u64 {
        self.prompt_tokens
            .saturating_add(self.think_tokens)
            .saturating_add(self.output_tokens)
    }

    /// Average measured decoding speed.
    pub fn speed(&self) -> f64 {
        if self.speed_count == 0 {
            0.0
        } else {
            self.speed_sum / self.speed_count as f64
        }
    }
}

/// One compact usage record kept in memory.
#[derive(Clone, Debug)]
struct Record {
    date: String,
    project: String,
    model: String,
    prompt: u64,
    think: u64,
    output: u64,
    cost: f64,
    speed: f64,
    tools: u64,
}

impl Record {
    fn from_usage(usage: &HarnessUsage) -> Self {
        Self {
            date: usage.date.clone(),
            project: usage.project.clone(),
            model: usage.model.clone(),
            prompt: usage.prompt_tokens,
            think: usage.think_tokens,
            output: usage.output_tokens,
            cost: usage.cost,
            speed: usage.tokens_per_second,
            tools: usage.tools.len() as u64,
        }
    }

    fn tokens(&self) -> u64 {
        self.prompt
            .saturating_add(self.think)
            .saturating_add(self.output)
    }
}

/// One timeline column.
#[derive(Clone, Debug, Default)]
struct Bucket {
    label: String,
    prompt: u64,
    think: u64,
    output: u64,
    cost: f64,
    completions: u64,
    tools: u64,
}

impl Bucket {
    fn tokens(&self) -> u64 {
        self.prompt
            .saturating_add(self.think)
            .saturating_add(self.output)
    }
}

/// Filtered dashboard data.
#[derive(Clone, Debug, Default)]
struct ViewData {
    totals: HarnessTotals,
    tool_calls: u64,
    models: Vec<ModelStat>,
    buckets: Vec<Bucket>,
}

/// Cached statistics panel state and animated UI values.
#[derive(Clone, Debug)]
pub struct StatsView {
    /// Unfiltered totals, kept for the harness session footer.
    pub totals: HarnessTotals,
    /// Unfiltered model aggregates.
    pub models: Vec<ModelStat>,
    records: Vec<Record>,
    model_names: Vec<String>,
    scope: Scope,
    model_filter: Option<String>,
    view: ViewData,
    scope_glow: [Transition; 3],
    model_glow: Vec<Transition>,
    timeline_glow: Vec<Transition>,
}

impl Default for StatsView {
    fn default() -> Self {
        Self {
            totals: HarnessTotals::default(),
            models: Vec::new(),
            records: Vec::new(),
            model_names: Vec::new(),
            scope: Scope::Daily,
            model_filter: None,
            view: ViewData::default(),
            scope_glow: [Transition::new(0.0, PILL_SPEED); 3],
            model_glow: Vec::new(),
            timeline_glow: Vec::new(),
        }
    }
}

impl StatsView {
    /// Builds the cached aggregates from persisted records.
    pub fn build(records: &[HarnessUsage]) -> Self {
        let mut view = Self::default();
        view.records = records.iter().map(Record::from_usage).collect();
        let mut names = BTreeSet::new();
        for record in &view.records {
            names.insert(record.model.clone());
        }
        view.model_names = names.into_iter().collect();
        view.rebuild();
        view
    }

    /// Recomputes the filtered view and restarts the chart transitions.
    fn rebuild(&mut self) {
        let mut totals = HarnessTotals::default();
        let mut tool_calls = 0u64;
        let mut speed_sum = 0.0;
        let mut speed_count = 0u64;
        let mut models: Vec<ModelStat> = Vec::new();
        let mut buckets: Vec<Bucket> = Vec::new();

        for record in &self.records {
            if let Some(filter) = self.model_filter.as_ref() {
                if &record.model != filter {
                    continue;
                }
            }

            totals.completions += 1;
            totals.prompt_tokens = totals.prompt_tokens.saturating_add(record.prompt);
            totals.think_tokens = totals.think_tokens.saturating_add(record.think);
            totals.output_tokens = totals.output_tokens.saturating_add(record.output);
            totals.cost += record.cost;
            tool_calls = tool_calls.saturating_add(record.tools);
            if record.speed > 0.0 {
                speed_sum += record.speed;
                speed_count += 1;
            }

            let model_index = match models.iter().position(|stat| stat.model == record.model) {
                Some(index) => index,
                None => {
                    models.push(ModelStat {
                        model: record.model.clone(),
                        family: ModelFamily::detect(&record.model),
                        ..ModelStat::default()
                    });
                    models.len() - 1
                }
            };
            if let Some(stat) = models.get_mut(model_index) {
                stat.completions += 1;
                stat.prompt_tokens = stat.prompt_tokens.saturating_add(record.prompt);
                stat.think_tokens = stat.think_tokens.saturating_add(record.think);
                stat.output_tokens = stat.output_tokens.saturating_add(record.output);
                stat.cost += record.cost;
                stat.tool_calls = stat.tool_calls.saturating_add(record.tools);
                if record.speed > 0.0 {
                    stat.speed_sum += record.speed;
                    stat.speed_count += 1;
                }
            }

            let label = match self.scope {
                Scope::Daily => record.date.clone(),
                Scope::ByProject => record.project.clone(),
                Scope::AllTime => "All time".to_owned(),
            };
            let bucket_index = match buckets.iter().position(|bucket| bucket.label == label) {
                Some(index) => index,
                None => {
                    buckets.push(Bucket {
                        label,
                        ..Bucket::default()
                    });
                    buckets.len() - 1
                }
            };
            if let Some(bucket) = buckets.get_mut(bucket_index) {
                bucket.prompt = bucket.prompt.saturating_add(record.prompt);
                bucket.think = bucket.think.saturating_add(record.think);
                bucket.output = bucket.output.saturating_add(record.output);
                bucket.cost += record.cost;
                bucket.completions += 1;
                bucket.tools = bucket.tools.saturating_add(record.tools);
            }
        }

        if speed_count > 0 {
            totals.tokens_per_second = speed_sum / speed_count as f64;
        }

        models.sort_by(|a, b| {
            b.tokens()
                .cmp(&a.tokens())
                .then_with(|| a.model.cmp(&b.model))
        });
        match self.scope {
            Scope::Daily => buckets.sort_by(|a, b| a.label.cmp(&b.label)),
            Scope::ByProject => buckets.sort_by(|a, b| {
                b.tokens()
                    .cmp(&a.tokens())
                    .then_with(|| a.label.cmp(&b.label))
            }),
            Scope::AllTime => {}
        }

        self.totals = totals.clone();
        self.models = models.clone();
        self.view = ViewData {
            totals,
            tool_calls,
            models,
            buckets,
        };
        self.model_glow = vec![Transition::new(0.0, BAR_SPEED); self.view.models.len()];
        self.timeline_glow = vec![Transition::new(0.0, BAR_SPEED); self.view.buckets.len()];
    }

    /// Renders the usage dashboard.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        if self.records.is_empty() {
            empty_state(ui);
            return;
        }

        let dt = animations::dt(ui.ctx());
        let mut active = false;

        for (index, scope) in Scope::ALL.iter().enumerate() {
            self.scope_glow[index].set(if *scope == self.scope { 1.0 } else { 0.0 });
        }
        for glow in &mut self.scope_glow {
            active |= glow.update(dt);
        }

        let mut next_scope = self.scope;
        let mut next_filter = self.model_filter.clone();
        let mut changed = false;
        egui::Frame::new()
            .fill(palette::card())
            .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
            .stroke(Stroke::new(1.0_f32, palette::border()))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (index, scope) in Scope::ALL.iter().enumerate() {
                        if scope_pill(ui, scope.label(), self.scope_glow[index].value()).clicked() {
                            next_scope = *scope;
                        }
                    }
                    ui.add_space(4.0);
                    ui.label(RichText::new("Model").size(9.0).color(palette::text_dim()));
                    egui::ComboBox::from_id_salt("nod_harness_model_filter")
                        .width(142.0)
                        .selected_text(self.model_filter.as_deref().unwrap_or("All models"))
                        .show_ui(ui, |ui| {
                            let _ = ui.selectable_value(&mut next_filter, None, "All models");
                            for name in &self.model_names {
                                let _ = ui.selectable_value(
                                    &mut next_filter,
                                    Some(name.clone()),
                                    name.as_str(),
                                );
                            }
                        });
                });
            });

        if next_scope != self.scope || next_filter != self.model_filter {
            self.scope = next_scope;
            self.model_filter = next_filter;
            self.rebuild();
            changed = true;
        }

        let totals = self.view.totals.clone();
        let tool_calls = self.view.tool_calls;
        let total_tokens = totals.total_tokens();
        let total_speed = totals.tokens_per_second;
        let completions = totals.completions;
        let prompt_tokens = totals.prompt_tokens;
        let think_tokens = totals.think_tokens;
        let output_tokens = totals.output_tokens;
        let total_cost = totals.cost;

        ui.add_space(6.0);
        ui.columns(2, |columns| {
            kpi_card(
                &mut columns[0],
                "Total tokens",
                &fmt_num(total_tokens),
                &format!(
                    "In {} / Think {} / Out {}",
                    fmt_num(prompt_tokens),
                    fmt_num(think_tokens),
                    fmt_num(output_tokens)
                ),
                palette::accent_deep(),
            );
            kpi_card(
                &mut columns[1],
                "Total cost",
                &fmt_cost(total_cost),
                "virtual per-1M pricing",
                palette::accent(),
            );
        });
        ui.add_space(6.0);
        ui.columns(2, |columns| {
            kpi_card(
                &mut columns[0],
                "Messages / Tool calls",
                &format!("{} / {}", fmt_num(completions), fmt_num(tool_calls)),
                "completions / file actions",
                palette::ok(),
            );
            kpi_card(
                &mut columns[1],
                "Avg speed",
                &format!("{} tok/s", fmt_fixed(total_speed, 1)),
                &format!("over {} completions", fmt_num(completions)),
                OUTPUT_COLOR,
            );
        });

        ui.add_space(10.0);
        self.model_breakdown(ui, &mut active, dt, total_tokens);

        ui.add_space(10.0);
        self.timeline(ui, &mut active, dt);

        if changed || active {
            animations::repaint_while(ui.ctx(), true);
        }
    }

    fn model_breakdown(&mut self, ui: &mut egui::Ui, active: &mut bool, dt: f32, total_tokens: u64) {
        section_title(ui, "Model usage");
        token_legend(ui);
        ui.add_space(4.0);

        if self.view.models.is_empty() {
            ui.colored_label(palette::text_muted(), "No model usage for this filter.");
            return;
        }

        let max_tokens = self
            .view
            .models
            .iter()
            .map(ModelStat::tokens)
            .max()
            .unwrap_or(0)
            .max(1);

        if self.model_glow.len() != self.view.models.len() {
            self.model_glow = vec![Transition::new(0.0, BAR_SPEED); self.view.models.len()];
        }
        for index in 0..self.model_glow.len() {
            let target = self
                .view
                .models
                .get(index)
                .map(|model| model.tokens() as f32 / max_tokens as f32)
                .unwrap_or(0.0);
            self.model_glow[index].set(target);
            *active |= self.model_glow[index].update(dt);
        }

        let mut family_tokens = [0u64; 3];
        for model in &self.view.models {
            let slot = model.family.index();
            family_tokens[slot] = family_tokens[slot].saturating_add(model.tokens());
        }
        ui.horizontal_wrapped(|ui| {
            for family in ModelFamily::ALL {
                let tokens = family_tokens[family.index()];
                if tokens > 0 {
                    family_badge(ui, family, tokens);
                }
            }
        });
        ui.add_space(4.0);

        for (index, model) in self.view.models.iter().enumerate() {
            let growth = self
                .model_glow
                .get(index)
                .map(Transition::value)
                .unwrap_or(0.0);
            model_row(ui, model, growth, total_tokens, max_tokens);
            ui.add_space(6.0);
        }
    }

    fn timeline(&mut self, ui: &mut egui::Ui, active: &mut bool, dt: f32) {
        section_title(ui, "Token timeline");
        token_legend(ui);
        ui.add_space(4.0);

        if self.view.buckets.is_empty() {
            ui.colored_label(palette::text_muted(), "No timeline data for this filter.");
            return;
        }

        let max_tokens = self
            .view
            .buckets
            .iter()
            .map(Bucket::tokens)
            .max()
            .unwrap_or(0)
            .max(1);

        if self.timeline_glow.len() != self.view.buckets.len() {
            self.timeline_glow = vec![Transition::new(0.0, BAR_SPEED); self.view.buckets.len()];
        }
        for index in 0..self.timeline_glow.len() {
            let target = self
                .view
                .buckets
                .get(index)
                .map(|bucket| bucket.tokens() as f32 / max_tokens as f32)
                .unwrap_or(0.0);
            self.timeline_glow[index].set(target);
            *active |= self.timeline_glow[index].update(dt);
        }

        let scope = self.scope;
        let bar_width = if self.view.buckets.len() > 8 {
            20.0
        } else {
            28.0
        };
        egui::Frame::new()
            .fill(palette::card())
            .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
            .stroke(Stroke::new(1.0_f32, palette::border()))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("nod_harness_timeline")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (index, bucket) in self.view.buckets.iter().enumerate() {
                                let growth = self
                                    .timeline_glow
                                    .get(index)
                                    .map(Transition::value)
                                    .unwrap_or(0.0);
                                timeline_column(ui, bucket, growth, max_tokens, bar_width, scope);
                            }
                        });
                    });
            });
    }
}

/// Empty database state.
fn empty_state(ui: &mut egui::Ui) {
    egui::Frame::new()
        .fill(palette::card())
        .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            ui.label(
                RichText::new("No harness usage recorded yet")
                    .color(palette::text())
                    .strong()
                    .size(11.0),
            );
            ui.label(
                RichText::new(
                    "Every completion appends one line to ~/.nodcode/db/harness_usage.jsonl.",
                )
                .color(palette::text_muted())
                .size(9.5),
            );
        });
}

/// One KPI summary card.
fn kpi_card(ui: &mut egui::Ui, title: &str, value: &str, detail: &str, accent: Color32) {
    egui::Frame::new()
        .fill(palette::card())
        .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(9.0).color(palette::text_muted()));
            ui.label(
                RichText::new(value)
                    .size(15.5)
                    .strong()
                    .color(palette::text()),
            );
            ui.add_space(2.0);
            ui.label(RichText::new(detail).size(8.5).color(palette::text_dim()));
            let (line, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), 2.0),
                Sense::hover(),
            );
            ui.painter()
                .rect_filled(line, CornerRadius::same(1), accent);
        });
}

/// One model usage row with an animated stacked pill bar.
fn model_row(
    ui: &mut egui::Ui,
    model: &ModelStat,
    growth: f32,
    total_tokens: u64,
    max_tokens: u64,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(short(&model.model, 24))
                .color(palette::text())
                .size(10.0)
                .strong(),
        );
        family_badge(ui, model.family, 0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let share = if total_tokens == 0 {
                0
            } else {
                ((model.tokens() as f64 / total_tokens as f64) * 100.0).round() as u64
            };
            ui.label(
                RichText::new(format!("{} %", fmt_num(share)))
                    .color(palette::accent())
                    .size(9.5)
                    .strong(),
            );
        });
    });

    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 10.0),
        Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(5), palette::sidebar());
    let total = model.tokens();
    if total > 0 {
        let full = rect.width() * (total as f32 / max_tokens as f32) * growth.clamp(0.0, 1.0);
        let mut x = rect.left();
        for (value, color) in [
            (model.prompt_tokens, palette::accent_deep()),
            (model.think_tokens, palette::accent()),
            (model.output_tokens, OUTPUT_COLOR),
        ] {
            let width = full * (value as f32 / total as f32);
            if width > 0.5 {
                let segment = Rect::from_min_size(
                    egui::pos2(x, rect.top()),
                    Vec2::new(width, rect.height()),
                );
                painter.rect_filled(segment, CornerRadius::same(5), color);
            }
            x += width;
        }
    }
    response.on_hover_ui(|ui| {
        ui.label(
            RichText::new(model.model.as_str())
                .color(palette::text())
                .strong(),
        );
        ui.colored_label(
            model.family.color(),
            RichText::new(model.family.label()).size(9.0),
        );
        ui.label(format!("Prompt: {}", fmt_num(model.prompt_tokens)));
        ui.label(format!("Thinking: {}", fmt_num(model.think_tokens)));
        ui.label(format!("Output: {}", fmt_num(model.output_tokens)));
        ui.label(format!("Total: {}", fmt_num(model.tokens())));
        ui.label(format!("Cost: {}", fmt_cost(model.cost)));
        ui.label(format!("Requests: {}", fmt_num(model.completions)));
        ui.label(format!("Tool calls: {}", fmt_num(model.tool_calls)));
        ui.label(format!(
            "Avg speed: {} tok/s",
            fmt_fixed(model.speed(), 1)
        ));
    });

    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(format!("{} requests", fmt_num(model.completions)))
                .color(palette::text_muted())
                .size(8.5),
        );
        ui.label(RichText::new("/").color(palette::text_dim()).size(8.5));
        ui.label(
            RichText::new(format!("{} tool calls", fmt_num(model.tool_calls)))
                .color(palette::text_muted())
                .size(8.5),
        );
        ui.label(RichText::new("/").color(palette::text_dim()).size(8.5));
        ui.label(
            RichText::new(fmt_cost(model.cost))
                .color(palette::text_muted())
                .size(8.5),
        );
    });
}

/// One timeline column with a hover tooltip.
fn timeline_column(
    ui: &mut egui::Ui,
    bucket: &Bucket,
    growth: f32,
    max_tokens: u64,
    bar_width: f32,
    scope: Scope,
) {
    let chart_height = 112.0;
    ui.vertical(|ui| {
        ui.set_width(bar_width);
        let (rect, response) = ui.allocate_exact_size(
            Vec2::new(bar_width, chart_height),
            Sense::hover(),
        );
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(4), palette::sidebar());

        let total = bucket.tokens();
        if total > 0 {
            let full = chart_height
                * (total as f32 / max_tokens.max(1) as f32)
                * growth.clamp(0.0, 1.0);
            let mut y = rect.bottom();
            for (value, color) in [
                (bucket.prompt, palette::accent_deep()),
                (bucket.think, palette::accent()),
                (bucket.output, OUTPUT_COLOR),
            ] {
                let height = full * (value as f32 / total as f32);
                if height > 0.4 {
                    let segment = Rect::from_min_max(
                        egui::pos2(rect.left(), y - height),
                        egui::pos2(rect.right(), y),
                    );
                    painter.rect_filled(segment, CornerRadius::same(2), color);
                }
                y -= height;
            }
        }

        response.on_hover_ui(|ui| {
            ui.label(
                RichText::new(bucket.label.as_str())
                    .color(palette::text())
                    .strong(),
            );
            ui.label(format!("Prompt: {}", fmt_num(bucket.prompt)));
            ui.label(format!("Thinking: {}", fmt_num(bucket.think)));
            ui.label(format!("Output: {}", fmt_num(bucket.output)));
            ui.label(format!("Total: {}", fmt_num(bucket.tokens())));
            ui.label(format!("Cost: {}", fmt_cost(bucket.cost)));
            ui.label(format!("Messages: {}", fmt_num(bucket.completions)));
            ui.label(format!("Tool calls: {}", fmt_num(bucket.tools)));
        });

        ui.label(
            RichText::new(axis_label(&bucket.label, scope))
                .color(palette::text_dim())
                .size(8.0),
        );
    });
}

/// Small section heading.
fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .color(palette::accent())
            .strong()
            .size(10.5),
    );
}

/// Prompt / thinking / output color key.
fn token_legend(ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        token_key(ui, "Prompt", palette::accent_deep());
        token_key(ui, "Thinking", palette::accent());
        token_key(ui, "Output", OUTPUT_COLOR);
    });
}

fn token_key(ui: &mut egui::Ui, label: &str, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(6.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(2), color);
    ui.label(RichText::new(label).size(8.5).color(palette::text_muted()));
}

/// Family chip; a non-zero amount adds the total token count.
fn family_badge(ui: &mut egui::Ui, family: ModelFamily, tokens: u64) {
    let color = family.color();
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            26,
        ))
        .corner_radius(CornerRadius::same(3))
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 90),
        ))
        .inner_margin(egui::Margin::symmetric(4, 1))
        .show(ui, |ui| {
            let text = if tokens > 0 {
                format!("{} {}", family.label(), fmt_num(tokens))
            } else {
                family.label().to_owned()
            };
            ui.label(RichText::new(text).color(color).size(8.0).strong());
        });
}

/// Animated filter pill.
fn scope_pill(ui: &mut egui::Ui, label: &str, glow: f32) -> egui::Response {
    let glow = glow.clamp(0.0, 1.0);
    let fill = mix(palette::tile(), palette::accent_deep(), glow);
    let stroke = mix(palette::border(), palette::accent(), glow);
    let text = mix(palette::text_muted(), Color32::WHITE, glow);
    ui.add(
        egui::Button::new(RichText::new(label).color(text).size(9.5).strong())
            .fill(fill)
            .stroke(Stroke::new(1.0_f32, stroke))
            .corner_radius(CornerRadius::same(palette::RADIUS_PILL))
            .min_size(Vec2::new(0.0, 20.0)),
    )
}

/// Short axis caption for one timeline column.
fn axis_label(label: &str, scope: Scope) -> String {
    match scope {
        Scope::Daily => label.get(5..).unwrap_or(label).to_owned(),
        Scope::ByProject => short(label, 8),
        Scope::AllTime => "All time".to_owned(),
    }
}

/// Truncates a label with an ASCII ellipsis.
fn short(text: &str, max: usize) -> String {
    let mut out = String::new();
    for (index, character) in text.chars().enumerate() {
        if index >= max {
            out.push_str("...");
            break;
        }
        out.push(character);
    }
    out
}

/// Blends two colors by `amount` (0..1).
fn mix(from: Color32, to: Color32, amount: f32) -> Color32 {
    let amount = amount.clamp(0.0, 1.0);
    let blend = |a: u8, b: u8| -> u8 {
        ((a as f32) * (1.0 - amount) + (b as f32) * amount).round() as u8
    };
    Color32::from_rgb(
        blend(from.r(), to.r()),
        blend(from.g(), to.g()),
        blend(from.b(), to.b()),
    )
}

/// Formats a fractional value with grouped integer digits.
fn fmt_fixed(value: f64, decimals: usize) -> String {
    if !value.is_finite() || value <= 0.0 {
        return if decimals == 0 {
            fmt_num(0)
        } else {
            format!("{}.{:0width$}", fmt_num(0), 0, width = decimals)
        };
    }
    let factor = 10u64.pow(decimals as u32);
    let scaled = (value * factor as f64).round().clamp(0.0, u64::MAX as f64) as u64;
    let whole = scaled / factor;
    let fraction = scaled % factor;
    if decimals == 0 {
        fmt_num(whole)
    } else {
        format!(
            "{}.{:0width$}",
            fmt_num(whole),
            fraction,
            width = decimals
        )
    }
}

/// Formats virtual cost in dollars.
fn fmt_cost(value: f64) -> String {
    format!("${}", fmt_fixed(value, 4))
}
