#![allow(dead_code)]

// NodHarness workspace chat surface.
//
// A spacious, chat-first local model workspace drawn on a deep obsidian canvas.
// The full workspace view owns a persistent conversation sidebar, a wide
// 860 px centered reading column, the message feed with collapsible reasoning
// boxes and rich Markdown, and a bottom composer carrying a circular context
// gauge, live streaming telemetry, quick prompt chips and a prominent
// Send / Stop control.
//
// The surface only requests actions; `NodHarness` applies them after the frame
// so the UI never mutates shared harness state in the middle of a draw pass.
use std::collections::HashMap;

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Pos2, Rect, RichText, Sense, Shape,
    Stroke, StrokeKind, Vec2,
};

use crate::modules::animations;
use crate::modules::code_editor::CodeEditor;
use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::palette;

use super::harness_db::{now_seconds, ChatSession};
use super::modes::{GoalPlan, Mode, PlanStep, StepStatus};
use super::{Accordion, FeedItem, FeedRole, HarnessTab, NodHarness, ThinkBlock};

// ---------------------------------------------------------------------------
// Deep obsidian palette
// ---------------------------------------------------------------------------
// The workspace owns a fixed obsidian palette so the chat surface keeps its
// deep-black character regardless of the active editor theme preset.

/// Main conversation canvas.
const CANVAS: Color32 = Color32::from_rgb(0x0B, 0x0B, 0x0E);
/// Conversation sidebar.
const SIDEBAR_SURFACE: Color32 = Color32::from_rgb(0x13, 0x13, 0x18);
/// Cards, composer and raised panels.
const CARD: Color32 = Color32::from_rgb(0x18, 0x18, 0x1F);
/// Inactive tiles and input fills.
const TILE: Color32 = Color32::from_rgb(0x1E, 0x1E, 0x26);
/// Hovered tiles and quiet controls.
const TILE_HOVER: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x34);
/// Subtle structural border.
const BORDER: Color32 = Color32::from_rgb(0x26, 0x26, 0x30);
/// Crisp primary text.
const TEXT: Color32 = Color32::from_rgb(0xF4, 0xF4, 0xF6);
/// Muted secondary text.
const TEXT_MUTED: Color32 = Color32::from_rgb(0xA1, 0xA1, 0xAA);
/// Tertiary text and quiet chrome.
const TEXT_DIM: Color32 = Color32::from_rgb(0x6E, 0x6E, 0x7A);
/// Context gauge track.
const GAUGE_TRACK: Color32 = Color32::from_rgb(0x27, 0x27, 0x2F);
/// Pure white used by the context arc and primary controls.
const CRISP_WHITE: Color32 = Color32::from_rgb(0xFA, 0xFA, 0xFB);
/// Near-black ink used on top of white primary controls.
const INK: Color32 = Color32::from_rgb(0x0B, 0x0B, 0x0E);

/// Body copy size of the conversation.
const BODY_SIZE: f32 = 15.5;
/// Comfortable body line height (1.45 of the font size).
const BODY_LINE: f32 = BODY_SIZE * 1.45;
/// Reasoning box fill.
const THOUGHT_BG: Color32 = Color32::from_rgb(0x12, 0x12, 0x17);
/// Reasoning box border.
const THOUGHT_BORDER: Color32 = Color32::from_rgb(0x26, 0x26, 0x30);

/// Width of the conversation column inside the workspace.
pub const COLUMN_WIDTH: f32 = 860.0;

/// Actions requested by the chat surface.
#[derive(Default)]
pub struct HarnessAction {
    pub send: Option<String>,
    pub load_gguf: bool,
    pub refresh_models: bool,
    pub run_step: bool,
    pub cancel_goal: bool,
    /// Restore one file-modifying tool card: `(feed index, tool index)`.
    pub undo_tool: Option<(usize, usize)>,
    /// Restore every AI edit of one assistant turn.
    pub revert_turn: Option<usize>,
    /// Restore every AI edit captured by the active goal pipeline.
    pub revert_goal: bool,
    pub apply_code: Option<String>,
    pub regenerate: bool,
    pub stop: bool,
    pub new_chat: bool,
    pub select_chat: Option<String>,
    pub delete_chat: Option<String>,
}

/// Stable id shared by the prompt composer and the Enter-to-send shortcut.
fn composer_id() -> Id {
    Id::new("nod_harness_composer")
}

/// Draws the full NodHarness workspace: sidebar, column and composer.
pub fn show_workspace(
    ui: &mut egui::Ui,
    harness: &mut NodHarness,
    editor: &mut CodeEditor,
) -> HarnessAction {
    harness.poll_discovery();

    let live = live_telemetry(ui, harness);
    let dt = animations::dt(ui.ctx());
    let limit = harness.context_limit().max(1);
    let context_target = (live.context as f32 / limit as f32).clamp(0.0, 1.0);
    harness.ui.context_fill.set(context_target);
    let goal_target = harness
        .mode
        .plan
        .as_ref()
        .map(|plan| plan.fraction())
        .unwrap_or(0.0);
    harness.ui.goal_fill.set(goal_target);
    harness.ui.tab_slide.set(harness.ui.tab.index() as f32);

    let mut active = harness.ui.context_fill.update(dt);
    active |= harness.ui.goal_fill.update(dt);
    active |= harness.ui.tab_slide.update(dt);

    let mut action = HarnessAction::default();
    let full = ui.available_rect_before_wrap();
    let height = full.height().max(1.0);
    ui.painter().rect_filled(full, 0.0, CANVAS);

    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                Vec2::new(super::SIDEBAR_WIDTH, height),
                Layout::top_down(Align::Min),
                |ui| sidebar(ui, harness, &mut action, height),
            );
            let split = ui.cursor().left();
            ui.painter().vline(
                split,
                full.y_range(),
                Stroke::new(1.0_f32, BORDER),
            );
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width().max(1.0), height),
                Layout::top_down(Align::Min),
                |ui| main_area(ui, harness, editor, &mut action, &mut active, height, live),
            );
        });
    });

    animations::repaint_while(
        ui.ctx(),
        active || harness.is_busy() || harness.has_live_thinking(),
    );
    action
}

// ---------------------------------------------------------------------------
// Conversation sidebar
// ---------------------------------------------------------------------------

/// Persistent conversation sidebar: brand, new chat, search and chat history.
fn sidebar(ui: &mut egui::Ui, harness: &mut NodHarness, action: &mut HarnessAction, height: f32) {
    egui::Frame::new()
        .fill(SIDEBAR_SURFACE)
        .inner_margin(egui::Margin::symmetric(14, 18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height((height - 36.0).max(1.0));

            ui.horizontal(|ui| {
                brand_mark(ui);
                ui.add_space(4.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("NodHarness")
                            .size(16.0)
                            .strong()
                            .color(TEXT),
                    );
                    ui.label(
                        RichText::new("Local agent workspace")
                            .size(11.5)
                            .color(TEXT_DIM),
                    );
                });
            });

            ui.add_space(16.0);
            if new_chat_button(ui).clicked() {
                action.new_chat = true;
            }

            ui.add_space(10.0);
            search_field(ui, harness);

            ui.add_space(12.0);
            let list_height = (ui.available_height() - 58.0).max(80.0);
            egui::ScrollArea::vertical()
                .id_salt("nodharness_chat_list")
                .auto_shrink([false, false])
                .max_height(list_height)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    chat_list(ui, harness, action);
                });

            session_footer(ui, harness);
        });
}

fn brand_mark(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(9), palette::accent_deep());
    icons::paint(
        ui.painter(),
        rect.center(),
        17.0,
        Color32::WHITE,
        Icon::Harness,
    );
}

/// Full-width accent "+ New Chat" action.
fn new_chat_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::click());
    let fill = if response.hovered() {
        palette::accent_deep().linear_multiply(1.25)
    } else {
        palette::accent_deep()
    };
    let radius = CornerRadius::same(palette::RADIUS_TILE);
    ui.painter().rect_filled(rect, radius, fill);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0_f32, palette::accent_alpha(120)),
        StrokeKind::Inside,
    );
    let center = rect.center();
    ui.painter().line_segment(
        [
            Pos2::new(rect.left() + 18.0, center.y),
            Pos2::new(rect.left() + 26.0, center.y),
        ],
        Stroke::new(1.5_f32, Color32::WHITE),
    );
    ui.painter().line_segment(
        [
            Pos2::new(rect.left() + 22.0, center.y - 4.0),
            Pos2::new(rect.left() + 22.0, center.y + 4.0),
        ],
        Stroke::new(1.5_f32, Color32::WHITE),
    );
    ui.painter().text(
        Pos2::new(rect.left() + 36.0, center.y),
        Align2::LEFT_CENTER,
        "New Chat",
        FontId::proportional(13.5),
        Color32::WHITE,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn search_field(ui: &mut egui::Ui, harness: &mut NodHarness) {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(palette::RADIUS_TILE))
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                icons::paint(
                    ui.painter(),
                    rect.center(),
                    12.0,
                    TEXT_DIM,
                    Icon::Search,
                );
                ui.add(
                    egui::TextEdit::singleline(&mut harness.chat_search)
                        .hint_text(RichText::new("Search chats").color(TEXT_DIM))
                        .frame(false)
                        .desired_width(f32::INFINITY)
                        .font(FontId::proportional(13.0))
                        .text_color(TEXT),
                );
            });
        });
}

/// Grouped conversation list with instant switching and per-row deletion.
fn chat_list(ui: &mut egui::Ui, harness: &mut NodHarness, action: &mut HarnessAction) {
    let needle = harness.chat_search.trim().to_lowercase();
    let now = now_seconds();
    let mut chats: Vec<&ChatSession> = harness
        .chats
        .iter()
        .filter(|chat| needle.is_empty() || chat.title.to_lowercase().contains(&needle))
        .collect();
    chats.sort_by(|a, b| b.updated.cmp(&a.updated));

    if chats.is_empty() {
        ui.add_space(6.0);
        ui.label(
            RichText::new(if needle.is_empty() {
                "No conversations yet"
            } else {
                "No matching chats"
            })
            .size(12.0)
            .italics()
            .color(TEXT_DIM),
        );
        return;
    }

    let mut group = "";
    for chat in chats {
        let label = chat.group(now);
        if label != group {
            if !group.is_empty() {
                ui.add_space(8.0);
            }
            group_label(ui, label);
            group = label;
        }
        chat_row(ui, chat, harness.active_chat.as_deref() == Some(chat.id.as_str()), action);
    }
}

fn group_label(ui: &mut egui::Ui, label: &str) {
    ui.add_space(2.0);
    ui.label(
        RichText::new(label)
            .size(11.5)
            .strong()
            .color(TEXT_DIM),
    );
    ui.add_space(2.0);
}

fn chat_row(
    ui: &mut egui::Ui,
    chat: &ChatSession,
    selected: bool,
    action: &mut HarnessAction,
) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 48.0), Sense::click());
    let hovered = response.hovered();
    let radius = CornerRadius::same(palette::RADIUS_TILE);

    if selected {
        ui.painter()
            .rect_filled(rect, radius, palette::accent_deep().linear_multiply(0.55));
    } else if hovered {
        ui.painter().rect_filled(rect, radius, TILE);
    }

    ui.painter().text(
        Pos2::new(rect.left() + 11.0, rect.top() + 16.0),
        Align2::LEFT_CENTER,
        truncate(&chat.title, 23),
        FontId::proportional(13.0),
        if selected || hovered {
            TEXT
        } else {
            TEXT_MUTED
        },
    );
    let preview = chat.preview();
    if !preview.is_empty() {
        ui.painter().text(
            Pos2::new(rect.left() + 11.0, rect.top() + 33.0),
            Align2::LEFT_CENTER,
            truncate(&preview, 26),
            FontId::proportional(11.0),
            TEXT_DIM,
        );
    }

    let delete_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 14.0, rect.center().y),
        Vec2::splat(22.0),
    );
    let delete = ui.interact(
        delete_rect,
        Id::new(("nodharness_delete_chat", &chat.id)),
        Sense::click(),
    );
    if hovered || selected {
        if delete.hovered() {
            ui.painter().rect_filled(
                delete_rect,
                CornerRadius::same(6),
                TILE_HOVER,
            );
        }
        icons::paint(
            ui.painter(),
            delete_rect.center(),
            9.0,
            if delete.hovered() {
                palette::danger()
            } else {
                TEXT_DIM
            },
            Icon::Close,
        );
    }

    if delete.clicked() {
        action.delete_chat = Some(chat.id.clone());
    } else if response.clicked() && !delete.hovered() {
        action.select_chat = Some(chat.id.clone());
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

/// Session telemetry pinned to the bottom of the sidebar.
fn session_footer(ui: &mut egui::Ui, harness: &NodHarness) {
    let model = harness
        .selected_model()
        .map(|model| model.name.clone())
        .unwrap_or_else(|| "no local model".to_owned());
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(palette::RADIUS_TILE))
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new(truncate(&model, 24))
                    .size(11.5)
                    .color(TEXT_MUTED),
            );
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{} tok", fmt_num(harness.session_tokens)))
                        .size(11.5)
                        .color(TEXT_DIM),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(fmt_rate(harness.live_tokens_per_second))
                            .size(11.5)
                            .color(palette::ok()),
                    );
                });
            });
        });
}

// ---------------------------------------------------------------------------
// Center column
// ---------------------------------------------------------------------------

/// Draws the workspace center area with the conversation header.
fn main_area(
    ui: &mut egui::Ui,
    harness: &mut NodHarness,
    editor: &mut CodeEditor,
    action: &mut HarnessAction,
    active: &mut bool,
    height: f32,
    live: LiveTelemetry,
) {
    egui::Frame::new()
        .fill(CANVAS)
        .inner_margin(egui::Margin::symmetric(32, 20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height((height - 40.0).max(1.0));
            center_header(ui, harness, live);
            ui.add_space(14.0);
            match harness.ui.tab {
                HarnessTab::Chat => chat_center(ui, harness, editor, action, active, live),
                HarnessTab::Stats => {
                    let body = ui.available_height().max(120.0);
                    column(ui, body, |ui| stats_panel(ui, harness, active));
                }
                HarnessTab::Models => {
                    let body = ui.available_height().max(120.0);
                    column(ui, body, |ui| models_panel(ui, harness, action));
                }
            }
        });
}

fn center_header(ui: &mut egui::Ui, harness: &mut NodHarness, live: LiveTelemetry) {
    let title = harness
        .active_chat
        .as_ref()
        .and_then(|id| harness.chats.iter().find(|chat| &chat.id == id))
        .map(|chat| chat.title.clone())
        .unwrap_or_else(|| "New chat".to_owned());
    let model = harness
        .selected_model()
        .map(|model| model.name.clone())
        .unwrap_or_else(|| "no local model discovered".to_owned());

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), 56.0),
        Layout::left_to_right(Align::Center),
        |ui| {
            assistant_avatar(ui);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(truncate(&title, 52))
                        .size(20.0)
                        .strong()
                        .color(TEXT),
                );
                ui.label(RichText::new(model).size(12.5).color(TEXT_DIM));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                surface_tabs(ui, harness);
                ui.add_space(20.0);
                context_readout(ui, harness, live, true);
                ui.add_space(16.0);
                if ui.available_width() > 150.0 {
                    live_badge(ui, live, false);
                }
            });
        },
    );

    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [
            Pos2::new(rect.left(), rect.center().y),
            Pos2::new(rect.right(), rect.center().y),
        ],
        Stroke::new(1.0_f32, BORDER),
    );
}

/// Circular white context gauge plus live context numbers.
fn context_readout(ui: &mut egui::Ui, harness: &NodHarness, live: LiveTelemetry, large: bool) {
    let used = live.context;
    let limit = harness.context_limit().max(1);
    let fraction = (used as f64 / limit as f64).clamp(0.0, 1.0) as f32;
    ui.horizontal(|ui| {
        context_gauge(ui, fraction, 18.0);
        ui.add_space(8.0);
        ui.vertical(|ui| {
            ui.label(
                RichText::new(format!(
                    "{} / {} · {}",
                    fmt_num(used),
                    fmt_num(limit),
                    fmt_percent(fraction)
                ))
                .size(if large { 14.0 } else { 12.5 })
                .strong()
                .color(TEXT),
            );
            ui.label(
                RichText::new("context window")
                    .size(if large { 10.5 } else { 10.0 })
                    .color(TEXT_DIM),
            );
        });
    });
}

/// Crisp white arc on a dark track, filling clockwise from twelve o'clock.
fn context_gauge(ui: &mut egui::Ui, fraction: f32, diameter: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::hover());
    let center = rect.center();
    let radius = (diameter * 0.5 - 1.4).max(2.0);
    ui.painter()
        .circle_stroke(center, radius, Stroke::new(2.0_f32, GAUGE_TRACK));

    let fraction = fraction.clamp(0.0, 1.0);
    if fraction <= 0.001 {
        return;
    }
    let start = -std::f32::consts::FRAC_PI_2;
    let sweep = fraction * std::f32::consts::TAU;
    let steps = ((fraction * 72.0).ceil() as usize).max(3);
    let mut points = Vec::with_capacity(steps + 1);
    for step in 0..=steps {
        let angle = start + sweep * (step as f32 / steps as f32);
        points.push(Pos2::new(
            center.x + radius * angle.cos(),
            center.y + radius * angle.sin(),
        ));
    }
    if let (Some(first), Some(last)) = (points.first(), points.last()) {
        ui.painter().circle_filled(*first, 1.0, CRISP_WHITE);
        ui.painter().circle_filled(*last, 1.0, CRISP_WHITE);
    }
    ui.painter()
        .add(Shape::line(points, Stroke::new(2.0_f32, CRISP_WHITE)));
}

/// Pulsing live generation badge with the smooth decoding rate and token count.
fn live_badge(ui: &mut egui::Ui, live: LiveTelemetry, compact: bool) {
    let border = if live.streaming {
        Color32::from_rgba_unmultiplied(
            0xFA,
            0xFA,
            0xFB,
            (34.0 + 46.0 * live.pulse).round().clamp(0.0, 255.0) as u8,
        )
    } else {
        BORDER
    };
    egui::Frame::new()
        .fill(TILE)
        .corner_radius(CornerRadius::same(palette::RADIUS_PILL))
        .stroke(Stroke::new(1.0_f32, border))
        .inner_margin(egui::Margin::symmetric(if compact { 8 } else { 10 }, if compact { 3 } else { 5 }))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                let alpha = if live.streaming {
                    (120.0 + 135.0 * live.pulse).round().clamp(0.0, 255.0) as u8
                } else {
                    90
                };
                if live.streaming {
                    ui.painter().circle_filled(
                        dot.center(),
                        3.5 + 1.6 * live.pulse,
                        Color32::from_rgba_unmultiplied(0xFA, 0xFA, 0xFB, 24),
                    );
                }
                ui.painter().circle_filled(
                    dot.center(),
                    2.4,
                    Color32::from_rgba_unmultiplied(0xFA, 0xFA, 0xFB, alpha),
                );
                ui.label(
                    RichText::new(format!(
                        "{} · {} tok",
                        fmt_rate(live.rate as f64),
                        fmt_num(live.tokens)
                    ))
                    .size(if compact { 11.0 } else { 12.5 })
                    .color(if live.streaming { TEXT } else { TEXT_MUTED }),
                );
            });
        });
}

/// Compact Chat / Stats / Models switcher with a sliding indicator.
fn surface_tabs(ui: &mut egui::Ui, harness: &mut NodHarness) {
    let segment = 66.0;
    let height = 30.0;
    let tabs = HarnessTab::ALL;
    let (rect, _) =
        ui.allocate_exact_size(Vec2::new(segment * tabs.len() as f32, height), Sense::hover());
    let radius = CornerRadius::same(palette::RADIUS_PILL);
    ui.painter().rect_filled(rect, radius, CARD);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0_f32, BORDER),
        StrokeKind::Inside,
    );

    let slide = harness
        .ui
        .tab_slide
        .value()
        .clamp(0.0, tabs.len() as f32 - 1.0);
    let inset = 3.5;
    let indicator = Rect::from_min_size(
        Pos2::new(rect.left() + inset + slide * segment, rect.top() + inset),
        Vec2::new(segment - inset * 2.0, height - inset * 2.0),
    );
    ui.painter()
        .rect_filled(indicator, radius, palette::accent_deep());

    for (index, tab) in tabs.iter().enumerate() {
        let segment_rect = Rect::from_min_size(
            Pos2::new(rect.left() + index as f32 * segment, rect.top()),
            Vec2::new(segment, height),
        );
        let response = ui.interact(
            segment_rect,
            Id::new(("nodharness_tab", index)),
            Sense::click(),
        );
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if response.clicked() {
            harness.ui.tab = *tab;
        }
        let active = *tab == harness.ui.tab;
        ui.painter().text(
            segment_rect.center(),
            Align2::CENTER_CENTER,
            tab.label(),
            FontId::proportional(12.5),
            if active {
                Color32::WHITE
            } else {
                TEXT_MUTED
            },
        );
    }
}

/// Centers a fixed-width column inside the available width.
fn column(ui: &mut egui::Ui, height: f32, add: impl FnOnce(&mut egui::Ui)) {
    let width = ui.available_width();
    let col = width.min(COLUMN_WIDTH);
    let pad = ((width - col) * 0.5).max(0.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(pad);
        ui.allocate_ui_with_layout(Vec2::new(col, height), Layout::top_down(Align::Min), |ui| {
            ui.set_width(col);
            add(ui);
        });
    });
}

/// Chat tab: active goal banner, feed and the bottom composer.
fn chat_center(
    ui: &mut egui::Ui,
    harness: &mut NodHarness,
    editor: &mut CodeEditor,
    action: &mut HarnessAction,
    active: &mut bool,
    live: LiveTelemetry,
) {
    let width = ui.available_width();
    let col = width.min(COLUMN_WIDTH);
    let pad = ((width - col) * 0.5).max(0.0);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(pad);
        ui.vertical(|ui| {
            ui.set_width(col);
            if harness.mode.plan.is_some() {
                goal_banner(ui, harness, action);
            }
            let height = ui.available_height().max(160.0);
            ui.allocate_ui_with_layout(
                Vec2::new(col, height),
                Layout::bottom_up(Align::Min),
                |ui| {
                    ui.set_width(col);
                    composer(ui, harness, editor, action, live);
                    ui.add_space(14.0);
                    let feed_height = ui.available_height().max(120.0);
                    if harness.feed.is_empty() {
                        harness.ui.feed_scroll = 0.0;
                        harness.ui.feed_follow = true;
                        welcome(ui, harness, feed_height);
                        return;
                    }
                    feed(ui, harness, action, active, feed_height);
                },
            );
        });
    });
}

fn feed(
    ui: &mut egui::Ui,
    harness: &mut NodHarness,
    action: &mut HarnessAction,
    active: &mut bool,
    height: f32,
) {
    let fallback_model = harness
        .selected_model()
        .map(|model| model.name.clone())
        .unwrap_or_else(|| "local model".to_owned());
    let count = harness.feed.len();
    let plan = harness.mode.plan.as_ref();
    let items = &harness.feed;
    let states = &mut harness.ui.accordions;
    let mut area = egui::ScrollArea::vertical()
        .id_salt("nod_harness_feed")
        .auto_shrink([false, false])
        .max_height(height);
    if harness.ui.feed_follow {
        area = area.vertical_scroll_offset(harness.ui.feed_scroll);
    }
    let output = area.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            for index in 0..count {
                feed_item(
                    ui,
                    index,
                    &items[index],
                    &fallback_model,
                    action,
                    states,
                    plan,
                    active,
                );
                ui.add_space(22.0);
            }
        });
    });

    let max_offset = (output.content_size.y - output.inner_rect.height()).max(0.0);
    let actual = output.state.offset.y;
    if harness.ui.feed_follow {
        // A manual scroll up pauses the tail follow until the user returns.
        if actual + 2.0 < harness.ui.feed_scroll.min(max_offset) {
            harness.ui.feed_follow = false;
            harness.ui.feed_scroll = actual;
        } else {
            let dt = animations::dt(ui.ctx());
            harness.ui.feed_scroll =
                animations::smooth_lerp(harness.ui.feed_scroll, max_offset, 16.0, dt);
            if (harness.ui.feed_scroll - max_offset).abs() > 0.5 {
                *active = true;
                ui.ctx().request_repaint();
            }
        }
    } else if actual + 2.0 >= max_offset {
        harness.ui.feed_follow = true;
        harness.ui.feed_scroll = max_offset;
    }
}

/// Chat-first empty state shown before the first message.
fn welcome(ui: &mut egui::Ui, harness: &mut NodHarness, height: f32) {
    let height = height.max(140.0);
    egui::ScrollArea::vertical()
        .id_salt("nod_harness_welcome")
        .auto_shrink([false, false])
        .max_height(height)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add_space(18.0);
            ui.horizontal(|ui| {
                assistant_avatar(ui);
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("NodHarness")
                            .color(TEXT)
                            .strong()
                            .size(22.0)
                            .line_height(Some(30.0)),
                    );
                    ui.label(
                        RichText::new(
                            "A private local agent for this project. Plan first, or build straight into the editor.",
                        )
                        .color(TEXT_MUTED)
                        .size(14.5),
                    );
                });
            });
            ui.add_space(26.0);
            ui.label(
                RichText::new("Start with a prompt")
                    .color(TEXT_DIM)
                    .size(11.5)
                    .strong(),
            );
            ui.add_space(8.0);

            for suggestion in [
                "Summarize this project architecture",
                "Plan a refactor of the storage scanner",
                "Explain the open file line by line",
                "Find the riskiest code in this repository",
            ] {
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(suggestion)
                                .color(TEXT)
                                .size(14.0),
                        )
                        .fill(CARD)
                        .stroke(Stroke::new(1.0_f32, BORDER))
                        .corner_radius(CornerRadius::same(palette::RADIUS_TILE))
                        .min_size(Vec2::new(0.0, 40.0))
                        .wrap(),
                    )
                    .clicked()
                {
                    harness.input = suggestion.to_owned();
                    ui.memory_mut(|memory| memory.request_focus(composer_id()));
                }
                ui.add_space(4.0);
            }
            ui.add_space(12.0);
            ui.label(
                RichText::new("Tip: type /goal <objective> for an interactive checklist.")
                    .color(TEXT_DIM)
                    .size(12.5),
            );
        });
}

// ---------------------------------------------------------------------------
// Feed entries
// ---------------------------------------------------------------------------

/// One feed entry with reference-grade chat bubbles.
fn feed_item(
    ui: &mut egui::Ui,
    index: usize,
    item: &FeedItem,
    fallback_model: &str,
    action: &mut HarnessAction,
    states: &mut HashMap<Id, Accordion>,
    plan: Option<&GoalPlan>,
    active: &mut bool,
) {
    match item.role {
        FeedRole::User => user_bubble(ui, item),
        FeedRole::Assistant => {
            assistant_bubble(ui, index, item, fallback_model, action, states, plan, active)
        }
        FeedRole::System => system_bubble(ui, item),
    }
}

/// User message aligned right inside a generous dark bubble.
fn user_bubble(ui: &mut egui::Ui, item: &FeedItem) {
    let width = ui.available_width();
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        egui::Frame::new()
            .fill(TILE)
            .corner_radius(CornerRadius::same(18))
            .stroke(Stroke::new(1.0_f32, BORDER))
            .inner_margin(egui::Margin::symmetric(18, 12))
            .show(ui, |ui| {
                ui.set_max_width((width * 0.76).max(160.0));
                ui.add(
                    egui::Label::new(
                        RichText::new(&item.text)
                            .color(TEXT)
                            .size(BODY_SIZE)
                            .line_height(Some(BODY_LINE)),
                    )
                    .wrap(),
                );
            });
    });
}

/// Assistant message: model badge, thought box, Markdown, actions and metrics.
fn assistant_bubble(
    ui: &mut egui::Ui,
    index: usize,
    item: &FeedItem,
    fallback_model: &str,
    action: &mut HarnessAction,
    states: &mut HashMap<Id, Accordion>,
    plan: Option<&GoalPlan>,
    active: &mut bool,
) {
    ui.set_width(ui.available_width());
    ui.horizontal(|ui| {
        assistant_avatar(ui);
        ui.add_space(2.0);
        model_badge(ui, &turn_model(item, fallback_model));
    });

    if let Some(think) = item.think.as_ref() {
        ui.add_space(10.0);
        thought_box(ui, index, think, states, active);
    }

    if !item.text.trim().is_empty() {
        ui.add_space(12.0);
        let mut markdown = super::markdown::MarkdownActions::default();
        super::markdown::render(ui, &item.text, &mut markdown);
        if let Some(code) = markdown.apply_code {
            action.apply_code = Some(code);
        }
    }

    if item.is_goal {
        if let Some(plan) = plan {
            ui.add_space(10.0);
            goal_pipeline(ui, plan, action, active);
        }
    }

    for (tool_index, trace) in item.tools.iter().enumerate() {
        ui.add_space(8.0);
        tool_card(ui, states, index, tool_index, trace, Some(&mut *action), active);
    }

    if item
        .tools
        .iter()
        .any(|trace| trace.backup.is_some() && !trace.reverted)
    {
        ui.add_space(8.0);
        if pill_button(ui, "Revert All Turn Edits", false).clicked() {
            action.revert_turn = Some(index);
        }
    }

    if item.text.trim().is_empty() {
        return;
    }

    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if copy_button(ui)
            .on_hover_text("Copy")
            .clicked()
        {
            ui.ctx().copy_text(item.text.clone());
        }
        if regenerate_button(ui)
            .on_hover_text("Regenerate")
            .clicked()
        {
            action.regenerate = true;
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if item.tokens_per_second > 0.0 {
                metric_badge(ui, &fmt_rate(item.tokens_per_second), palette::ok());
            }
            if item.output_tokens > 0 {
                metric_badge(
                    ui,
                    &format!("{} tok", fmt_num(item.output_tokens)),
                    TEXT_MUTED,
                );
            }
        });
    });
}

fn system_bubble(ui: &mut egui::Ui, item: &FeedItem) {
    let width = ui.available_width();
    ui.horizontal(|ui| {
        egui::Frame::new()
            .fill(TILE)
            .corner_radius(CornerRadius::same(palette::RADIUS_PILL))
            .stroke(Stroke::new(1.0_f32, palette::accent_alpha(70)))
            .inner_margin(egui::Margin::symmetric(12, 6))
            .show(ui, |ui| {
                ui.set_max_width((width - 12.0).max(80.0));
                ui.label(
                    RichText::new(&item.text)
                        .color(TEXT_MUTED)
                        .size(12.5),
                );
            });
    });
}

/// Model badge shown above every assistant turn.
fn model_badge(ui: &mut egui::Ui, model: &str) {
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(palette::RADIUS_PILL))
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(7.0), Sense::hover());
                ui.painter()
                    .circle_filled(dot.center(), 2.8, palette::accent());
                ui.label(
                    RichText::new(truncate(model, 28))
                        .size(12.0)
                        .color(TEXT_MUTED),
                );
            });
        });
}

/// Collapsible "Thought for X seconds" reasoning box from the reference UI.
fn thought_box(
    ui: &mut egui::Ui,
    index: usize,
    think: &ThinkBlock,
    states: &mut HashMap<Id, Accordion>,
    active: &mut bool,
) {
    if think.live() {
        ui.ctx().request_repaint();
    }
    let id = Id::new(("nod_thought", index));
    let state = states.entry(id).or_insert_with(|| Accordion::new(false));

    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 38.0), Sense::click());
    let radius = CornerRadius::same(12);
    ui.painter().rect_filled(rect, radius, THOUGHT_BG);
    ui.painter().rect_stroke(
        rect,
        radius,
        Stroke::new(1.0_f32, THOUGHT_BORDER),
        StrokeKind::Inside,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if response.clicked() {
        state.open = !state.open;
    }

    let label = if think.live() {
        format!("Thinking for {:.1} seconds", think.seconds())
    } else {
        format!("Thought for {:.1} seconds", think.seconds())
    };
    ui.painter().text(
        Pos2::new(rect.left() + 14.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        TEXT_MUTED,
    );
    icons::paint(
        ui.painter(),
        Pos2::new(rect.right() - 15.0, rect.center().y),
        12.0,
        TEXT_DIM,
        if state.open {
            Icon::ChevronUp
        } else {
            Icon::ChevronDown
        },
    );

    state.progress.set(if state.open { 1.0 } else { 0.0 });
    *active |= state.progress.update(animations::dt(ui.ctx()));
    let reveal = state.progress.value();
    if reveal <= 0.001 {
        return;
    }

    ui.add_space(3.0);
    let output = egui::ScrollArea::vertical()
        .id_salt(("nod_thought_body", index))
        .auto_shrink([false, true])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .max_height((state.height.max(20.0) * reveal).max(1.0))
        .show(ui, |ui| {
            egui::Frame::new()
                .fill(THOUGHT_BG)
                .corner_radius(CornerRadius::same(12))
                .stroke(Stroke::new(1.0_f32, THOUGHT_BORDER))
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.add(
                        egui::Label::new(
                            RichText::new(&think.text)
                                .color(TEXT_MUTED)
                                .size(12.5)
                                .monospace()
                                .line_height(Some(18.5)),
                        )
                        .wrap(),
                    );
                });
        });
    let content_height = output.content_size.y.max(1.0);
    if (content_height - state.height).abs() > 0.5 {
        state.height = content_height;
        *active = true;
    }
}

/// Collapsible tool-call execution card.
fn tool_card(
    ui: &mut egui::Ui,
    states: &mut HashMap<Id, Accordion>,
    feed_index: usize,
    tool_index: usize,
    trace: &super::harness_db::ToolTrace,
    mut action: Option<&mut HarnessAction>,
    active: &mut bool,
) {
    let target = extract_target(&trace.arguments);
    let summary = if trace.reverted {
        "Reverted".to_owned()
    } else {
        diff_summary(&trace.result, trace.ok)
    };
    let color = if trace.reverted {
        TEXT_MUTED
    } else if trace.ok {
        palette::ok()
    } else {
        palette::danger()
    };
    let label = format!(
        "Tool Call - {} - {} - {}",
        trace.name,
        truncate(&target, 26),
        summary
    );
    accordion(
        ui,
        states,
        Id::new(("nod_tool", feed_index, tool_index)),
        false,
        &label,
        color,
        active,
        |ui| {
            egui::Frame::new()
                .fill(TILE)
                .corner_radius(CornerRadius::same(palette::RADIUS_TILE))
                .stroke(Stroke::new(1.0_f32, BORDER))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        status_icon(ui, trace.ok);
                        ui.label(
                            RichText::new(&trace.name)
                                .color(TEXT)
                                .strong()
                                .size(12.5)
                                .monospace(),
                        );
                        ui.label(
                            RichText::new(&target)
                                .color(TEXT_MUTED)
                                .size(12.0)
                                .monospace(),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(&summary)
                                    .color(color)
                                    .size(12.0)
                                    .monospace(),
                            );
                        });
                    });
                    if !trace.arguments.is_empty() {
                        ui.add_space(4.0);
                        field_label(ui, "arguments");
                        ui.add(
                            egui::Label::new(
                                RichText::new(truncate(&trace.arguments, 420))
                                    .color(TEXT_MUTED)
                                    .size(12.0)
                                    .monospace(),
                            )
                            .wrap(),
                        );
                    }
                    if !trace.result.is_empty() {
                        ui.add_space(4.0);
                        field_label(ui, "result");
                        ui.add(
                            egui::Label::new(
                                RichText::new(truncate(&trace.result, 900))
                                    .color(TEXT_MUTED)
                                    .size(12.0)
                                    .monospace(),
                            )
                            .wrap(),
                        );
                    }
                });
        },
    );

    if trace.reverted {
        ui.add_space(4.0);
        status_badge(ui, "Reverted", TEXT_MUTED);
    } else if trace.backup.is_some() && trace.ok {
        ui.add_space(4.0);
        if let Some(action) = action.as_mut() {
            if pill_button(ui, "Undo AI Edit", false).clicked() {
                action.undo_tool = Some((feed_index, tool_index));
            }
        }
    }
}

/// Custom accordion driven by `animations::Transition` at the 280 Hz budget.
///
/// The body is measured once through a clipped scroll region, then revealed by
/// animating its height, so expand and collapse stay perfectly smooth.
fn accordion(
    ui: &mut egui::Ui,
    states: &mut HashMap<Id, Accordion>,
    id: Id,
    default_open: bool,
    label: &str,
    label_color: Color32,
    active: &mut bool,
    body: impl FnOnce(&mut egui::Ui),
) {
    let state = states
        .entry(id)
        .or_insert_with(|| Accordion::new(default_open));
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::click());
    if response.clicked() {
        state.open = !state.open;
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), TILE_HOVER);
    }

    state.progress.set(if state.open { 1.0 } else { 0.0 });
    *active |= state.progress.update(animations::dt(ui.ctx()));
    let reveal = state.progress.value();

    let icon = if reveal > 0.5 {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    icons::paint(
        ui.painter(),
        Pos2::new(rect.left() + 10.0, rect.center().y),
        11.0,
        TEXT_MUTED,
        icon,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 22.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(12.5),
        label_color,
    );

    if reveal <= 0.001 {
        return;
    }

    let max_height = (state.height.max(24.0) * reveal).max(1.0);
    let output = egui::ScrollArea::vertical()
        .id_salt(("nod_accordion", id))
        .auto_shrink([false, true])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .max_height(max_height)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            body(ui);
        });
    let content_height = output.content_size.y.max(1.0);
    if (content_height - state.height).abs() > 0.5 {
        state.height = content_height;
        *active = true;
    }
}

// ---------------------------------------------------------------------------
// Goal pipeline
// ---------------------------------------------------------------------------

/// Interactive `/goal` node pipeline card rendered inside the chat feed.
///
/// Every node shows its status dot, target file pill and the `fmt_num`-grouped
/// `+added / -removed` line counts of the AI edits it produced.
fn goal_pipeline(
    ui: &mut egui::Ui,
    plan: &GoalPlan,
    action: &mut HarnessAction,
    active: &mut bool,
) {
    let running = plan
        .steps
        .iter()
        .any(|step| step.status == StepStatus::Running);
    let pulse = (ui.input(|input| input.time) as f32 * 5.4).sin() * 0.5 + 0.5;
    if running {
        *active = true;
        ui.ctx().request_repaint();
    }
    let (done, total) = plan.progress();
    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
        .stroke(Stroke::new(1.0_f32, palette::accent_alpha(90)))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                status_badge(
                    ui,
                    if plan.completed {
                        "complete"
                    } else if running {
                        "running"
                    } else {
                        "planned"
                    },
                    if plan.completed {
                        palette::ok()
                    } else if running {
                        palette::accent()
                    } else {
                        TEXT_MUTED
                    },
                );
                ui.label(
                    RichText::new("Goal pipeline")
                        .color(palette::accent())
                        .strong()
                        .size(14.0),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} / {} steps",
                            fmt_num(done as u64),
                            fmt_num(total as u64)
                        ))
                        .color(TEXT_MUTED)
                        .size(12.5),
                    );
                });
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(truncate(&plan.objective, 96))
                    .color(TEXT)
                    .size(13.5),
            );
            ui.add_space(10.0);
            let last = plan.steps.len().saturating_sub(1);
            for (index, step) in plan.steps.iter().enumerate() {
                pipeline_node(ui, index, step, index == last, pulse, action);
                ui.add_space(2.0);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if pill_button(ui, "Continue", false).clicked() {
                    action.run_step = true;
                }
                if pill_button(ui, "Stop", false).clicked() {
                    action.cancel_goal = true;
                }
                if pill_button(ui, "Revert Goal", false).clicked() {
                    action.revert_goal = true;
                }
            });
        });
    ui.add_space(2.0);
}

/// One node of the vertical goal pipeline with its connector and metrics.
fn pipeline_node(
    ui: &mut egui::Ui,
    index: usize,
    step: &PlanStep,
    last: bool,
    pulse: f32,
    action: &mut HarnessAction,
) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 44.0), Sense::click());
    let clickable = matches!(step.status, StepStatus::Pending | StepStatus::Failed);
    if clickable && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if clickable && response.clicked() {
        action.run_step = true;
    }
    let painter = ui.painter();
    if response.hovered() {
        painter.rect_filled(
            rect.shrink2(Vec2::new(0.0, 2.0)),
            CornerRadius::same(8),
            TILE,
        );
    }

    let color = match step.status {
        StepStatus::Done => palette::ok(),
        StepStatus::Running => palette::accent(),
        StepStatus::Failed => palette::danger(),
        StepStatus::Pending => TEXT_DIM,
    };
    let dot = Pos2::new(rect.left() + 12.0, rect.top() + 18.0);
    if !last {
        painter.line_segment(
            [
                Pos2::new(dot.x, dot.y + 6.0),
                Pos2::new(dot.x, rect.bottom() + 6.0),
            ],
            Stroke::new(1.0_f32, BORDER),
        );
    }
    if step.status == StepStatus::Running {
        painter.circle_filled(
            dot,
            7.5 + 1.5 * pulse,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 30),
        );
    }
    painter.circle_filled(dot, 4.0, color);

    painter.text(
        Pos2::new(dot.x + 16.0, rect.top() + 12.0),
        Align2::LEFT_CENTER,
        format!(
            "{}. {}",
            fmt_num((index + 1) as u64),
            truncate(&step.title, 42)
        ),
        FontId::proportional(13.0),
        TEXT,
    );
    painter.text(
        Pos2::new(dot.x + 16.0, rect.top() + 31.0),
        Align2::LEFT_CENTER,
        step.status.label(),
        FontId::proportional(10.5),
        color,
    );

    let target = step.target.as_deref().unwrap_or("project scope");
    let target_font = FontId::proportional(10.5);
    let galley = painter.layout_no_wrap(
        truncate(target, 26),
        target_font.clone(),
        TEXT_MUTED,
    );
    let pill_width = galley.size().x + 16.0;
    let pill = Rect::from_min_size(
        Pos2::new(rect.right() - pill_width, rect.top() + 7.0),
        Vec2::new(pill_width, 20.0),
    );
    painter.rect_filled(pill, CornerRadius::same(palette::RADIUS_PILL), TILE);
    painter.rect_stroke(
        pill,
        CornerRadius::same(palette::RADIUS_PILL),
        Stroke::new(1.0_f32, BORDER),
        StrokeKind::Inside,
    );
    painter.text(
        pill.center(),
        Align2::CENTER_CENTER,
        truncate(target, 26),
        target_font,
        TEXT_MUTED,
    );

    let metric_font = FontId::proportional(10.5);
    let plus = format!("+{}", fmt_num(step.added));
    let minus = format!("-{}", fmt_num(step.removed));
    let plus_galley = painter.layout_no_wrap(plus.clone(), metric_font.clone(), palette::ok());
    let sep_galley = painter.layout_no_wrap(" / ".to_owned(), metric_font.clone(), TEXT_DIM);
    let minus_galley =
        painter.layout_no_wrap(minus.clone(), metric_font.clone(), palette::danger());
    let total_width = plus_galley.size().x + sep_galley.size().x + minus_galley.size().x;
    let start = Pos2::new(rect.right() - total_width, rect.top() + 34.0);
    painter.text(start, Align2::LEFT_CENTER, plus, metric_font.clone(), palette::ok());
    let sep_x = start.x + plus_galley.size().x;
    painter.text(
        Pos2::new(sep_x, start.y),
        Align2::LEFT_CENTER,
        " / ",
        metric_font.clone(),
        TEXT_DIM,
    );
    painter.text(
        Pos2::new(sep_x + sep_galley.size().x, start.y),
        Align2::LEFT_CENTER,
        minus,
        metric_font,
        palette::danger(),
    );
}

// ---------------------------------------------------------------------------
// Composer
// ---------------------------------------------------------------------------

/// Prominent rounded composer docked to the bottom of the Chat view.
fn composer(
    ui: &mut egui::Ui,
    harness: &mut NodHarness,
    editor: &mut CodeEditor,
    action: &mut HarnessAction,
    live: LiveTelemetry,
) {
    let id = composer_id();
    let focused = ui.memory(|memory| memory.has_focus(id));
    harness.ui.composer_focus.set(if focused { 1.0 } else { 0.0 });
    if harness
        .ui
        .composer_focus
        .update(animations::dt(ui.ctx()))
    {
        ui.ctx().request_repaint();
    }
    let glow = harness.ui.composer_focus.value().clamp(0.0, 1.0);
    let stroke = if focused {
        Color32::from_rgba_unmultiplied(
            0xFA,
            0xFA,
            0xFB,
            (110.0 + 100.0 * glow).round().clamp(0.0, 255.0) as u8,
        )
    } else if !harness.input.is_empty() {
        Color32::from_rgba_unmultiplied(0xFA, 0xFA, 0xFB, 70)
    } else {
        BORDER
    };

    let mut send_requested = false;
    let mut stop_requested = false;
    if focused && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
    {
        send_requested = true;
    }

    let response = egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(24))
        .stroke(Stroke::new(1.0_f32, stroke))
        .inner_margin(egui::Margin::symmetric(18, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_min_height(104.0);

            if harness.input.trim().is_empty() && harness.attachment.is_none() {
                quick_prompts(ui, harness);
                ui.add_space(12.0);
            }

            if let Some(path) = harness.attachment.clone() {
                ui.horizontal(|ui| {
                    let name = path
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    egui::Frame::new()
                        .fill(TILE)
                        .corner_radius(CornerRadius::same(palette::RADIUS_PILL))
                        .stroke(Stroke::new(1.0_f32, BORDER))
                        .inner_margin(egui::Margin::symmetric(12, 5))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (dot, _) =
                                    ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                                icons::paint(
                                    ui.painter(),
                                    dot.center(),
                                    8.0,
                                    TEXT_MUTED,
                                    Icon::File,
                                );
                                ui.label(
                                    RichText::new(truncate(&name, 30))
                                        .color(TEXT)
                                        .size(12.0),
                                );
                                if close_icon(ui, "Remove attachment").clicked() {
                                    harness.attachment = None;
                                }
                            });
                        });
                });
                ui.add_space(8.0);
            }

            ui.add_space(2.0);
            ui.add(
                egui::TextEdit::multiline(&mut harness.input)
                    .id(id)
                    .desired_rows(2)
                    .desired_width(f32::INFINITY)
                    .frame(false)
                    .font(FontId::proportional(15.5))
                    .text_color(TEXT)
                    .hint_text(
                        RichText::new("Ask anything, or type /goal for a checklist")
                            .color(TEXT_DIM)
                            .size(15.0),
                    ),
            );

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Enter to send · Shift+Enter for a new line")
                        .size(11.0)
                        .color(TEXT_DIM),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if !harness.input.trim().is_empty() {
                        ui.label(
                            RichText::new(format!(
                                "Draft ~ {} tok",
                                fmt_num(estimate_tokens(&harness.input))
                            ))
                            .size(11.0)
                            .color(TEXT_MUTED),
                        );
                    }
                });
            });

            if harness.input.trim_start().starts_with('/') {
                ui.add_space(6.0);
                slash_hints(ui);
            }

            ui.add_space(10.0);
            let (divider, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
            ui.painter().line_segment(
                [
                    Pos2::new(divider.left(), divider.center().y),
                    Pos2::new(divider.right(), divider.center().y),
                ],
                Stroke::new(1.0_f32, BORDER),
            );
            ui.add_space(10.0);

            ui.horizontal(|ui| {
                if attach_chip(ui)
                    .on_hover_text("Attach the active editor file")
                    .clicked()
                {
                    if harness.attachment.is_some() {
                        harness.attachment = None;
                    } else if editor.is_open() {
                        harness.attachment = editor.path.clone();
                    } else {
                        harness.last_error = Some("Open a file before attaching it.".to_owned());
                    }
                }

                ui.add_space(8.0);
                for mode in [Mode::Chat, Mode::Plan, Mode::Build] {
                    if mode_pill(ui, mode.label(), harness.mode.mode == mode).clicked() {
                        harness.mode.set_mode(mode);
                    }
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let enabled = !harness.input.trim().is_empty() || harness.attachment.is_some();
                    if primary_action(ui, live.streaming, enabled).clicked() {
                        if live.streaming {
                            stop_requested = true;
                        } else if enabled {
                            send_requested = true;
                        }
                    }
                    ui.add_space(2.0);
                    model_selector(ui, harness, action);
                    ui.add_space(6.0);
                    context_readout(ui, harness, live, false);
                    if live.streaming && ui.available_width() > 140.0 {
                        ui.add_space(6.0);
                        live_badge(ui, live, true);
                    }
                });
            });
        });

    if glow > 0.02 {
        ui.painter().rect_stroke(
            response.response.rect.expand(1.5),
            CornerRadius::same(24),
            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0xFA, 0xFA, 0xFB, (glow * 46.0) as u8)),
            StrokeKind::Outside,
        );
    }

    if stop_requested {
        action.stop = true;
        return;
    }

    if send_requested {
        if live.streaming {
            action.stop = true;
            return;
        }
        let mut payload = harness.input.trim().to_owned();
        if payload.is_empty() && harness.attachment.is_none() {
            return;
        }
        if let Some(path) = harness.attachment.take() {
            payload.push_str(&format!("\n\nActive file: {}", path.display()));
        }
        harness.input.clear();
        action.send = Some(payload);
        ui.memory_mut(|memory| memory.request_focus(id));
    }
}

/// Quick prompt chips shown while the composer is empty.
fn quick_prompts(ui: &mut egui::Ui, harness: &mut NodHarness) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        for (label, prompt) in [
            ("Explain this file", "Explain the open file line by line"),
            ("Plan a refactor", "Plan a safe refactor of the open file"),
            ("Find bugs", "Find the riskiest bugs in this project"),
            ("Summarize project", "Summarize this project architecture"),
        ] {
            let response = quick_chip(ui, label);
            if response.clicked() {
                harness.input = prompt.to_owned();
                ui.memory_mut(|memory| memory.request_focus(composer_id()));
            }
        }
    });
}

/// Rounded quick prompt chip with a soft hover lift.
fn quick_chip(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let font = FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), TEXT_MUTED);
    let size = Vec2::new(galley.size().x + 26.0, 30.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered();
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(palette::RADIUS_PILL),
        if hovered { TILE_HOVER } else { TILE },
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(palette::RADIUS_PILL),
        Stroke::new(1.0_f32, BORDER),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font,
        if hovered { TEXT } else { TEXT_MUTED },
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Footer chip that attaches the active editor file.
fn attach_chip(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(96.0, 34.0), Sense::click());
    let fill = if response.hovered() { TILE_HOVER } else { TILE };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(palette::RADIUS_PILL), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(palette::RADIUS_PILL),
        Stroke::new(1.0_f32, BORDER),
        StrokeKind::Inside,
    );
    let center = rect.center();
    let plus_center = Pos2::new(rect.left() + 20.0, center.y);
    ui.painter().line_segment(
        [
            Pos2::new(plus_center.x - 5.0, plus_center.y),
            Pos2::new(plus_center.x + 5.0, plus_center.y),
        ],
        Stroke::new(1.4_f32, TEXT_MUTED),
    );
    ui.painter().line_segment(
        [
            Pos2::new(plus_center.x, plus_center.y - 5.0),
            Pos2::new(plus_center.x, plus_center.y + 5.0),
        ],
        Stroke::new(1.4_f32, TEXT_MUTED),
    );
    ui.painter().text(
        Pos2::new(rect.left() + 34.0, center.y),
        Align2::LEFT_CENTER,
        "Attach",
        FontId::proportional(12.5),
        TEXT_MUTED,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Prominent white Send pill that becomes a Stop control while streaming.
fn primary_action(ui: &mut egui::Ui, busy: bool, enabled: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(96.0, 36.0), Sense::click());
    let active = busy || enabled;
    let fill = if !active {
        TILE
    } else if response.hovered() {
        CRISP_WHITE
    } else {
        Color32::from_rgb(0xE7, 0xE7, 0xEC)
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(palette::RADIUS_PILL), fill);
    if !active {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(palette::RADIUS_PILL),
            Stroke::new(1.0_f32, BORDER),
            StrokeKind::Inside,
        );
    }
    let ink = if active { INK } else { TEXT_DIM };
    let center = rect.center();
    if busy {
        let square = Rect::from_center_size(
            Pos2::new(center.x - 25.0, center.y),
            Vec2::splat(9.0),
        );
        ui.painter()
            .rect_filled(square, CornerRadius::same(2), ink);
        ui.painter().text(
            Pos2::new(center.x + 7.0, center.y),
            Align2::CENTER_CENTER,
            "Stop",
            FontId::proportional(13.0),
            ink,
        );
    } else {
        let arrow = Pos2::new(center.x - 25.0, center.y);
        let stroke = Stroke::new(1.5_f32, ink);
        ui.painter().line_segment(
            [Pos2::new(arrow.x, arrow.y + 5.0), Pos2::new(arrow.x, arrow.y - 4.0)],
            stroke,
        );
        ui.painter().line_segment(
            [Pos2::new(arrow.x - 3.6, arrow.y - 0.6), Pos2::new(arrow.x, arrow.y - 4.0)],
            stroke,
        );
        ui.painter().line_segment(
            [Pos2::new(arrow.x + 3.6, arrow.y - 0.6), Pos2::new(arrow.x, arrow.y - 4.0)],
            stroke,
        );
        ui.painter().text(
            Pos2::new(center.x + 8.0, center.y),
            Align2::CENTER_CENTER,
            "Send",
            FontId::proportional(13.0),
            ink,
        );
    }
    if active && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Compact local model dropdown inside the composer.
fn model_selector(ui: &mut egui::Ui, harness: &mut NodHarness, action: &mut HarnessAction) {
    let label = harness
        .selected_model()
        .map(|model| truncate(&model.name, 14))
        .unwrap_or_else(|| "Select model".to_owned());
    egui::Frame::new()
        .fill(TILE)
        .corner_radius(CornerRadius::same(palette::RADIUS_PILL))
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(12, 5))
        .show(ui, |ui| {
            let mut next_selection = harness.selected_model;
            ui.menu_button(
                RichText::new(label).color(TEXT_MUTED).size(12.5),
                |ui| {
                    ui.set_min_width(250.0);
                    for (index, model) in harness.models.iter().enumerate() {
                        let text = model_line(model);
                        if ui
                            .selectable_label(harness.selected_model == Some(index), text)
                            .clicked()
                        {
                            next_selection = Some(index);
                        }
                    }
                    if harness.models.is_empty() {
                        ui.colored_label(TEXT_MUTED, "No model discovered yet.");
                    }
                    if let Some(file) = harness.gguf.as_ref() {
                        ui.separator();
                        ui.colored_label(
                            palette::accent(),
                            format!("GGUF: {}", truncate(&file.meta.model_name, 32)),
                        );
                    }
                    ui.separator();
                    if ui.button("Refresh models").clicked() {
                        action.refresh_models = true;
                    }
                    if ui.button("Add GGUF model").clicked() {
                        action.load_gguf = true;
                    }
                },
            );
            harness.selected_model = next_selection;
        });
}

fn slash_hints(ui: &mut egui::Ui) {
    egui::Frame::new()
        .fill(TILE)
        .corner_radius(CornerRadius::same(palette::RADIUS_TILE))
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::same(12))
        .show(ui, |ui| {
            for (command, hint) in [
                ("/goal <objective>", "build an interactive checklist"),
                ("/chat", "clean conversational replies"),
                ("/plan", "read-only analysis and a step plan"),
                ("/build", "allow direct file edits"),
                ("/stop", "cancel the active goal"),
            ] {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(command)
                            .color(palette::accent())
                            .size(12.0)
                            .monospace(),
                    );
                    ui.label(RichText::new(hint).color(TEXT_DIM).size(12.0));
                });
            }
        });
}

/// Active `/goal` progress banner with fill animation and controls.
fn goal_banner(ui: &mut egui::Ui, harness: &mut NodHarness, action: &mut HarnessAction) {
    let Some(plan) = harness.mode.plan.as_ref() else {
        return;
    };
    let (done, total) = plan.progress();
    let fraction = plan.fraction();
    let objective = truncate(&plan.objective, 90);
    let running = plan
        .steps
        .iter()
        .any(|step| step.status == StepStatus::Running);
    let completed = plan.completed;

    egui::Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
        .stroke(Stroke::new(1.0_f32, palette::accent_alpha(90)))
        .inner_margin(egui::Margin::same(14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                status_badge(
                    ui,
                    if completed {
                        "complete"
                    } else if running {
                        "running"
                    } else {
                        "planned"
                    },
                    if completed {
                        palette::ok()
                    } else if running {
                        palette::warn()
                    } else {
                        palette::accent()
                    },
                );
                ui.label(
                    RichText::new("Goal active")
                        .color(palette::accent())
                        .strong()
                        .size(14.0),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} / {}",
                            fmt_num(done as u64),
                            fmt_num(total as u64)
                        ))
                        .color(TEXT_MUTED)
                        .size(12.5),
                    );
                });
            });
            ui.add_space(4.0);
            ui.label(RichText::new(objective).color(TEXT).size(14.0));
            ui.add_space(8.0);

            progress_bar(
                ui,
                harness.ui.goal_fill.value(),
                &format!(
                    "{}% - step {} of {}",
                    fmt_num((fraction * 100.0).round() as u64),
                    fmt_num((done + 1).min(total) as u64),
                    fmt_num(total as u64)
                ),
                palette::accent_deep(),
            );

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if pill_button(ui, "Run next step", false).clicked() {
                    action.run_step = true;
                }
                if pill_button(ui, "Cancel goal", false).clicked() {
                    action.cancel_goal = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let step = plan
                        .steps
                        .get(plan.active)
                        .map(|step| truncate(&step.title, 28))
                        .unwrap_or_else(|| "All steps done".to_owned());
                    ui.label(RichText::new(step).color(TEXT_MUTED).size(12.0));
                });
            });
        });
    ui.add_space(8.0);
}

// ---------------------------------------------------------------------------
// Models / Stats panels
// ---------------------------------------------------------------------------

/// Models tab: inline local model manager, sampling and GGUF metadata.
fn models_panel(ui: &mut egui::Ui, harness: &mut NodHarness, action: &mut HarnessAction) {
    egui::ScrollArea::vertical()
        .id_salt("nod_harness_models")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::Frame::new()
                .fill(CARD)
                .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
                .stroke(Stroke::new(1.0_f32, BORDER))
                .inner_margin(egui::Margin::same(16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new("Local models")
                                .color(palette::accent())
                                .strong()
                                .size(13.5),
                        );
                        if ui.button("Refresh models").clicked() {
                            action.refresh_models = true;
                        }
                        if ui.button("Add GGUF").clicked() {
                            action.load_gguf = true;
                        }
                        if harness.discovery.busy() {
                            ui.spinner();
                        }
                    });

                    ui.add_space(4.0);
                    let mut next_selection = harness.selected_model;
                    egui::ScrollArea::vertical()
                        .id_salt("nod_harness_models_list")
                        .max_height(150.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            for (index, model) in harness.models.iter().enumerate() {
                                let text = model_line(model);
                                if ui
                                    .selectable_label(
                                        harness.selected_model == Some(index),
                                        text,
                                    )
                                    .clicked()
                                {
                                    next_selection = Some(index);
                                }
                            }
                            if harness.models.is_empty() && !harness.discovery.busy() {
                                ui.colored_label(
                                    TEXT_MUTED,
                                    "No local backend discovered. Start a model server, then refresh.",
                                );
                            }
                        });
                    harness.selected_model = next_selection;

                    ui.separator();
                    if let Some(index) = harness.selected_model {
                        if let Some(model) = harness.models.get_mut(index) {
                            ui.horizontal(|ui| {
                                status_badge(ui, "local", palette::accent());
                                ui.label(
                                    RichText::new(&model.name)
                                        .color(TEXT)
                                        .strong()
                                        .size(13.5),
                                );
                            });
                            ui.label(
                                RichText::new(&model.endpoint)
                                    .color(TEXT_DIM)
                                    .size(12.0)
                                    .monospace(),
                            );
                            ui.add_space(4.0);
                            field_label(ui, "System prompt");
                            ui.add(
                                egui::TextEdit::multiline(&mut model.settings.system_prompt)
                                    .desired_rows(3)
                                    .desired_width(f32::INFINITY)
                                    .hint_text("Custom system prompt"),
                            );
                            ui.add(
                                egui::Slider::new(&mut model.settings.temperature, 0.0..=2.0)
                                    .text("Temperature"),
                            );
                            ui.horizontal_wrapped(|ui| {
                                ui.label("max_tokens");
                                ui.add(
                                    egui::DragValue::new(&mut model.settings.max_tokens)
                                        .speed(16.0),
                                );
                                ui.label("context");
                                ui.add(
                                    egui::DragValue::new(&mut model.settings.context_limit)
                                        .speed(256.0),
                                );
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label("Input / 1M");
                                ui.add(
                                    egui::DragValue::new(
                                        &mut model.settings.input_price_per_million,
                                    )
                                    .speed(0.01),
                                );
                                ui.label("Cached / 1M");
                                ui.add(
                                    egui::DragValue::new(
                                        &mut model.settings.cached_price_per_million,
                                    )
                                    .speed(0.01),
                                );
                                ui.label("Output / 1M");
                                ui.add(
                                    egui::DragValue::new(
                                        &mut model.settings.output_price_per_million,
                                    )
                                    .speed(0.01),
                                );
                            });
                        }
                    } else {
                        ui.colored_label(
                            TEXT_MUTED,
                            "Select a model to tune its sampling and virtual pricing.",
                        );
                    }
                });

            ui.add_space(8.0);
            egui::Frame::new()
                .fill(CARD)
                .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
                .stroke(Stroke::new(1.0_f32, BORDER))
                .inner_margin(egui::Margin::same(16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("GGUF metadata")
                            .color(palette::accent())
                            .strong()
                            .size(13.0),
                    );
                    if let Some(file) = harness.gguf.as_ref() {
                        for (label, value) in file.meta.rows() {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(label)
                                        .color(TEXT_MUTED)
                                        .size(12.0),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(value)
                                            .color(TEXT)
                                            .size(12.0)
                                            .monospace(),
                                    );
                                });
                            });
                        }
                        ui.label(
                            RichText::new(file.path.display().to_string())
                                .color(TEXT_DIM)
                                .size(11.5)
                                .monospace(),
                        );
                    } else {
                        egui::Frame::new()
                            .fill(CANVAS)
                            .corner_radius(CornerRadius::same(palette::RADIUS_TILE))
                            .stroke(Stroke::new(1.0_f32, BORDER))
                            .inner_margin(egui::Margin::same(12))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new("Drop a .gguf file here")
                                        .color(TEXT)
                                        .strong()
                                        .size(13.5),
                                );
                                ui.label(
                                    RichText::new(
                                        "NodHarness reads the metadata block and launches a local model server on port 8095.",
                                    )
                                    .color(TEXT_MUTED)
                                    .size(12.0),
                                );
                            });
                    }
                });
        });
}

/// Stats tab: cached NodCode-style usage aggregates.
fn stats_panel(ui: &mut egui::Ui, harness: &mut NodHarness, active: &mut bool) {
    egui::ScrollArea::vertical()
        .id_salt("nod_harness_stats")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::Frame::new()
                .fill(CARD)
                .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
                .stroke(Stroke::new(1.0_f32, BORDER))
                .inner_margin(egui::Margin::same(16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("NodCode usage")
                            .color(palette::accent())
                            .strong()
                            .size(15.5),
                    );
                    ui.add_space(4.0);
                    harness.stats.show(ui);
                });
            ui.add_space(8.0);
            egui::Frame::new()
                .fill(CARD)
                .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
                .stroke(Stroke::new(1.0_f32, BORDER))
                .inner_margin(egui::Margin::same(16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(
                        RichText::new("Session")
                            .color(palette::accent())
                            .strong()
                            .size(13.0),
                    );
                    ui.horizontal_wrapped(|ui| {
                        metric_badge(
                            ui,
                            &format!(
                                "{} / {} tokens",
                                fmt_num(harness.live_context),
                                fmt_num(harness.context_limit())
                            ),
                            TEXT,
                        );
                        metric_badge(
                            ui,
                            &fmt_rate(harness.live_tokens_per_second),
                            palette::ok(),
                        );
                        metric_badge(
                            ui,
                            &format!("{} tok", fmt_num(harness.session_tokens)),
                            TEXT_MUTED,
                        );
                        metric_badge(ui, &fmt_cost(harness.session_cost), palette::accent());
                    });
                });
            ui.add_space(8.0);
            if !harness.traces.is_empty() {
                ui.label(
                    RichText::new(format!(
                        "Tool calls ({})",
                        fmt_num(harness.traces.len() as u64)
                    ))
                    .color(TEXT_MUTED)
                    .size(12.5),
                );
                let traces = &harness.traces;
                let states = &mut harness.ui.accordions;
                for (index, trace) in traces.iter().enumerate() {
                    tool_card(ui, states, usize::MAX, index, trace, None, active);
                }
            }
        });
}

// ---------------------------------------------------------------------------
// Small shared widgets
// ---------------------------------------------------------------------------

fn turn_model(item: &FeedItem, fallback_model: &str) -> String {
    if !item.model.trim().is_empty() {
        item.model.clone()
    } else {
        fallback_model.to_owned()
    }
}

/// Neutral model line for pickers: model name plus weight, never a vendor name.
fn model_line(model: &super::backend_discovery::ModelConfig) -> String {
    if model.size_bytes == 0 {
        model.name.clone()
    } else {
        format!("{} · {}", model.name, fmt_bytes(model.size_bytes))
    }
}

fn assistant_avatar(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(9), palette::accent_deep());
    icons::paint(
        ui.painter(),
        rect.center(),
        18.0,
        Color32::WHITE,
        Icon::Harness,
    );
}

fn status_icon(ui: &mut egui::Ui, ok: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
    let color = if ok { palette::ok() } else { palette::danger() };
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(5),
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 30),
    );
    icons::paint(
        ui.painter(),
        rect.center(),
        11.0,
        color,
        if ok { Icon::Check } else { Icon::Close },
    );
}

fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.label(
        RichText::new(text)
            .color(TEXT_DIM)
            .size(11.5)
            .strong(),
    );
}

/// Copy action icon built from two overlapping rounded rectangles.
fn copy_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), TILE_HOVER);
    }
    let color = if response.hovered() {
        TEXT
    } else {
        TEXT_DIM
    };
    let stroke = Stroke::new(1.3_f32, color);
    let back = Rect::from_center_size(
        rect.center() + Vec2::new(-2.0, -2.0),
        Vec2::new(9.5, 11.5),
    );
    let front = Rect::from_center_size(
        rect.center() + Vec2::new(2.0, 2.0),
        Vec2::new(9.5, 11.5),
    );
    ui.painter().rect_stroke(
        back,
        CornerRadius::same(1),
        stroke,
        StrokeKind::Inside,
    );
    ui.painter().rect_stroke(
        front,
        CornerRadius::same(1),
        stroke,
        StrokeKind::Inside,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Regenerate action icon: a circular arrow drawn with vector segments.
fn regenerate_button(ui: &mut egui::Ui) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), TILE_HOVER);
    }
    let color = if response.hovered() {
        TEXT
    } else {
        TEXT_DIM
    };
    let stroke = Stroke::new(1.3_f32, color);
    let center = rect.center();
    let radius = 6.0;
    let mut points = Vec::with_capacity(14);
    let start = -2.2_f32;
    let end = 1.1_f32;
    let steps = 12;
    for step in 0..=steps {
        let t = start + (end - start) * (step as f32 / steps as f32);
        points.push(Pos2::new(
            center.x + radius * t.cos(),
            center.y + radius * t.sin(),
        ));
    }
    let tip = *points.last().unwrap_or(&center);
    points.pop();
    let mut line = points;
    line.push(tip);
    ui.painter().add(Shape::line(line, stroke));
    ui.painter().add(Shape::convex_polygon(
        vec![
            tip,
            Pos2::new(tip.x - 3.6, tip.y - 0.8),
            Pos2::new(tip.x - 0.6, tip.y + 3.4),
        ],
        color,
        Stroke::NONE,
    ));
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Small status chip used by goal, tool and system cards.
fn status_badge(ui: &mut egui::Ui, label: &str, color: Color32) {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(
            color.r(),
            color.g(),
            color.b(),
            34,
        ))
        .corner_radius(CornerRadius::same(5))
        .stroke(Stroke::new(
            1.0_f32,
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 110),
        ))
        .inner_margin(egui::Margin::symmetric(7, 3))
        .show(ui, |ui| {
            ui.label(RichText::new(label).color(color).size(11.0).strong());
        });
}

/// Compact mode pill of the composer.
fn mode_pill(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let font = FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), TEXT_MUTED);
    let size = Vec2::new(galley.size().x + 30.0, 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered();
    let fill = if active {
        palette::accent_deep()
    } else if hovered {
        TILE_HOVER
    } else {
        TILE
    };
    let stroke = if active {
        palette::accent()
    } else {
        BORDER
    };
    let text = if active {
        Color32::WHITE
    } else if hovered {
        TEXT
    } else {
        TEXT_MUTED
    };
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(palette::RADIUS_PILL),
        fill,
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(palette::RADIUS_PILL),
        Stroke::new(1.0_f32, stroke),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font,
        text,
    );
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Compact pill button used by the goal banner.
fn pill_button(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    mode_pill(ui, label, active)
}

/// Metric badge under an assistant turn.
fn metric_badge(ui: &mut egui::Ui, text: &str, color: Color32) {
    egui::Frame::new()
        .fill(TILE)
        .corner_radius(CornerRadius::same(palette::RADIUS_PILL))
        .stroke(Stroke::new(1.0_f32, BORDER))
        .inner_margin(egui::Margin::symmetric(12, 4))
        .show(ui, |ui| {
            ui.label(RichText::new(text).color(color).size(12.5));
        });
}

/// Thin animated goal progress bar.
fn progress_bar(ui: &mut egui::Ui, fill: f32, label: &str, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(10), CANVAS);
    let fill_rect = Rect::from_min_size(
        rect.min,
        Vec2::new(rect.width() * fill.clamp(0.0, 1.0), rect.height()),
    );
    ui.painter().rect_filled(fill_rect, CornerRadius::same(10), color);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(11.5),
        Color32::WHITE,
    );
}

/// Extracts a target file path from tool-call JSON or key/value arguments.
fn extract_target(arguments: &str) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(arguments) {
        for key in ["path", "file", "target", "filename", "file_path"] {
            if let Some(path) = value.get(key).and_then(serde_json::Value::as_str) {
                return path.to_owned();
            }
        }
    }
    for line in arguments.lines() {
        let trimmed = line.trim().trim_matches(|c| c == '"' || c == '\'' || c == ',');
        for key in ["path:", "file:", "target:"] {
            if let Some(rest) = trimmed.strip_prefix(key) {
                return rest.trim().trim_matches('"').to_owned();
            }
        }
    }
    "no target".to_owned()
}

/// Compact diff summary from a tool result.
fn diff_summary(result: &str, ok: bool) -> String {
    let added = result
        .lines()
        .filter(|line| line.starts_with('+') && !line.starts_with("+++"))
        .count() as u64;
    let removed = result
        .lines()
        .filter(|line| line.starts_with('-') && !line.starts_with("---"))
        .count() as u64;
    if added > 0 || removed > 0 {
        format!("+{} / -{} lines", fmt_num(added), fmt_num(removed))
    } else if ok {
        "no changes".to_owned()
    } else {
        "failed".to_owned()
    }
}

/// Formats a virtual session cost with `fmt_num`-grouped dollars and four
/// fractional digits, for example `$1.2345`.
fn fmt_cost(cost: f64) -> String {
    let ten_thousandths = (cost.max(0.0) * 10_000.0).round() as u64;
    format!(
        "${}.{:04}",
        fmt_num(ten_thousandths / 10_000),
        ten_thousandths % 10_000
    )
}

/// Formats a decoding rate with grouped whole digits and one decimal.
fn fmt_rate(rate: f64) -> String {
    let rate = rate.max(0.0);
    let whole = rate.floor() as u64;
    let tenth = (((rate - whole as f64) * 10.0).round() as u64).min(9);
    format!("{}.{} tok/s", fmt_num(whole), tenth)
}

/// Formats a 0..1 fraction as a grouped percentage with one decimal, e.g. `11.2%`.
fn fmt_percent(fraction: f32) -> String {
    let fraction = if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let scaled = fraction as f64 * 100.0;
    let whole = scaled.floor() as u64;
    let tenth = (((scaled - whole as f64) * 10.0).round() as u64).min(9);
    format!("{}.{}%", fmt_num(whole), tenth)
}

/// Approximate token count of a draft prompt sent from the composer.
fn estimate_tokens(text: &str) -> u64 {
    let chars = text.chars().count() as u64;
    chars.div_ceil(4)
}

/// Token weight of the committed transcript, excluding the live stream.
fn committed_tokens(harness: &NodHarness) -> u64 {
    harness
        .messages
        .iter()
        .map(|message| (message.content.chars().count() as u64).div_ceil(4))
        .sum()
}

/// One frame of live streaming telemetry shared by the header and composer.
#[derive(Clone, Copy, Default)]
struct LiveTelemetry {
    /// Tokens produced by the live assistive turn.
    tokens: u64,
    /// Tokens occupying the context window right now.
    context: u64,
    /// Smoothed decoding rate in tokens per second.
    rate: f32,
    /// True while a local completion is in flight.
    streaming: bool,
    /// 0..1 pulse phase driving the live badge glow.
    pulse: f32,
}

/// Persistent smoothing state for the live decoding rate.
#[derive(Clone, Copy, Default)]
struct LiveState {
    initialized: bool,
    was_streaming: bool,
    last_time: f64,
    stream_start: f64,
    stream_tokens: u64,
    rate: f32,
}

/// Estimates the tokens produced by the newest assistant turn so far.
fn estimate_live_tokens(harness: &NodHarness) -> u64 {
    let Some(item) = harness
        .feed
        .iter()
        .rev()
        .find(|item| item.role == FeedRole::Assistant)
    else {
        return 0;
    };
    let text = (item.text.chars().count() as u64).div_ceil(4);
    let think = item
        .think
        .as_ref()
        .map(|block| (block.text.chars().count() as u64).div_ceil(4))
        .unwrap_or(0);
    let estimate = text.saturating_add(think);
    if harness.is_busy() {
        estimate
    } else {
        item.output_tokens.max(estimate)
    }
}

/// Measures a smooth live decoding rate from the streamed token count.
fn live_telemetry(ui: &egui::Ui, harness: &NodHarness) -> LiveTelemetry {
    let streaming = harness.is_busy();
    let tokens = estimate_live_tokens(harness);
    let committed = committed_tokens(harness);
    let context = if streaming {
        committed.saturating_add(tokens)
    } else {
        committed.max(harness.live_context)
    };
    let now = ui.input(|input| input.time);
    let dt = animations::dt(ui.ctx());
    let id = Id::new("nod_harness_live_telemetry");

    let telemetry = ui.data_mut(|data| {
        let state = data.get_temp_mut_or_default::<LiveState>(id);
        if !state.initialized || now + 0.001 < state.last_time {
            *state = LiveState {
                initialized: true,
                was_streaming: streaming,
                last_time: now,
                stream_start: now,
                stream_tokens: tokens,
                rate: 0.0,
            };
        }

        if streaming && !state.was_streaming {
            state.stream_start = now;
            state.stream_tokens = tokens;
            state.rate = 0.0;
        }

        if streaming {
            // Cumulative streaming average: smooth, immune to chunk batching.
            let elapsed = ((now - state.stream_start) as f32).max(0.001);
            let produced = tokens.saturating_sub(state.stream_tokens) as f32;
            let target = (produced / elapsed).clamp(0.0, 400.0);
            state.rate = animations::smooth_lerp(state.rate, target, 6.0, dt);
        } else {
            state.rate = animations::smooth_lerp(
                state.rate,
                harness.live_tokens_per_second as f32,
                8.0,
                dt,
            );
            state.stream_start = now;
            state.stream_tokens = tokens;
        }
        state.was_streaming = streaming;
        state.last_time = now;

        LiveTelemetry {
            tokens,
            context,
            rate: state.rate.max(0.0),
            streaming,
            pulse: (now as f32 * 5.4).sin() * 0.5 + 0.5,
        }
    });

    if streaming {
        ui.ctx().request_repaint();
    }
    telemetry
}

/// Small round close control used by chips and attachments.
fn close_icon(ui: &mut egui::Ui, hover: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), TILE_HOVER);
    }
    icons::paint(
        ui.painter(),
        rect.center(),
        9.0,
        if response.hovered() { TEXT } else { TEXT_DIM },
        Icon::Close,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.on_hover_text(hover)
}

/// Character-safe truncation with an ellipsis.
fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut clipped: String = text.chars().take(max_chars.saturating_sub(3)).collect();
    clipped.push_str("...");
    clipped
}
