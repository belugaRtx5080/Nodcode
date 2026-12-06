// Multi-tab shell, categorized navigation rail, shared widgets, Editor and Shortcuts tabs.
//
// The Settings surface is a full-height workspace view rendered directly inside
// the app central panel. A 240 px categorized rail with a search field owns the
// selection highlight, and the right pane scrolls the active tab body up to a
// 960 px content width. The rail indicator and every hover glow are driven by
// `animations`, so the transition keeps the same 280 Hz feel on every display.
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, Rect, RichText, Sense, Stroke,
    StrokeKind, Vec2,
};

use crate::modules::animations::{self, Transition};
use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::nod_bar::bar_stats::BarStats;
use crate::modules::nod_harness::backend_discovery::BackendKind;
use crate::modules::nod_harness::{gguf_meta, NodHarness};
use crate::modules::plugin_host::PluginHost;
use crate::modules::storage::{LanguageStat, StorageStats};
use crate::modules::telemetry::Telemetry;
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::palette;

use super::{appearance, models_tab, stats_tab, storage_tab, Settings, SettingsOutcome};

/// Width of the categorized left navigation rail.
const RAIL_WIDTH: f32 = 240.0;
/// Largest width of the right content pane.
const CONTENT_MAX_WIDTH: f32 = 960.0;
/// Horizontal padding inside the content pane.
const CONTENT_PAD: f32 = 24.0;
/// Horizontal padding inside the navigation rail.
const RAIL_PAD: f32 = 12.0;
/// Height of one navigation row.
const NAV_ROW_HEIGHT: f32 = 32.0;
/// Gap between two navigation rows.
const NAV_ROW_GAP: f32 = 2.0;
/// Height reserved by a group label above its rows.
const GROUP_LABEL_HEIGHT: f32 = 22.0;
/// Gap between two navigation groups.
const GROUP_GAP: f32 = 12.0;
/// Height of the rail search field.
const SEARCH_HEIGHT: f32 = 30.0;
/// Toggle track size.
const TOGGLE_SIZE: Vec2 = Vec2::new(40.0, 21.0);
/// Number of navigation entries in the rail.
const NAV_COUNT: usize = 11;

/// Every tab of the Settings control center.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsTab {
    /// Workspace summary and persisted defaults.
    #[default]
    General,
    /// Appearance and motion.
    Interface,
    /// Storage quota and language breakdown.
    Storage,
    /// Coding preferences.
    Editor,
    /// Keyboard reference.
    Shortcuts,
    /// Usage analytics over the harness dataset.
    Usage,
    /// Archived agent conversations.
    ArchivedChats,
    /// Local backend connections.
    Connections,
    /// Local backends and model profiles.
    Models,
    /// Delegated agent workers.
    SubAgents,
    /// Extension host and custom plugin commands.
    Plugins,
}

impl SettingsTab {
    /// Grouped rail sections: title and the tabs they contain.
    pub const GROUPS: [(&'static str, &'static [SettingsTab]); 3] = [
        (
            "Personal",
            &[
                SettingsTab::General,
                SettingsTab::Interface,
                SettingsTab::Storage,
                SettingsTab::Editor,
                SettingsTab::Shortcuts,
            ],
        ),
        ("Data", &[SettingsTab::Usage, SettingsTab::ArchivedChats]),
        (
            "AI & System",
            &[
                SettingsTab::Connections,
                SettingsTab::Models,
                SettingsTab::SubAgents,
                SettingsTab::Plugins,
            ],
        ),
    ];

    /// Rail label.
    pub fn label(self) -> &'static str {
        match self {
            SettingsTab::General => "General",
            SettingsTab::Interface => "Interface",
            SettingsTab::Storage => "Storage",
            SettingsTab::Editor => "Editor",
            SettingsTab::Shortcuts => "Shortcuts",
            SettingsTab::Usage => "Usage",
            SettingsTab::ArchivedChats => "Archived Chats",
            SettingsTab::Connections => "Connections",
            SettingsTab::Models => "Models",
            SettingsTab::SubAgents => "Sub-agents",
            SettingsTab::Plugins => "Plugins",
        }
    }

    /// One-line description shown in the pane header.
    pub fn subtitle(self) -> &'static str {
        match self {
            SettingsTab::General => "Workspace summary and persisted defaults",
            SettingsTab::Interface => "Appearance, motion and NodBar behavior",
            SettingsTab::Storage => "Quota, footprint and language breakdown",
            SettingsTab::Editor => "Font, indentation and save preferences",
            SettingsTab::Shortcuts => "Searchable NodCode keybindings",
            SettingsTab::Usage => "Token activity, insights and top models",
            SettingsTab::ArchivedChats => "Past agent conversations kept on disk",
            SettingsTab::Connections => "Loopback backends and the active endpoint",
            SettingsTab::Models => "Local backends, GGUF metadata and pricing",
            SettingsTab::SubAgents => "Delegated workers and parallel execution",
            SettingsTab::Plugins => "Extension host, manifests and Wasm modules",
        }
    }

    /// Vector icon drawn in the rail.
    pub fn icon(self) -> Icon {
        match self {
            SettingsTab::General => Icon::Gear,
            SettingsTab::Interface => Icon::Canvas,
            SettingsTab::Storage => Icon::Folder,
            SettingsTab::Editor => Icon::File,
            SettingsTab::Shortcuts => Icon::Terminal,
            SettingsTab::Usage => Icon::Chart,
            SettingsTab::ArchivedChats => Icon::Save,
            SettingsTab::Connections => Icon::Play,
            SettingsTab::Models => Icon::Harness,
            SettingsTab::SubAgents => Icon::Explorer,
            SettingsTab::Plugins => Icon::Chart,
        }
    }

    /// Rail position used by the animated pill indicator.
    pub fn index(self) -> usize {
        match self {
            SettingsTab::General => 0,
            SettingsTab::Interface => 1,
            SettingsTab::Storage => 2,
            SettingsTab::Editor => 3,
            SettingsTab::Shortcuts => 4,
            SettingsTab::Usage => 5,
            SettingsTab::ArchivedChats => 6,
            SettingsTab::Connections => 7,
            SettingsTab::Models => 8,
            SettingsTab::SubAgents => 9,
            SettingsTab::Plugins => 10,
        }
    }

    /// True when the tab label or subtitle contains the rail search query.
    fn matches(self, query: &str) -> bool {
        query.is_empty()
            || self.label().to_lowercase().contains(query)
            || self.subtitle().to_lowercase().contains(query)
    }
}

/// Transient state of the Settings surface.
#[derive(Clone)]
pub struct SettingsView {
    /// Active tab.
    pub tab: SettingsTab,
    /// Animated rail indicator position, in rail-relative pixels.
    pub nav: Transition,
    /// Per-row hover glow.
    pub nav_glow: [Transition; NAV_COUNT],
    /// Pane entrance fade after a tab switch.
    pub content: Transition,
    /// Search query of the navigation rail.
    pub nav_search: String,
    /// Search query of the Shortcuts table.
    pub shortcuts_query: String,
    /// Language selected in the Storage tab.
    pub storage_focus: Option<usize>,
    /// Two-step arm state of the dataset reset.
    pub reset_armed: bool,
    /// Result message of the last export or reset action.
    pub export_status: Option<String>,
    /// Cached AI analytics built from the harness dataset.
    pub ai_stats: Option<BarStats>,
    /// Completion count the AI cache was built from.
    pub ai_count: u64,
}

impl Default for SettingsView {
    fn default() -> Self {
        Self {
            tab: SettingsTab::default(),
            nav: Transition::new(0.0, 20.0),
            nav_glow: [Transition::new(0.0, 24.0); NAV_COUNT],
            content: Transition::new(1.0, 18.0),
            nav_search: String::new(),
            shortcuts_query: String::new(),
            storage_focus: None,
            reset_armed: false,
            export_status: None,
            ai_stats: None,
            ai_count: 0,
        }
    }
}

/// Renders the complete shared shell and dispatches the active tab.
pub fn shell(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    stats: &StorageStats,
    languages: &[LanguageStat],
    telemetry: &mut Telemetry,
    harness: &mut NodHarness,
    plugins: &mut PluginHost,
) -> SettingsOutcome {
    let mut outcome = SettingsOutcome::default();
    let available = ui.available_size();
    let width = available.x.max(1.0);
    let height = available.y.max(1.0);

    egui::Frame::new()
        .fill(palette::background())
        .stroke(Stroke::NONE)
        .inner_margin(Margin::same(0))
        .show(ui, |ui| {
            ui.set_width(width);
            ui.set_height(height);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            ui.horizontal(|ui| {
                nav_rail(ui, settings, height);
                content_pane(
                    ui,
                    settings,
                    stats,
                    languages,
                    telemetry,
                    harness,
                    plugins,
                    &mut outcome,
                    height,
                );
            });
        });

    outcome
}

/// Left navigation rail: search field, grouped sections and the animated pill.
fn nav_rail(ui: &mut egui::Ui, settings: &mut Settings, height: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(RAIL_WIDTH, height), Sense::hover());
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, CornerRadius::same(0), palette::sidebar());

    let row_left = rect.left() + RAIL_PAD;
    let row_width = RAIL_WIDTH - RAIL_PAD * 2.0;

    let search = Rect::from_min_size(
        egui::pos2(row_left, rect.top() + 14.0),
        Vec2::new(row_width, SEARCH_HEIGHT),
    );
    painter.rect_filled(search, CornerRadius::same(9), palette::editor());
    painter.rect_stroke(
        search,
        CornerRadius::same(9),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(search.shrink2(Vec2::new(10.0, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            let (mark, _) = ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
            icons::paint(
                ui.painter(),
                mark.center(),
                11.0,
                palette::text_dim(),
                Icon::Search,
            );
            ui.add(
                egui::TextEdit::singleline(&mut settings.view.nav_search)
                    .frame(false)
                    .hint_text("Search settings")
                    .desired_width(f32::INFINITY)
                    .font(FontId::proportional(10.5))
                    .text_color(palette::text()),
            );
        },
    );

    let query = settings.view.nav_search.trim().to_lowercase();
    let mut rows: Vec<(SettingsTab, f32)> = Vec::new();
    let mut groups: Vec<(&'static str, f32)> = Vec::new();
    let mut offset = 0.0_f32;
    for (title, tabs) in SettingsTab::GROUPS {
        let visible: Vec<SettingsTab> = tabs
            .iter()
            .copied()
            .filter(|tab| tab.matches(&query))
            .collect();
        if visible.is_empty() {
            continue;
        }
        if offset > 0.0 {
            offset += GROUP_GAP;
        }
        groups.push((title, offset));
        offset += GROUP_LABEL_HEIGHT;
        for tab in visible {
            rows.push((tab, offset));
            offset += NAV_ROW_HEIGHT + NAV_ROW_GAP;
        }
    }

    let rows_top = search.bottom() + 14.0;
    let dt = animations::dt(ui.ctx());
    let target = rows
        .iter()
        .find(|(tab, _)| *tab == settings.view.tab)
        .map(|(_, y)| *y);
    let mut moving = false;
    if settings.animations {
        if let Some(target) = target {
            settings.view.nav.set(target);
        }
        moving = settings.view.nav.update(dt);
    } else if let Some(target) = target {
        settings.view.nav.restart_from(target);
    }

    for (title, group_y) in &groups {
        painter.text(
            egui::pos2(row_left + 2.0, rows_top + group_y + GROUP_LABEL_HEIGHT * 0.5),
            Align2::LEFT_CENTER,
            title.to_uppercase(),
            FontId::proportional(8.5),
            palette::text_dim(),
        );
    }

    if target.is_some() {
        let indicator = Rect::from_min_size(
            egui::pos2(row_left, rows_top + settings.view.nav.value()),
            Vec2::new(row_width, NAV_ROW_HEIGHT),
        );
        painter.rect_filled(indicator, CornerRadius::same(9), palette::tile());
        painter.rect_stroke(
            indicator,
            CornerRadius::same(9),
            Stroke::new(1.0_f32, palette::border()),
            StrokeKind::Inside,
        );
        let bar = Rect::from_min_size(
            egui::pos2(indicator.left() + 1.0, indicator.top() + 8.0),
            Vec2::new(2.5, indicator.height() - 16.0),
        );
        painter.rect_filled(bar, CornerRadius::same(2), palette::accent());
    }

    let mut next_tab = None;
    for (tab, row_y) in &rows {
        let row = Rect::from_min_size(
            egui::pos2(row_left, rows_top + row_y),
            Vec2::new(row_width, NAV_ROW_HEIGHT),
        );
        let response = ui.interact(
            row,
            egui::Id::new(("nodcode_settings_nav", tab.index())),
            Sense::click(),
        );
        let selected = *tab == settings.view.tab;
        let glow = &mut settings.view.nav_glow[tab.index()];
        if settings.animations {
            glow.set(if response.hovered() && !selected {
                1.0
            } else {
                0.0
            });
            moving |= glow.update(dt);
        } else {
            glow.restart_from(if response.hovered() && !selected {
                1.0
            } else {
                0.0
            });
        }
        if !selected && glow.value() > 0.01 {
            painter.rect_filled(
                row,
                CornerRadius::same(9),
                with_alpha(palette::tile_hover(), (glow.value() * 190.0) as u8),
            );
        }
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let icon_color = if selected {
            palette::accent()
        } else {
            palette::text_dim()
        };
        icons::paint(
            &painter,
            egui::pos2(row.left() + 13.0, row.center().y),
            12.0,
            icon_color,
            tab.icon(),
        );
        painter.text(
            egui::pos2(row.left() + 31.0, row.center().y),
            Align2::LEFT_CENTER,
            tab.label(),
            FontId::proportional(11.0),
            if selected {
                palette::text()
            } else {
                palette::text_muted()
            },
        );
        if response.clicked() && !selected {
            next_tab = Some(*tab);
        }
    }

    if let Some(tab) = next_tab {
        settings.view.tab = tab;
        settings.view.content.restart_from(0.0);
        ui.ctx().request_repaint();
    }

    let footer_y = rect.bottom() - 22.0;
    painter.line_segment(
        [
            egui::pos2(row_left, footer_y - 14.0),
            egui::pos2(rect.right() - RAIL_PAD, footer_y - 14.0),
        ],
        Stroke::new(1.0_f32, palette::border()),
    );
    painter.circle_filled(egui::pos2(row_left + 3.0, footer_y), 2.5, palette::ok());
    painter.text(
        egui::pos2(row_left + 13.0, footer_y),
        Align2::LEFT_CENTER,
        "Local-first workspace",
        FontId::proportional(8.5),
        palette::text_dim(),
    );

    animations::repaint_while(ui.ctx(), moving);
}

/// Right content pane: header, close control and the scrollable tab body.
#[allow(clippy::too_many_arguments)]
fn content_pane(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    stats: &StorageStats,
    languages: &[LanguageStat],
    telemetry: &mut Telemetry,
    harness: &mut NodHarness,
    plugins: &mut PluginHost,
    outcome: &mut SettingsOutcome,
    height: f32,
) {
    let width = ui.available_width().max(1.0);
    let (pane, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(pane, CornerRadius::same(0), palette::card());

    // The content body fills the pane height while staying inside the
    // reference 960 px reading column.
    let inner_width = (pane.width() - CONTENT_PAD * 2.0)
        .min(CONTENT_MAX_WIDTH)
        .max(1.0);
    let inner_left = pane.left() + ((pane.width() - inner_width) * 0.5).max(0.0);
    let inner_height = (height - 32.0).max(1.0);
    let inner = Rect::from_min_size(
        egui::pos2(inner_left, pane.top() + 16.0),
        Vec2::new(inner_width, inner_height),
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min)),
        |ui| {
            ui.set_width(inner.width());
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(settings.view.tab.label())
                            .size(19.0)
                            .strong()
                            .color(palette::text()),
                    );
                    ui.label(
                        RichText::new(settings.view.tab.subtitle())
                            .size(10.5)
                            .color(palette::text_muted()),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if close_button(ui).clicked() {
                        outcome.close = true;
                    }
                });
            });
            ui.add_space(10.0);
            divider(ui);
            ui.add_space(8.0);

            let dt = animations::dt(ui.ctx());
            if settings.animations {
                settings.view.content.set(1.0);
            } else {
                settings.view.content.restart_from(1.0);
            }
            let fading = settings.view.content.update(dt);
            animations::repaint_while(ui.ctx(), fading);
            let opacity = if settings.animations {
                0.35 + 0.65 * settings.view.content.value().clamp(0.0, 1.0)
            } else {
                1.0
            };

            let height = ui.available_height().max(1.0);
            egui::ScrollArea::vertical()
                .id_salt(("nodcode_settings_body", settings.view.tab.index()))
                .auto_shrink([false, false])
                .max_height(height)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.multiply_opacity(opacity);
                    let changed = match settings.view.tab {
                        SettingsTab::General => general_tab(ui, settings),
                        SettingsTab::Interface => appearance::show(ui, settings),
                        SettingsTab::Storage => {
                            storage_tab::show(ui, settings, stats, languages)
                        }
                        SettingsTab::Editor => editor_tab(ui, settings),
                        SettingsTab::Shortcuts => shortcuts_tab(ui, settings),
                        SettingsTab::Usage => {
                            stats_tab::show(ui, settings, telemetry, harness)
                        }
                        SettingsTab::ArchivedChats => archived_tab(ui, harness),
                        SettingsTab::Connections => connections_tab(ui, harness),
                        SettingsTab::Models => models_tab::show(ui, settings, harness),
                        SettingsTab::SubAgents => subagents_tab(ui),
                        SettingsTab::Plugins => {
                            if let Some(index) = plugins.show_settings(ui) {
                                outcome.run_plugin = Some(index);
                            }
                            false
                        }
                    };
                    if changed {
                        outcome.changed = true;
                    }
                    ui.add_space(14.0);
                });
        },
    );
}

/// General tab: read-only summary of every persisted workspace value.
fn general_tab(ui: &mut egui::Ui, settings: &mut Settings) -> bool {
    heading(
        ui,
        "Workspace",
        "Values persisted in .nodcode/settings.json",
    );
    card_section(ui, |ui| {
        info_row(ui, "Theme", settings.theme.label());
        info_row(ui, "Storage quota", &fmt_bytes(settings.storage_limit_bytes));
        info_row(
            ui,
            "Animations",
            if settings.animations {
                "Enabled"
            } else {
                "Disabled"
            },
        );
        info_row(
            ui,
            "NodBar auto-expand",
            if settings.nod_bar_auto_expand {
                "Enabled"
            } else {
                "Disabled"
            },
        );
        info_row(
            ui,
            "NodBar speed badge",
            if settings.nod_bar_show_speed {
                "Enabled"
            } else {
                "Disabled"
            },
        );
        info_row(
            ui,
            "Editor font size",
            &format!("{} px", fmt_num(settings.editor_font_size.round() as u64)),
        );
        info_row(
            ui,
            "Auto-save",
            &if settings.autosave_delay_ms == 0 {
                "Off".to_owned()
            } else {
                format!("{} ms", fmt_num(settings.autosave_delay_ms))
            },
        );
    });

    ui.add_space(12.0);
    heading(ui, "About", "NodCode desktop workspace");
    card_section(ui, |ui| {
        info_row(ui, "Version", "NodCode 1.0");
        info_row(ui, "Rendering", "eframe + egui");
        info_row(ui, "Telemetry", "Append-only local JSONL");
        info_row(ui, "Examples", "Never measured");
    });
    false
}

/// Archived chats tab: read-only projection over the usage dataset.
fn archived_tab(ui: &mut egui::Ui, harness: &NodHarness) -> bool {
    heading(
        ui,
        "Archived chats",
        "Completed turns stored in ~/.nodcode/db/harness_usage.jsonl",
    );
    let records = harness.db.records();
    if records.is_empty() {
        empty_hint(ui, "No archived chats yet. Run the agent to create history.");
        return false;
    }
    card_section(ui, |ui| {
        for record in records.iter().rev().take(20) {
            let tokens = record
                .prompt_tokens
                .saturating_add(record.think_tokens)
                .saturating_add(record.output_tokens);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new(&record.model)
                            .size(10.5)
                            .strong()
                            .color(palette::text()),
                    );
                    ui.label(
                        RichText::new(format!(
                            "{} - {} - {}",
                            record.date, record.project, record.mode
                        ))
                        .size(8.5)
                        .color(palette::text_dim()),
                    );
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{} tokens", fmt_num(tokens)))
                            .size(10.0)
                            .strong()
                            .color(palette::text()),
                    );
                });
            });
            ui.add_space(6.0);
            divider(ui);
            ui.add_space(6.0);
        }
    });
    false
}

/// Connections tab: loopback endpoints and the currently selected model.
fn connections_tab(ui: &mut egui::Ui, harness: &mut NodHarness) -> bool {
    harness.poll_discovery();

    heading(
        ui,
        "Local connections",
        "Loopback endpoints probed on a background worker",
    );
    card_section(ui, |ui| {
        endpoint_row(
            ui,
            "Ollama",
            "http://127.0.0.1:11434",
            harness
                .models
                .iter()
                .any(|model| matches!(model.backend, BackendKind::Ollama)),
        );
        endpoint_row(
            ui,
            "llama.cpp",
            "http://127.0.0.1:8080",
            harness
                .models
                .iter()
                .any(|model| matches!(model.backend, BackendKind::LlamaCpp)),
        );
        endpoint_row(
            ui,
            "Managed llama-server",
            &format!("http://127.0.0.1:{}", fmt_num(gguf_meta::LLAMA_PORT as u64)),
            harness.gguf.is_some(),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if action_button(ui, "Refresh discovery", false).clicked() {
                harness.refresh_models();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let status = if harness.discovery.busy() {
                    "Probing loopback ports...".to_owned()
                } else {
                    format!("{} models", fmt_num(harness.models.len() as u64))
                };
                ui.label(RichText::new(status).size(9.0).color(palette::text_dim()));
            });
        });
        if let Some(error) = harness.last_error.as_ref() {
            ui.add_space(5.0);
            ui.label(RichText::new(error).size(9.0).color(palette::danger()));
        }
    });

    ui.add_space(12.0);
    heading(
        ui,
        "Active endpoint",
        "The model shared by NodBar and the docked harness",
    );
    card_section(ui, |ui| {
        match harness.selected_model() {
            Some(model) => {
                info_row(ui, "Model", &model.name);
                info_row(ui, "Endpoint", &model.endpoint);
                info_row(
                    ui,
                    "Context",
                    &fmt_num(model.settings.context_limit),
                );
            }
            None => empty_hint(ui, "No model selected yet. Pick one in the Models tab."),
        }
    });
    false
}

/// Sub-agents tab: delegation surface for parallel workers.
fn subagents_tab(ui: &mut egui::Ui) -> bool {
    heading(
        ui,
        "Sub-agents",
        "Parallel workers delegated from the NodBar composer",
    );
    card_section(ui, |ui| {
        ui.label(
            RichText::new("Delegation")
                .size(11.0)
                .strong()
                .color(palette::text()),
        );
        ui.add_space(2.0);
        ui.label(
            RichText::new(
                "Child sessions start from a fresh context, inherit the selected local \
                 model and the active Plan or Build mode, then report back to the parent run.",
            )
            .size(9.5)
            .color(palette::text_dim()),
        );
        ui.add_space(8.0);
        info_row(ui, "Registered sub-agents", "0");
        info_row(ui, "Parallel execution", "Runs sequentially");
    });
    ui.add_space(12.0);
    heading(ui, "Scheduling", "How delegated work enters the current run");
    empty_hint(
        ui,
        "No sub-agent is registered yet. Delegate work from a running goal.",
    );
    false
}

/// Editor preferences tab.
fn editor_tab(ui: &mut egui::Ui, settings: &mut Settings) -> bool {
    let mut changed = false;
    heading(
        ui,
        "Typography & layout",
        "Every change applies to the next editor frame",
    );
    card_section(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Font size").size(11.0).color(palette::text()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} px",
                        fmt_num(settings.editor_font_size.round() as u64)
                    ))
                    .size(11.0)
                    .strong()
                    .color(palette::accent()),
                );
            });
        });
        let mut size = settings.editor_font_size;
        let response = ui.add(
            egui::Slider::new(&mut size, 10.0..=24.0)
                .show_value(false)
                .step_by(1.0),
        );
        if response.changed() {
            settings.editor_font_size = size.round();
            changed = true;
        }
        ui.add_space(10.0);
        ui.label(
            RichText::new("Tab width")
                .size(11.0)
                .color(palette::text_muted()),
        );
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for width in [2u8, 4, 8] {
                let selected = settings.editor_tab_width == width;
                if pill(ui, &format!("{} spaces", fmt_num(width as u64)), selected).clicked()
                    && !selected
                {
                    settings.editor_tab_width = width;
                    changed = true;
                }
            }
        });
    });

    ui.add_space(10.0);
    heading(
        ui,
        "Writing behavior",
        "Guide rails, overview and structural helpers",
    );
    card_section(ui, |ui| {
        changed |= toggle_row(
            ui,
            "Indent guides",
            "Draw vertical guides at every indentation step",
            &mut settings.indent_guides,
        );
        changed |= toggle_row(
            ui,
            "Minimap",
            "Show the condensed code overview on the right edge",
            &mut settings.minimap,
        );
        changed |= toggle_row(
            ui,
            "Auto-closing brackets",
            "Insert the matching bracket or quote while typing",
            &mut settings.auto_close_brackets,
        );
        changed |= toggle_row(
            ui,
            "Format on Save",
            "Run rustfmt, clang-format or gofmt before saving on x86 Linux",
            &mut settings.format_on_save,
        );
    });

    ui.add_space(10.0);
    heading(
        ui,
        "Auto-save",
        "How long the editor waits after the last keystroke",
    );
    card_section(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Delay")
                    .size(11.0)
                    .color(palette::text_muted()),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = if settings.autosave_delay_ms == 0 {
                    "Off".to_owned()
                } else {
                    format!("{} ms", fmt_num(settings.autosave_delay_ms))
                };
                ui.label(
                    RichText::new(label)
                        .size(11.0)
                        .strong()
                        .color(palette::accent()),
                );
            });
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            for delay in [0u64, 500, 1_000, 2_000, 5_000] {
                let selected = settings.autosave_delay_ms == delay;
                let label = if delay == 0 {
                    "Off".to_owned()
                } else {
                    format!("{} ms", fmt_num(delay))
                };
                if pill(ui, &label, selected).clicked() && !selected {
                    settings.autosave_delay_ms = delay;
                    changed = true;
                }
            }
        });
    });
    changed
}

/// Searchable keyboard reference table.
fn shortcuts_tab(ui: &mut egui::Ui, settings: &mut Settings) -> bool {
    const SHORTCUTS: [(&str, &str); 8] = [
        ("Command & file palette", "Ctrl+P"),
        ("Find in editor", "Ctrl+F"),
        ("Save active file", "Ctrl+S"),
        ("Toggle terminal drawer", "Ctrl+~"),
        ("Toggle NodBar capsule", "Ctrl+Shift+B"),
        ("Editor autocomplete", "Ctrl+Space"),
        ("Dismiss palette or collapse NodBar", "Esc"),
        ("Send prompt from the composer", "Enter"),
    ];

    heading(ui, "Keybindings", "Filter by action or key combination");
    let response = egui::Frame::new()
        .fill(palette::tile())
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .corner_radius(CornerRadius::same(255))
        .inner_margin(Margin::symmetric(14, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                icons::paint(
                    ui.painter(),
                    egui::pos2(ui.cursor().left() + 8.0, ui.cursor().center().y),
                    12.0,
                    palette::text_dim(),
                    Icon::Search,
                );
                ui.add_space(18.0);
                ui.add(
                    egui::TextEdit::singleline(&mut settings.view.shortcuts_query)
                        .frame(false)
                        .hint_text("Search shortcuts")
                        .desired_width(f32::INFINITY)
                        .font(FontId::proportional(11.5))
                        .text_color(palette::text()),
                );
            });
        });
    response.response.on_hover_cursor(egui::CursorIcon::Text);
    ui.add_space(10.0);

    let query = settings.view.shortcuts_query.trim().to_lowercase();
    let matches: Vec<(&str, &str)> = SHORTCUTS
        .iter()
        .copied()
        .filter(|(action, keys)| {
            query.is_empty()
                || action.to_lowercase().contains(&query)
                || keys.to_lowercase().contains(&query)
        })
        .collect();

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Action")
                .size(9.0)
                .strong()
                .color(palette::text_dim()),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{} bindings", fmt_num(matches.len() as u64)))
                    .size(9.0)
                    .color(palette::text_dim()),
            );
        });
    });
    ui.add_space(4.0);

    if matches.is_empty() {
        empty_hint(ui, "No shortcut matches the search");
        return false;
    }

    for (action, keys) in matches {
        egui::Frame::new()
            .fill(palette::editor())
            .stroke(Stroke::new(1.0_f32, palette::border()))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(action)
                            .size(11.0)
                            .color(palette::text()),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        for key in keys.split('+').rev() {
                            key_cap(ui, key.trim());
                        }
                    });
                });
            });
        ui.add_space(5.0);
    }
    false
}

/// Small key cap used by the shortcuts table.
fn key_cap(ui: &mut egui::Ui, key: &str) {
    let galley = ui.painter().layout_no_wrap(
        key.to_owned(),
        FontId::monospace(9.5),
        palette::text(),
    );
    let size = Vec2::new(galley.size().x + 14.0, 19.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(5), palette::tile_hover());
    painter.rect_stroke(
        rect,
        CornerRadius::same(5),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    painter.galley(
        egui::pos2(
            rect.center().x - galley.size().x * 0.5,
            rect.center().y - galley.size().y * 0.5,
        ),
        galley,
        palette::text(),
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

/// Section heading with an accent tick and a muted subtitle.
pub fn heading(ui: &mut egui::Ui, title: &str, subtitle: &str) {
    ui.horizontal(|ui| {
        let (mark, _) = ui.allocate_exact_size(Vec2::new(3.0, 22.0), Sense::hover());
        ui.painter()
            .rect_filled(mark, CornerRadius::same(2), palette::accent());
        ui.vertical(|ui| {
            ui.label(
                RichText::new(title)
                    .size(12.0)
                    .strong()
                    .color(palette::text()),
            );
            ui.label(
                RichText::new(subtitle)
                    .size(9.5)
                    .color(palette::text_dim()),
            );
        });
    });
    ui.add_space(7.0);
}

/// Soft tonal section card used by every tab.
pub fn card_section<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    egui::Frame::new()
        .fill(palette::editor())
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// One compact key/value row used by the summary cards.
fn info_row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .size(10.5)
                .color(palette::text_muted()),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .size(10.5)
                    .strong()
                    .color(palette::text()),
            );
        });
    });
    ui.add_space(7.0);
}

/// One endpoint row with a status dot.
fn endpoint_row(ui: &mut egui::Ui, name: &str, endpoint: &str, online: bool) {
    ui.horizontal(|ui| {
        let (mark, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
        ui.painter().circle_filled(
            mark.center(),
            3.2,
            if online {
                palette::ok()
            } else {
                palette::text_dim()
            },
        );
        ui.label(RichText::new(name).size(10.0).color(palette::text()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(endpoint)
                    .size(9.0)
                    .color(palette::text_dim()),
            );
        });
    });
    ui.add_space(4.0);
}

/// Labelled toggle row with an optional hint.
pub fn toggle_row(
    ui: &mut egui::Ui,
    label: &str,
    hint: &str,
    value: &mut bool,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                RichText::new(label)
                    .size(11.0)
                    .color(palette::text()),
            );
            ui.label(
                RichText::new(hint)
                    .size(9.0)
                    .color(palette::text_dim()),
            );
        });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if toggle(ui, *value).clicked() {
                *value = !*value;
                changed = true;
            }
        });
    });
    ui.add_space(7.0);
    changed
}

/// Compact on/off switch with a 280 Hz spring knob.
pub fn toggle(ui: &mut egui::Ui, on: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(TOGGLE_SIZE, Sense::click());
    let target = if on { 1.0_f32 } else { 0.0 };
    let dt = animations::dt(ui.ctx());
    let mut progress = ui
        .ctx()
        .data(|data| data.get_temp::<f32>(response.id).unwrap_or(target));
    progress = animations::smooth_lerp(progress, target, 30.0, dt);
    ui.ctx()
        .data_mut(|data| data.insert_temp(response.id, progress));
    animations::repaint_while(ui.ctx(), (progress - target).abs() > 0.001);

    let radius = CornerRadius::same(11);
    let fill = if on {
        palette::accent_deep()
    } else {
        palette::tile()
    };
    let painter = ui.painter();
    painter.rect_filled(rect, radius, fill);
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    let knob_x = rect.left() + rect.height() * 0.5
        + (rect.width() - rect.height()) * progress;
    painter.circle_filled(
        egui::pos2(knob_x, rect.center().y),
        7.2,
        if on {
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

/// Rounded selection or action pill.
pub fn pill(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let (fill, text_color, stroke) = if selected {
        (
            palette::accent_deep(),
            palette::text(),
            Stroke::new(1.0_f32, palette::accent()),
        )
    } else {
        (
            palette::tile(),
            palette::text_muted(),
            Stroke::new(1.0_f32, palette::border()),
        )
    };
    let button = egui::Button::new(
        RichText::new(label)
            .size(10.5)
            .color(text_color),
    )
    .fill(fill)
    .stroke(stroke)
    .corner_radius(CornerRadius::same(255))
    .min_size(Vec2::new(0.0, 26.0));
    let response = ui.add(button);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Primary action button.
pub fn action_button(ui: &mut egui::Ui, label: &str, primary: bool) -> egui::Response {
    let fill = if primary {
        palette::accent_deep()
    } else {
        palette::tile()
    };
    let button = egui::Button::new(
        RichText::new(label)
            .size(10.0)
            .strong()
            .color(if primary {
                Color32::WHITE
            } else {
                palette::text()
            }),
    )
    .fill(fill)
    .stroke(Stroke::new(
        1.0_f32,
        if primary {
            palette::accent()
        } else {
            palette::border()
        },
    ))
    .corner_radius(CornerRadius::same(255))
    .min_size(Vec2::new(0.0, 24.0));
    let response = ui.add(button);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Crisp vector close button used by the pane header.
pub fn close_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(
            rect,
            CornerRadius::same(palette::RADIUS_TILE),
            palette::tile_hover(),
        );
    }
    let color = if response.hovered() {
        palette::text()
    } else {
        palette::text_muted()
    };
    icons::paint(painter, rect.center(), 13.0, color, Icon::Close);
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Small headline metric card.
pub fn stat_card(ui: &mut egui::Ui, label: &str, value: &str) {
    egui::Frame::new()
        .fill(palette::editor())
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(38.0);
            ui.label(
                RichText::new(label)
                    .size(8.5)
                    .color(palette::text_dim()),
            );
            ui.label(
                RichText::new(value)
                    .size(13.0)
                    .strong()
                    .color(palette::text()),
            );
        });
}

/// Thin structural divider.
pub fn divider(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 1.0),
        Sense::hover(),
    );
    ui.painter().rect_filled(rect, 0.0, palette::border());
}

/// Empty state line shared by the tabs.
pub fn empty_hint(ui: &mut egui::Ui, text: &str) {
    egui::Frame::new()
        .fill(palette::editor())
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .corner_radius(CornerRadius::same(11))
        .inner_margin(Margin::symmetric(12, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(text)
                        .size(10.0)
                        .color(palette::text_muted()),
                );
            });
        });
}

/// Applies a global alpha to an existing color.
pub fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}
