// Storage tab: thick segmented capsule, language breakdown and quota controls.
//
// The capsule fill advances through a critically damped 280 Hz spring, so a new
// quota glides into place instead of snapping. Language pills are interactive:
// clicking one expands its exact file, line and byte counters.
use egui::{
    CornerRadius, FontId, Layout, RichText, Sense, Stroke, StrokeKind, Vec2,
};

use crate::modules::animations;
use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::storage::{LanguageStat, StorageStats};
use crate::modules::theme::palette;

use super::tabs::{card_section, heading, pill, with_alpha};
use super::{Settings, GB, MB};

/// Height of the thick storage capsule.
const CAPSULE_HEIGHT: f32 = 30.0;
/// Gap between two language segments.
const SEGMENT_GAP: f32 = 2.5;
/// Spring stiffness of the capsule fill: the 280 Hz motion budget.
const CAPSULE_STIFFNESS: f32 = 280.0;

/// Quota presets: (displayed value, unit bytes, unit label).
const QUOTA_PRESETS: [(u64, u64, &str); 5] = [
    (256, MB, "MB"),
    (512, MB, "MB"),
    (1, GB, "GB"),
    (5, GB, "GB"),
    (10, GB, "GB"),
];

/// Animated state of the storage capsule.
#[derive(Clone, Copy, Debug, Default)]
pub struct CapsuleState {
    /// 0..1 animated fill fraction.
    pub fill: f32,
    /// Spring velocity.
    pub velocity: f32,
}

/// Renders the Storage tab.
pub fn show(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    stats: &StorageStats,
    languages: &[LanguageStat],
) -> bool {
    let mut changed = false;

    heading(
        ui,
        "Project footprint",
        "Built-in examples are excluded from every total",
    );
    ui.columns(3, |columns| {
        super::tabs::stat_card(
            &mut columns[0],
            "Files",
            &fmt_num(stats.files),
        );
        super::tabs::stat_card(
            &mut columns[1],
            "Lines",
            &fmt_num(stats.lines),
        );
        super::tabs::stat_card(
            &mut columns[2],
            "Used",
            &fmt_bytes(stats.bytes),
        );
    });
    ui.add_space(10.0);

    card_section(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Quota usage")
                    .size(11.0)
                    .strong()
                    .color(palette::text()),
            );
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} / {}",
                        fmt_bytes(stats.bytes),
                        fmt_bytes(settings.storage_limit_bytes)
                    ))
                    .size(10.5)
                    .color(palette::accent()),
                );
            });
        });
        ui.add_space(8.0);
        capsule(
            ui,
            &mut settings.capsule,
            stats,
            settings.storage_limit_bytes,
            languages,
            settings.animations,
        );
        ui.add_space(11.0);
        if let Some(index) = language_pills(ui, languages, settings.view.storage_focus) {
            settings.view.storage_focus = if settings.view.storage_focus == Some(index) {
                None
            } else {
                Some(index)
            };
        }
        if let Some(index) = settings.view.storage_focus {
            if let Some(stat) = languages.iter().filter(|row| row.bytes > 0).nth(index) {
                ui.add_space(9.0);
                language_detail(ui, stat, stats.bytes);
            }
        }
    });

    ui.add_space(12.0);
    heading(
        ui,
        "Maximum storage quota",
        "A soft budget for scans, canvases and telemetry",
    );
    card_section(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            for (value, unit_bytes, unit) in QUOTA_PRESETS {
                let target = value * unit_bytes;
                let selected = settings.storage_limit_bytes == target;
                let label = format!("{} {}", fmt_num(value), unit);
                if pill(ui, &label, selected).clicked() && !selected {
                    settings.storage_limit_bytes = target;
                    settings.custom_quota = (target / MB).to_string();
                    changed = true;
                }
            }
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Custom quota")
                    .size(11.0)
                    .color(palette::text()),
            );
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                egui::Frame::new()
                    .fill(palette::tile())
                    .stroke(Stroke::new(1.0_f32, palette::border()))
                    .corner_radius(CornerRadius::same(255))
                    .inner_margin(egui::Margin::symmetric(12, 2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("MB")
                                    .size(9.5)
                                    .color(palette::text_dim()),
                            );
                            let response = ui.add(
                                egui::TextEdit::singleline(
                                    &mut settings.custom_quota,
                                )
                                .frame(false)
                                .hint_text("100")
                                .desired_width(86.0)
                                .font(FontId::proportional(11.0))
                                .text_color(palette::text())
                                .horizontal_align(egui::Align::RIGHT),
                            );
                            if response.changed() && settings.apply_custom_quota() {
                                changed = true;
                            }
                            if response.lost_focus() {
                                settings.custom_quota = (settings
                                    .storage_limit_bytes
                                    / MB)
                                    .to_string();
                            }
                        });
                    });
            });
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!(
                "Minimum {} - typing a larger value lifts the cap without a limit.",
                fmt_bytes(MB)
            ))
            .size(9.0)
            .color(palette::text_dim()),
        );
    });

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Segment order follows byte weight")
                .size(9.0)
                .color(palette::text_dim()),
        );
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                RichText::new(format!(
                    "{} languages",
                    fmt_num(languages.iter().filter(|row| row.bytes > 0).count() as u64)
                ))
                .size(9.0)
                .color(palette::text_dim()),
            );
        });
    });
    changed
}

/// Draws the animated NodCode capsule and its language segments.
fn capsule(
    ui: &mut egui::Ui,
    state: &mut CapsuleState,
    stats: &StorageStats,
    limit_bytes: u64,
    languages: &[LanguageStat],
    animations_enabled: bool,
) {
    let target = stats.fraction(limit_bytes).clamp(0.0, 1.0);
    let fill = if animations_enabled {
        let dt = animations::dt(ui.ctx());
        let value = animations::spring_step(
            &mut state.fill,
            &mut state.velocity,
            target,
            CAPSULE_STIFFNESS,
            dt,
        );
        animations::repaint_while(ui.ctx(), (value - target).abs() > 0.0005);
        value
    } else {
        state.fill = target;
        state.velocity = 0.0;
        target
    }
    .clamp(0.0, 1.0);

    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width().max(1.0), CAPSULE_HEIGHT),
        Sense::hover(),
    );
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, CornerRadius::same(255), palette::tile());
    painter.rect_stroke(
        rect,
        CornerRadius::same(255),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    draw_segments(&painter, rect, languages, fill);
    if fill > 0.02 {
        let edge = rect.left() + rect.width() * fill;
        painter.line_segment(
            [
                egui::pos2(edge.clamp(rect.left() + 2.0, rect.right() - 2.0), rect.top() + 4.0),
                egui::pos2(edge.clamp(rect.left() + 2.0, rect.right() - 2.0), rect.bottom() - 4.0),
            ],
            Stroke::new(1.0_f32, with_alpha(palette::text(), 60)),
        );
    }
    let percent = (fill * 100.0).round() as u64;
    response.on_hover_ui(|ui| {
        ui.label(
            RichText::new(format!("{} % of the quota", fmt_num(percent)))
                .size(10.0)
                .color(palette::text()),
        );
    });
}

/// Paints proportionally sized, fully rounded language segments.
fn draw_segments(
    painter: &egui::Painter,
    rect: egui::Rect,
    languages: &[LanguageStat],
    fill: f32,
) {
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
    let used_width = (rect.width() * fill).max(8.0).min(rect.width());
    let mut x = rect.left();
    let mut drawn = 0;

    for (index, stat) in languages.iter().filter(|stat| stat.bytes > 0).enumerate() {
        let width = (stat.bytes as f64 / total) as f32 * used_width;
        let is_last = index + 1 == segments;
        let right = if is_last {
            rect.left() + used_width
        } else {
            x + width
        };
        if right <= x {
            continue;
        }

        let left_edge = if drawn == 0 { x } else { x + half_gap };
        let right_edge = if is_last { right } else { right - half_gap };
        if right_edge > left_edge {
            let segment = egui::Rect::from_min_max(
                egui::pos2(left_edge, rect.top() + 1.0),
                egui::pos2(right_edge, rect.bottom() - 1.0),
            );
            painter.rect_filled(
                segment,
                CornerRadius::same(255),
                stat.language.color(),
            );
            drawn += 1;
        }
        x = right;
    }
}

/// Wrapped grid of clickable language pills: dot, name, bytes and lines.
fn language_pills(
    ui: &mut egui::Ui,
    languages: &[LanguageStat],
    selected: Option<usize>,
) -> Option<usize> {
    let rows: Vec<&LanguageStat> = languages.iter().filter(|stat| stat.bytes > 0).collect();
    if rows.is_empty() {
        ui.label(
            RichText::new("No files scanned yet")
                .size(10.0)
                .color(palette::text_dim()),
        );
        return None;
    }

    const GAP: f32 = 6.0;
    const PILL_HEIGHT: f32 = 23.0;
    const PADDING: f32 = 9.0;
    const DOT_SIZE: f32 = 8.0;
    const DOT_GAP: f32 = 6.0;
    const META_GAP: f32 = 5.0;

    let name_font = FontId::proportional(10.5);
    let meta_font = FontId::proportional(9.5);
    let mut clicked = None;

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(GAP, GAP);
        for (index, stat) in rows.iter().enumerate() {
            let name = stat.language.name();
            let meta = format!("{} B", fmt_num(stat.bytes));
            let name_galley = ui.painter().layout_no_wrap(
                name.to_owned(),
                name_font.clone(),
                palette::text(),
            );
            let meta_galley = ui.painter().layout_no_wrap(
                meta.clone(),
                meta_font.clone(),
                palette::text_muted(),
            );
            let width = PADDING
                + DOT_SIZE
                + DOT_GAP
                + name_galley.size().x
                + META_GAP
                + meta_galley.size().x
                + PADDING;

            let (rect, response) = ui.allocate_exact_size(
                egui::vec2(width, PILL_HEIGHT),
                Sense::click(),
            );
            let active = selected == Some(index);
            let fill = if active {
                palette::accent_deep()
            } else if response.hovered() {
                palette::tile_hover()
            } else {
                palette::tile()
            };
            let painter = ui.painter();
            painter.rect_filled(rect, CornerRadius::same(255), fill);
            painter.rect_stroke(
                rect,
                CornerRadius::same(255),
                Stroke::new(
                    1.0_f32,
                    if active {
                        palette::accent()
                    } else {
                        palette::border()
                    },
                ),
                StrokeKind::Inside,
            );

            let center = egui::pos2(
                rect.left() + PADDING + DOT_SIZE * 0.5,
                rect.center().y,
            );
            painter.circle_filled(center, DOT_SIZE * 0.5, stat.language.color());
            let mut x = center.x + DOT_SIZE * 0.5 + DOT_GAP;
            painter.galley(
                egui::pos2(x, rect.center().y - name_galley.size().y * 0.5),
                name_galley.clone(),
                palette::text(),
            );
            x += name_galley.size().x + META_GAP;
            painter.galley(
                egui::pos2(x, rect.center().y - meta_galley.size().y * 0.5),
                meta_galley.clone(),
                palette::text_muted(),
            );

            response.clone().on_hover_ui(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{} lines in {}",
                        fmt_num(stat.lines),
                        fmt_num(stat.files)
                    ))
                    .size(9.5)
                    .color(palette::text()),
                );
                ui.label(
                    RichText::new("Click to inspect this language")
                        .size(8.5)
                        .color(palette::text_dim()),
                );
            });
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.clicked() {
                clicked = Some(index);
            }
        }
    });
    clicked
}

/// Expanded detail strip for the selected language.
fn language_detail(ui: &mut egui::Ui, stat: &LanguageStat, total_bytes: u64) {
    let share = if total_bytes == 0 {
        0
    } else {
        stat.bytes.saturating_mul(100) / total_bytes
    };
    egui::Frame::new()
        .fill(palette::tile())
        .stroke(Stroke::new(1.0_f32, palette::accent_alpha(70)))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(11, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.painter().circle_filled(
                    egui::pos2(ui.cursor().left() + 5.0, ui.cursor().center().y),
                    4.0,
                    stat.language.color(),
                );
                ui.add_space(13.0);
                ui.label(
                    RichText::new(stat.language.name())
                        .size(11.0)
                        .strong()
                        .color(palette::text()),
                );
                ui.label(
                    RichText::new(format!(
                        "{} files  -  {} lines  -  {}",
                        fmt_num(stat.files),
                        fmt_num(stat.lines),
                        fmt_bytes(stat.bytes)
                    ))
                    .size(9.0)
                    .color(palette::text_muted()),
                );
                ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{} %", fmt_num(share)))
                            .size(10.0)
                            .color(palette::accent()),
                    );
                });
            });
        });
}

