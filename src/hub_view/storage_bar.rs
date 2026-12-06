// Storage bar widget.
use egui::{Color32, CornerRadius, Id, Margin, Rect, RichText, Sense, Stroke, StrokeKind, Vec2};

use crate::modules::animations;
use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::storage::{LanguageStat, StorageStats};
use crate::modules::theme::{self, palette};

/// Height of the segmented bar.
const BAR_HEIGHT: f32 = 16.0;
/// Corner radius of the segmented bar.
const BAR_RADIUS: u8 = 4;
/// Visual gap between adjacent language segments.
const SEGMENT_GAP: f32 = 2.0;
/// Speed of the fill transition.
const FILL_SPEED: f32 = 9.0;
/// Width of the language breakdown popup content.
const POPUP_WIDTH: f32 = 280.0;
/// Id of the breakdown popup area.
const BREAKDOWN_ID: &str = "nodcode_storage_breakdown";

/// Persistent state of the storage bar.
#[derive(Default)]
pub struct BarState {
    pub breakdown_open: bool,
    /// Animated used-space fraction.
    fill: f32,
}

/// Draws the card with the storage header and the segmented capsule-style bar.
pub fn show(
    ui: &mut egui::Ui,
    state: &mut BarState,
    stats: &StorageStats,
    limit_bytes: u64,
    languages: &[LanguageStat],
    animations: bool,
) {
    let target = stats.fraction(limit_bytes).clamp(0.0, 1.0);
    let fill = if animations {
        let dt = animations::dt(ui.ctx());
        state.fill = animations::smooth_lerp(state.fill, target, FILL_SPEED, dt);
        animations::repaint_while(ui.ctx(), (state.fill - target).abs() > 0.001);
        state.fill
    } else {
        state.fill = target;
        target
    }
    .clamp(0.0, 1.0);

    theme::card_frame()
        .inner_margin(Margin::same(18))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Storage").size(16.0).color(palette::text()));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!(
                            "{} / {}",
                            fmt_bytes(stats.bytes),
                            fmt_bytes(limit_bytes)
                        ))
                        .size(12.5)
                        .color(palette::accent()),
                    );
                });
            });
            ui.add_space(10.0);

            let width = ui.available_width().max(1.0);
            let (rect, response) =
                ui.allocate_exact_size(Vec2::new(width, BAR_HEIGHT), Sense::click());
            let hovered = response.hovered();

            if response.clicked() {
                state.breakdown_open = !state.breakdown_open;
            }

            let painter = ui.painter().with_clip_rect(rect);
            painter.rect_filled(rect, CornerRadius::same(BAR_RADIUS), palette::tile());
            painter.rect_stroke(
                rect,
                CornerRadius::same(BAR_RADIUS),
                Stroke::new(1.0_f32, palette::border()),
                StrokeKind::Inside,
            );
            draw_segments(&painter, rect, languages, fill);

            if state.breakdown_open {
                let anchor = rect.left_bottom() + Vec2::new(0.0, 8.0);
                let area = egui::Area::new(Id::new(BREAKDOWN_ID))
                    .order(egui::Order::Foreground)
                    .fixed_pos(anchor)
                    .constrain(true)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::new()
                            .fill(palette::card())
                            .corner_radius(CornerRadius::same(palette::RADIUS_POPUP))
                            .stroke(Stroke::new(1.0_f32, palette::border()))
                            .inner_margin(Margin::same(14))
                            .show(ui, |ui| {
                                ui.set_width(POPUP_WIDTH);
                                ui.spacing_mut().item_spacing.y = 8.0;

                                let mut rows = 0;
                                for stat in languages.iter().filter(|stat| stat.bytes > 0) {
                                    breakdown_row(
                                        ui,
                                        stat.language.color(),
                                        stat.language.name(),
                                        stat.lines,
                                        stat.bytes,
                                    );
                                    rows += 1;
                                }
                                if rows == 0 {
                                    ui.label(
                                        RichText::new("No data yet")
                                            .size(12.0)
                                            .color(palette::text_dim()),
                                    );
                                }
                            });
                    });

                // Close when the pointer clicks outside both the bar and the popup.
                let popup = area.response.rect;
                if ui.ctx().input(|input| input.pointer.any_click()) {
                    if let Some(pos) = ui.ctx().pointer_interact_pos() {
                        if !popup.contains(pos) && !rect.contains(pos) {
                            state.breakdown_open = false;
                        }
                    }
                }
            }

            if hovered {
                let _ = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            }
        });
}

/// Draws one proportional language segment inside the pill, separated by gaps.
fn draw_segments(painter: &egui::Painter, rect: Rect, languages: &[LanguageStat], fill: f32) {
    let total: f64 = languages
        .iter()
        .filter(|stat| stat.bytes > 0)
        .map(|stat| stat.bytes as f64)
        .sum();
    if total <= 0.0 || fill <= 0.0 {
        return;
    }

    let segments = languages.iter().filter(|stat| stat.bytes > 0).count();
    let half_gap = SEGMENT_GAP * 0.5;
    // Keep a small visible sliver for tiny projects with a large quota.
    let used_width = (rect.width() * fill).max(6.0).min(rect.width());
    let mut x = rect.left();

    for (index, stat) in languages.iter().filter(|stat| stat.bytes > 0).enumerate() {
        let width = (stat.bytes as f64 / total) as f32 * used_width;
        let is_first = index == 0;
        let is_last = index + 1 == segments;
        let right = if is_last {
            rect.left() + used_width
        } else {
            x + width
        };
        if right <= x {
            continue;
        }

        let left_edge = if is_first { x } else { x + half_gap };
        let right_edge = if is_last { right } else { right - half_gap };
        if right_edge > left_edge {
            let segment = Rect::from_min_max(
                egui::pos2(left_edge, rect.top()),
                egui::pos2(right_edge, rect.bottom()),
            );
            let corners = CornerRadius {
                nw: if is_first { BAR_RADIUS } else { 0 },
                sw: if is_first { BAR_RADIUS } else { 0 },
                ne: if is_last { BAR_RADIUS } else { 0 },
                se: if is_last { BAR_RADIUS } else { 0 },
            };
            painter.rect_filled(segment, corners, stat.language.color());
        }
        x = right;
    }
}

/// One language row inside the breakdown popup: dot, name, lines and byte size.
fn breakdown_row(ui: &mut egui::Ui, color: Color32, name: &str, lines: u64, bytes: u64) {
    ui.horizontal(|ui| {
        dot(ui, color);
        ui.label(RichText::new(name).size(13.0).color(palette::text()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{} B", fmt_num(bytes)))
                    .size(12.5)
                    .color(palette::text_muted()),
            );
            ui.label(
                RichText::new(format!("{} lines", fmt_num(lines)))
                    .size(12.5)
                    .color(palette::text_dim()),
            );
        });
    });
}

/// Small colored dot used by breakdown rows.
fn dot(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 5.0, color);
}
