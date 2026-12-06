// NodBar expanded agent chat, prompt composer and model profile settings.
//
// The card shows the live agent task steps, collapsible Thinking blocks and
// Tool Call file-edit cards, and keeps the rounded prompt composer anchored to
// the bottom edge. Actions are collected while drawing and applied afterwards so
// the UI never mutates shared harness state mid-frame.
use std::collections::HashMap;

use egui::{
    Align, Color32, CornerRadius, FontId, Id, Layout, Rect, RichText, Sense, Stroke, StrokeKind,
    Vec2,
};

use crate::modules::animations::{self, Transition};
use crate::modules::code_editor::CodeEditor;
use crate::modules::fmt_num::fmt_num;
use crate::modules::nod_harness::harness_db::ToolTrace;
use crate::modules::nod_harness::markdown::{self, MarkdownActions};
use crate::modules::nod_harness::modes::{Mode, StepStatus};
use crate::modules::nod_harness::{Accordion, FeedItem, FeedRole, NodHarness, ThinkBlock};
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::palette;

/// Composer text and animated glow state owned by NodBar.
pub struct BarChat {
    input: String,
    focus_glow: Transition,
    send_glow: Transition,
    attach_glow: Transition,
    step_glow: Transition,
    /// Animated vertical offset of the feed scroll area.
    feed_scroll: f32,
    /// True while the feed follows the newest streamed message.
    feed_follow: bool,
}

impl Default for BarChat {
    fn default() -> Self {
        Self {
            input: String::new(),
            focus_glow: Transition::new(0.0, 16.0),
            send_glow: Transition::new(0.0, 18.0),
            attach_glow: Transition::new(0.0, 18.0),
            step_glow: Transition::new(0.0, 18.0),
            feed_scroll: 0.0,
            feed_follow: true,
        }
    }
}

/// Composer widget id, also used for the Enter-to-send focus check.
fn composer_id() -> Id {
    Id::new("nod_bar_composer")
}

/// Actions requested while drawing the Chat tab.
#[derive(Default)]
struct ChatAction {
    send: Option<String>,
    attach: bool,
    detach: bool,
    run_step: bool,
    cancel_goal: bool,
    mode: Option<Mode>,
    apply_code: Option<String>,
}

/// Draws the expanded Chat tab. Returns true while motion is active.
pub fn show(
    ui: &mut egui::Ui,
    harness: &mut NodHarness,
    editor: &mut CodeEditor,
    chat: &mut BarChat,
) -> bool {
    let dt = animations::dt(ui.ctx());
    let focused = ui.memory(|memory| memory.has_focus(composer_id()));
    chat.focus_glow.set(if focused { 1.0 } else { 0.0 });
    chat.send_glow
        .set(if chat.input.trim().is_empty() { 0.0 } else { 1.0 });
    chat.attach_glow
        .set(if harness.attachment.is_some() { 1.0 } else { 0.0 });
    chat.step_glow.set(
        harness
            .mode
            .plan
            .as_ref()
            .map(|plan| plan.fraction())
            .unwrap_or(0.0),
    );

    let mut active = chat.focus_glow.update(dt);
    active |= chat.send_glow.update(dt);
    active |= chat.attach_glow.update(dt);
    active |= chat.step_glow.update(dt);

    let mut action = ChatAction::default();
    ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
        composer(ui, harness, chat, &mut action);
        ui.add_space(5.0);
        footer(ui, harness);
        if harness.mode.plan.is_some() {
            ui.add_space(6.0);
            goal_card(ui, harness, chat, &mut action);
        }
        ui.add_space(6.0);
        let feed_height = ui.available_height().max(58.0);
        feed(ui, harness, feed_height, chat, &mut action);
    });

    if apply(harness, editor, chat, action) {
        ui.ctx().request_repaint();
    }
    active
}

/// Applies requested actions after the draw pass.
fn apply(
    harness: &mut NodHarness,
    editor: &mut CodeEditor,
    chat: &mut BarChat,
    action: ChatAction,
) -> bool {
    let mut changed = false;
    if let Some(mode) = action.mode {
        harness.mode.set_mode(mode);
        changed = true;
    }
    if action.attach {
        if editor.is_open() {
            harness.attachment = editor.path.clone();
        } else {
            harness.last_error = Some("Open a file before attaching it.".to_owned());
        }
        changed = true;
    }
    if action.detach {
        harness.attachment = None;
        changed = true;
    }
    if action.run_step {
        harness.run_next_step();
        changed = true;
    }
    if action.cancel_goal {
        harness.cancel_goal();
        changed = true;
    }
    if let Some(code) = action.apply_code {
        harness.apply_code_to_editor(&code, editor);
        changed = true;
    }
    if let Some(text) = action.send {
        chat.input.clear();
        chat.feed_follow = true;
        harness.submit(&text);
        changed = true;
    }
    changed
}

/// Rounded prompt composer anchored to the card bottom.
fn composer(
    ui: &mut egui::Ui,
    harness: &mut NodHarness,
    chat: &mut BarChat,
    action: &mut ChatAction,
) {
    let id = composer_id();
    let focused = ui.memory(|memory| memory.has_focus(id));
    let glow = chat.focus_glow.value().clamp(0.0, 1.0);
    let stroke = if focused {
        palette::accent_alpha((110.0 + 100.0 * glow) as u8)
    } else if !chat.input.is_empty() {
        palette::accent_alpha(80)
    } else {
        palette::border()
    };

    if focused
        && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter))
        && !chat.input.trim().is_empty()
    {
        action.send = Some(chat.input.trim().to_owned());
    }

    let frame = egui::Frame::new()
        .fill(palette::tile())
        .corner_radius(CornerRadius::same(16))
        .stroke(Stroke::new(1.0_f32, stroke))
        .inner_margin(egui::Margin::same(9));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());

        if let Some(path) = harness.attachment.clone() {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            let chip_label = format!("file: {}", truncate(&name, 30));
            let chip_width = ui
                .painter()
                .layout_no_wrap(
                    chip_label.clone(),
                    FontId::proportional(9.0),
                    palette::accent(),
                )
                .size()
                .x
                + 14.0;
            ui.horizontal(|ui| {
                let (chip, _) =
                    ui.allocate_exact_size(Vec2::new(chip_width, 18.0), Sense::hover());
                ui.painter().rect_filled(
                    chip,
                    CornerRadius::same(255),
                    palette::card(),
                );
                ui.painter().rect_stroke(
                    chip,
                    CornerRadius::same(255),
                    Stroke::new(1.0_f32, palette::accent_alpha(90)),
                    StrokeKind::Inside,
                );
                ui.painter().text(
                    chip.center(),
                    egui::Align2::CENTER_CENTER,
                    chip_label,
                    FontId::proportional(9.0),
                    palette::accent(),
                );
                if mini_button(ui, "x").clicked() {
                    action.detach = true;
                }
            });
            ui.add_space(2.0);
        }

        ui.add(
            egui::TextEdit::multiline(&mut chat.input)
                .id(id)
                .desired_rows(2)
                .desired_width(f32::INFINITY)
                .frame(false)
                .hint_text(
                    RichText::new("Ask NodCode AI or /goal ...")
                        .color(palette::text_dim()),
                ),
        );

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if pill_button(ui, "Attach File", harness.attachment.is_some(), chat.attach_glow.value())
                .clicked()
            {
                if harness.attachment.is_some() {
                    action.detach = true;
                } else {
                    action.attach = true;
                }
            }
            ui.add_space(3.0);
            for mode in [Mode::Chat, Mode::Plan, Mode::Build] {
                let active = harness.mode.mode == mode;
                if pill_button(ui, mode.label(), active, if active { 1.0 } else { 0.0 }).clicked() {
                    action.mode = Some(mode);
                }
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let enabled = !chat.input.trim().is_empty();
                if send_button(ui, enabled, chat.send_glow.value()).clicked() && enabled {
                    action.send = Some(chat.input.trim().to_owned());
                }
                let limit = harness.context_limit().max(1);
                let percent = ((harness.live_context as f32 / limit as f32) * 100.0)
                    .clamp(0.0, 100.0);
                ui.label(
                    RichText::new(format!("ctx {} %", fmt_num(percent.round() as u64)))
                        .size(8.5)
                        .color(palette::text_dim()),
                );
            });
        });
    });
}

/// Live goal checklist card with progress and step execution.
fn goal_card(
    ui: &mut egui::Ui,
    harness: &NodHarness,
    chat: &BarChat,
    action: &mut ChatAction,
) {
    let Some(plan) = harness.mode.plan.as_ref() else {
        return;
    };
    egui::Frame::new()
        .fill(Color32::from_rgb(0x13, 0x12, 0x1C))
        .corner_radius(CornerRadius::same(12))
        .stroke(Stroke::new(1.0_f32, palette::accent_alpha(80)))
        .inner_margin(egui::Margin::symmetric(9, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Goal")
                        .size(8.5)
                        .strong()
                        .color(palette::accent()),
                );
                ui.label(
                    RichText::new(truncate(&plan.objective, 62))
                        .size(9.0)
                        .color(palette::text_muted()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (done, total) = plan.progress();
                    ui.label(
                        RichText::new(format!(
                            "{} / {}",
                            fmt_num(done as u64),
                            fmt_num(total as u64)
                        ))
                        .size(8.5)
                        .color(palette::text_dim()),
                    );
                });
            });
            ui.add_space(4.0);
            let (track, _) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), 4.0),
                Sense::hover(),
            );
            ui.painter()
                .rect_filled(track, CornerRadius::same(2), palette::tile());
            let filled = Rect::from_min_size(
                track.min,
                Vec2::new(
                    track.width() * chat.step_glow.value().clamp(0.0, 1.0),
                    track.height(),
                ),
            );
            ui.painter()
                .rect_filled(filled, CornerRadius::same(2), palette::accent());
            ui.add_space(5.0);

            for step in plan.steps.iter().take(4) {
                ui.horizontal(|ui| {
                    let (mark, _) =
                        ui.allocate_exact_size(Vec2::splat(11.0), Sense::hover());
                    let color = match step.status {
                        StepStatus::Done => palette::ok(),
                        StepStatus::Running => palette::accent(),
                        StepStatus::Failed => palette::danger(),
                        StepStatus::Pending => palette::text_dim(),
                    };
                    match step.status {
                        StepStatus::Done => icons::paint(
                            ui.painter(),
                            mark.center(),
                            10.0,
                            color,
                            Icon::Check,
                        ),
                        StepStatus::Running => icons::paint(
                            ui.painter(),
                            mark.center(),
                            9.0,
                            color,
                            Icon::Play,
                        ),
                        _ => {
                            ui.painter().circle_filled(mark.center(), 2.6, color);
                        }
                    }
                    ui.label(
                        RichText::new(truncate(&step.title, 48))
                            .size(9.0)
                            .color(if step.status == StepStatus::Done {
                                palette::text_muted()
                            } else {
                                palette::text()
                            }),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(step.status.label())
                                .size(8.0)
                                .color(color),
                        );
                    });
                });
            }

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if pill_button(ui, "Run next step", false, 0.0).clicked() {
                    action.run_step = true;
                }
                if pill_button(ui, "Stop", false, 0.0).clicked() {
                    action.cancel_goal = true;
                }
            });
        });
}

/// Scrollable live agent feed with a smooth tail follow.
fn feed(
    ui: &mut egui::Ui,
    harness: &mut NodHarness,
    height: f32,
    chat: &mut BarChat,
    action: &mut ChatAction,
) {
    if harness.feed.is_empty() {
        welcome(ui, height);
        return;
    }
    let mut area = egui::ScrollArea::vertical()
        .id_salt("nod_bar_chat_feed")
        .auto_shrink([false, false])
        .max_height(height);
    if chat.feed_follow {
        area = area.vertical_scroll_offset(chat.feed_scroll);
    }
    let output = area.show(ui, |ui| {
        ui.set_width(ui.available_width());
        // The card uses a bottom-up layout, so the feed must opt back into
        // strict top-down order to keep User first and Assistant below.
        ui.with_layout(Layout::top_down(Align::Min), |ui| {
            for index in 0..harness.feed.len() {
                let item = &harness.feed[index];
                let states = &mut harness.ui.accordions;
                feed_item(ui, index, item, states, action);
                ui.add_space(6.0);
            }
        });
    });

    let max_offset = (output.content_size.y - output.inner_rect.height()).max(0.0);
    let actual = output.state.offset.y;
    if chat.feed_follow {
        if actual + 2.0 < chat.feed_scroll.min(max_offset) {
            chat.feed_follow = false;
            chat.feed_scroll = actual;
        } else {
            let dt = animations::dt(ui.ctx());
            chat.feed_scroll = animations::smooth_lerp(chat.feed_scroll, max_offset, 16.0, dt);
            if (chat.feed_scroll - max_offset).abs() > 0.5 {
                ui.ctx().request_repaint();
            }
        }
    } else if actual + 2.0 >= max_offset {
        chat.feed_follow = true;
        chat.feed_scroll = max_offset;
    }
}

fn feed_item(
    ui: &mut egui::Ui,
    index: usize,
    item: &FeedItem,
    states: &mut HashMap<Id, Accordion>,
    action: &mut ChatAction,
) {
    let color = match item.role {
        FeedRole::User => palette::text_muted(),
        FeedRole::Assistant => palette::accent(),
        FeedRole::System => palette::warn(),
    };
    ui.horizontal(|ui| {
        let (mark, _) = ui.allocate_exact_size(Vec2::new(6.0, 6.0), Sense::hover());
        ui.painter().circle_filled(mark.center(), 2.4, color);
        ui.label(
            RichText::new(item.role.label())
                .size(8.5)
                .strong()
                .color(color),
        );
    });

    if let Some(think) = item.think.as_ref() {
        think_block(ui, states, index, think);
        ui.add_space(3.0);
    }
    if !item.text.trim().is_empty() {
        if item.role == FeedRole::Assistant {
            let mut markdown_actions = MarkdownActions::default();
            markdown::render(ui, item.text.trim(), &mut markdown_actions);
            if let Some(code) = markdown_actions.apply_code {
                action.apply_code = Some(code);
            }
        } else {
            ui.add(
                egui::Label::new(
                    RichText::new(item.text.trim())
                        .size(10.0)
                        .color(palette::text()),
                )
                .wrap(),
            );
        }
    }
    for trace in &item.tools {
        ui.add_space(3.0);
        tool_card(ui, trace);
    }
}

/// Collapsible Thinking block with an animated reveal.
fn think_block(
    ui: &mut egui::Ui,
    states: &mut HashMap<Id, Accordion>,
    index: usize,
    think: &ThinkBlock,
) {
    let dt = animations::dt(ui.ctx());
    let id = Id::new(("nod_bar_think", index));
    let state = states
        .entry(id)
        .or_insert_with(|| Accordion::new(false));
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 22.0), Sense::click());
    if response.clicked() {
        state.open = !state.open;
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), palette::tile_hover());
    }
    state.progress.set(if state.open { 1.0 } else { 0.0 });
    animations::repaint_while(ui.ctx(), state.progress.update(dt));

    icons::paint(
        ui.painter(),
        egui::pos2(rect.left() + 9.0, rect.center().y),
        10.0,
        palette::text_muted(),
        if state.open {
            Icon::ChevronDown
        } else {
            Icon::ChevronRight
        },
    );
    ui.painter().text(
        egui::pos2(rect.left() + 19.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        format!("Thinking  -  {} tokens", fmt_num(think.tokens)),
        FontId::proportional(9.0),
        palette::text_muted(),
    );
    ui.painter().text(
        egui::pos2(rect.right() - 6.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        format!("{} s", fmt_num(think.seconds().round() as u64)),
        FontId::proportional(8.0),
        palette::text_dim(),
    );

    let progress = state.progress.value().clamp(0.0, 1.0);
    if progress > 0.01 {
        let alpha = (progress * 255.0) as u8;
        egui::Frame::new()
            .fill(Color32::from_rgba_unmultiplied(0x16, 0x15, 0x1F, alpha))
            .corner_radius(CornerRadius::same(10))
            .stroke(Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(0x2A, 0x27, 0x3D, alpha),
            ))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(
                    egui::Label::new(
                        RichText::new(&think.text)
                            .color(palette::text_muted())
                            .size(9.0)
                            .monospace(),
                    )
                    .wrap(),
                );
            });
    }
}

/// Tool Call card for a file edit or read.
fn tool_card(ui: &mut egui::Ui, trace: &ToolTrace) {
    let target = tool_target(&trace.arguments);
    let summary = diff_summary(&trace.result, trace.ok);
    let color = if trace.ok {
        palette::ok()
    } else {
        palette::danger()
    };
    egui::Frame::new()
        .fill(Color32::from_rgb(0x10, 0x0F, 0x17))
        .corner_radius(CornerRadius::same(10))
        .stroke(Stroke::new(1.0_f32, with_alpha(color, 80)))
        .inner_margin(egui::Margin::symmetric(8, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (mark, _) = ui.allocate_exact_size(Vec2::new(7.0, 7.0), Sense::hover());
                ui.painter().circle_filled(mark.center(), 2.8, color);
                ui.label(
                    RichText::new("Tool Call")
                        .size(8.0)
                        .strong()
                        .color(color),
                );
                ui.label(
                    RichText::new(&trace.name)
                        .size(9.0)
                        .monospace()
                        .color(palette::text()),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new(&summary).size(8.0).color(color));
                });
            });
            if !target.is_empty() {
                ui.add_space(2.0);
                ui.label(
                    RichText::new(target)
                        .size(8.5)
                        .monospace()
                        .color(palette::text_muted()),
                );
            }
            if !trace.result.is_empty() {
                ui.add_space(2.0);
                ui.add(
                    egui::Label::new(
                        RichText::new(truncate(&trace.result, 220))
                            .size(8.5)
                            .monospace()
                            .color(palette::text_dim()),
                    )
                    .wrap(),
                );
            }
        });
}

/// Compact telemetry strip under the feed.
fn footer(ui: &mut egui::Ui, harness: &NodHarness) {
    ui.horizontal(|ui| {
        let limit = harness.context_limit().max(1);
        let model = harness
            .selected_model()
            .map(|model| truncate(&model.name, 26))
            .unwrap_or_else(|| "No model".to_owned());
        ui.label(
            RichText::new(model)
                .size(8.5)
                .color(palette::text_dim()),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!(
                    "ctx {} / {}",
                    fmt_num(harness.live_context),
                    fmt_num(limit)
                ))
                .size(8.5)
                .color(palette::text_dim()),
            );
            ui.label(
                RichText::new(format!(
                    "{} tok/s",
                    fmt_num(harness.live_tokens_per_second.max(0.0).round() as u64)
                ))
                .size(8.5)
                .color(palette::accent()),
            );
        });
    });
}

fn welcome(ui: &mut egui::Ui, height: f32) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), height.max(60.0)),
        Sense::hover(),
    );
    let painter = ui.painter();
    painter.text(
        rect.center() - Vec2::new(0.0, 10.0),
        egui::Align2::CENTER_CENTER,
        "NodBar agent",
        FontId::proportional(13.0),
        palette::text(),
    );
    painter.text(
        rect.center() + Vec2::new(0.0, 10.0),
        egui::Align2::CENTER_CENTER,
        "Ask about the project or type /goal <objective>",
        FontId::proportional(9.5),
        palette::text_dim(),
    );
}

/// Model profile controls rendered by the Settings tab.
pub fn settings(ui: &mut egui::Ui, harness: &mut NodHarness) {
    egui::ScrollArea::vertical()
        .id_salt("nod_bar_settings_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Model profile")
                    .size(10.5)
                    .strong()
                    .color(palette::text()),
            );
            ui.add_space(2.0);
            let Some(index) = harness.selected_model else {
                ui.label(
                    RichText::new("Select a local model in the Models tab first.")
                        .size(9.5)
                        .color(palette::text_dim()),
                );
                return;
            };
            let (name, subtitle) = match harness.models.get(index) {
                Some(model) => (model.name.clone(), model.subtitle()),
                None => return,
            };
            ui.label(RichText::new(name).size(9.5).color(palette::accent()));
            ui.label(RichText::new(subtitle).size(8.5).color(palette::text_dim()));
            ui.add_space(8.0);

            let Some(model) = harness.models.get_mut(index) else {
                return;
            };
            let settings = &mut model.settings;

            let temperature = (settings.temperature * 100.0).round().clamp(0.0, 200.0) as u64;
            let delta = step_row(
                ui,
                "Temperature",
                &format!("{} %", fmt_num(temperature)),
                temperature > 0,
                temperature < 200,
            );
            if delta < 0 {
                settings.temperature =
                    ((temperature.saturating_sub(5)) as f32 / 100.0).max(0.0);
            } else if delta > 0 {
                settings.temperature =
                    ((temperature + 5) as f32 / 100.0).min(2.0);
            }

            let max_tokens = settings.max_tokens.clamp(64, 8_192);
            let delta = step_row(
                ui,
                "Max output tokens",
                &fmt_num(max_tokens),
                max_tokens > 64,
                max_tokens < 8_192,
            );
            if delta < 0 {
                settings.max_tokens = max_tokens.saturating_sub(64).max(64);
            } else if delta > 0 {
                settings.max_tokens = (max_tokens + 64).min(8_192);
            }

            let context = settings.context_limit.clamp(1_024, 131_072);
            let delta = step_row(
                ui,
                "Context limit",
                &fmt_num(context),
                context > 1_024,
                context < 131_072,
            );
            if delta < 0 {
                settings.context_limit = context.saturating_sub(1_024).max(1_024);
            } else if delta > 0 {
                settings.context_limit = (context + 1_024).min(131_072);
            }

            ui.add_space(8.0);
            ui.label(
                RichText::new("System prompt")
                    .size(9.0)
                    .color(palette::text_muted()),
            );
            ui.add(
                egui::TextEdit::multiline(&mut settings.system_prompt)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .text_color(palette::text())
                    .font(FontId::monospace(9.0)),
            );
        });
}

/// One labelled numeric stepper row.
fn step_row(
    ui: &mut egui::Ui,
    label: &str,
    value: &str,
    can_decrease: bool,
    can_increase: bool,
) -> i8 {
    let mut delta = 0i8;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .size(9.0)
                .color(palette::text_muted()),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if mini_button(ui, "+").clicked() && can_increase {
                delta = 1;
            }
            ui.label(
                RichText::new(value)
                    .size(9.5)
                    .strong()
                    .color(palette::text()),
            );
            if mini_button(ui, "-").clicked() && can_decrease {
                delta = -1;
            }
        });
    });
    ui.add_space(3.0);
    delta
}

/// Small circular control used by the settings steppers.
fn mini_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::click());
    let fill = if response.hovered() {
        palette::tile_hover()
    } else {
        palette::tile()
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(255), fill);
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(10.0),
        palette::text(),
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Rounded pill button with an animated active glow.
fn pill_button(ui: &mut egui::Ui, label: &str, active: bool, glow: f32) -> egui::Response {
    let font = FontId::proportional(9.0);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE);
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(galley.size().x + 16.0, 22.0),
        Sense::click(),
    );
    let fill = if active {
        palette::accent_deep()
    } else if response.hovered() {
        palette::tile_hover()
    } else {
        palette::tile()
    };
    let stroke = if active {
        palette::accent()
    } else if glow > 0.05 {
        palette::accent_alpha((glow * 120.0) as u8)
    } else {
        palette::border()
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(255), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(255),
        Stroke::new(1.0_f32, stroke),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        font,
        if active {
            Color32::WHITE
        } else {
            palette::text()
        },
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Round send control with the vector arrow icon.
fn send_button(ui: &mut egui::Ui, enabled: bool, glow: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
    let fill = if enabled {
        palette::accent_deep()
    } else {
        palette::card()
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(255), fill);
    if enabled {
        ui.painter().circle_stroke(
            rect.center(),
            13.0,
            Stroke::new(1.0_f32, palette::accent_alpha((40.0 + glow * 120.0) as u8)),
        );
    }
    icons::paint(
        ui.painter(),
        rect.center(),
        12.0,
        if enabled {
            Color32::WHITE
        } else {
            palette::text_dim()
        },
        Icon::ChevronRight,
    );
    if response.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Extracts the target path from a tool call argument payload.
fn tool_target(arguments: &str) -> String {
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(arguments) {
        for key in ["path", "file", "target", "filename"] {
            if let Some(text) = value.get(key).and_then(|value| value.as_str()) {
                return truncate(text, 56);
            }
        }
    }
    if arguments.trim().is_empty() {
        String::new()
    } else {
        truncate(arguments, 56)
    }
}

/// Short added/removed line summary for a tool result.
fn diff_summary(result: &str, ok: bool) -> String {
    if !ok {
        return "failed".to_owned();
    }
    let mut added = 0u64;
    let mut removed = 0u64;
    for line in result.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if line.starts_with('+') {
            added += 1;
        } else if line.starts_with('-') {
            removed += 1;
        }
    }
    if added == 0 && removed == 0 {
        "done".to_owned()
    } else {
        format!("+{} / -{}", fmt_num(added), fmt_num(removed))
    }
}

/// Truncates a label with an ellipsis.
fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Applies a global alpha to an existing color.
fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    let scaled = (color.a() as u16 * alpha as u16 / 255) as u8;
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), scaled)
}
