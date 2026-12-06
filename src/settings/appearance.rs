// Interface tab: live theme presets, corner roundness and NodBar behavior.
//
// Theme previews resolve their colors from `palette::ThemePreset`, so switching
// a preset repaints the complete application on the next frame. Every hover lift
// and the roundness slider stay frame-rate independent through `animations`.
use egui::{Align2, CornerRadius, FontId, Layout, RichText, Sense, Stroke, StrokeKind};

use crate::modules::animations;
use crate::modules::fmt_num::fmt_num;
use crate::modules::theme::palette;

use super::tabs::{card_section, heading, pill, toggle_row};
use super::{AppMode, Settings};

/// Height of one theme preview capsule.
const THEME_PILL_HEIGHT: f32 = 44.0;
/// Gap between two theme preview capsules.
const THEME_PILL_GAP: f32 = 8.0;

/// Renders the Interface tab.
pub fn show(ui: &mut egui::Ui, settings: &mut Settings) -> bool {
    let mut changed = false;

    heading(
        ui,
        "Experience",
        "Switch between the classic editor and the full workspace",
    );
    card_section(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
            for mode in [AppMode::Classic, AppMode::Full] {
                if mode_pill(ui, mode, settings.mode == mode).clicked() && settings.mode != mode {
                    settings.mode = mode;
                    changed = true;
                }
            }
        });
        ui.add_space(7.0);
        ui.label(
            RichText::new(settings.mode.tagline())
                .size(10.0)
                .color(palette::text_muted()),
        );
    });

    ui.add_space(12.0);
    heading(
        ui,
        "Theme",
        "Live dark presets with a shared tonal structure",
    );
    let mut chosen = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(THEME_PILL_GAP, THEME_PILL_GAP);
        let width = ((ui.available_width() - THEME_PILL_GAP) * 0.5).max(120.0);
        for preset in palette::ThemePreset::ALL {
            let selected = preset == settings.theme;
            if theme_pill(ui, preset, selected, width).clicked() && !selected {
                chosen = Some(preset);
            }
        }
    });
    if let Some(preset) = chosen {
        settings.theme = preset;
        changed = true;
    }

    ui.add_space(12.0);
    heading(
        ui,
        "Motion & shape",
        "The shared 280 Hz frame budget drives every transition",
    );
    card_section(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("UI corner roundness")
                    .size(11.0)
                    .color(palette::text()),
            );
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} px",
                        fmt_num(settings.ui_roundness.round() as u64)
                    ))
                    .size(11.0)
                    .strong()
                    .color(palette::accent()),
                );
            });
        });
        let mut roundness = settings.ui_roundness;
        let response = ui.add(
            egui::Slider::new(&mut roundness, 8.0..=26.0)
                .show_value(false)
                .step_by(1.0),
        );
        if response.changed() {
            settings.ui_roundness = roundness.round();
            changed = true;
        }
        ui.add_space(7.0);
        let (preview, _) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), 30.0),
            Sense::hover(),
        );
        let painter = ui.painter();
        let radius = CornerRadius::same(settings.corner_radius());
        painter.rect_filled(preview, radius, palette::tile());
        painter.rect_stroke(
            preview,
            radius,
            Stroke::new(1.0_f32, palette::border()),
            StrokeKind::Inside,
        );
        painter.text(
            preview.center(),
            Align2::CENTER_CENTER,
            "Live radius preview",
            FontId::proportional(9.5),
            palette::text_muted(),
        );
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("NodCode geometry")
                    .size(9.5)
                    .color(palette::text_dim()),
            );
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                let label = format!("{} Hz spring", fmt_num(280));
                ui.label(
                    RichText::new(label)
                        .size(9.5)
                        .color(palette::accent()),
                );
            });
        });
        ui.add_space(4.0);
        changed |= toggle_row(
            ui,
            "280 Hz smooth animations",
            "Spring-based rails, capsules and hover glows",
            &mut settings.animations,
        );
    });

    ui.add_space(12.0);
    heading(
        ui,
        "NodBar behavior",
        "Control the morphing capsule at the top of the workspace",
    );
    card_section(ui, |ui| {
        changed |= toggle_row(
            ui,
            "Auto-expand on task run",
            "Open the capsule when the agent starts a completion or goal",
            &mut settings.nod_bar_auto_expand,
        );
        changed |= toggle_row(
            ui,
            "Show tok/s in the pill",
            "Keep the live decoding speed visible while collapsed",
            &mut settings.nod_bar_show_speed,
        );
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Collapsed capsule")
                    .size(9.5)
                    .color(palette::text_dim()),
            );
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                let state = if settings.nod_bar_auto_expand {
                    "Agent aware"
                } else {
                    "Manual"
                };
                let color = if settings.nod_bar_auto_expand {
                    palette::accent()
                } else {
                    palette::text_muted()
                };
                ui.label(RichText::new(state).size(9.5).color(color));
            });
        });
    });

    ui.add_space(12.0);
    heading(
        ui,
        "Diagnostics",
        "Kernel-level performance telemetry for the running process",
    );
    card_section(ui, |ui| {
        changed |= toggle_row(
            ui,
            "Debug Performance HUD (RAM, CPU & Per-Core MHz)",
            "Floating top-right overlay with process RAM, CPU, FPS and per-core clocks",
            &mut settings.debug_hud,
        );
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Sampling source")
                    .size(9.5)
                    .color(palette::text_dim()),
            );
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("/proc | {} ms", fmt_num(500)))
                        .size(9.5)
                        .color(palette::accent()),
                );
            });
        });
    });

    ui.add_space(8.0);
    pill(ui, "Changes are persisted automatically", false);
    changed
}

/// One experience pill used by the Interface tab and onboarding previews.
fn mode_pill(ui: &mut egui::Ui, mode: AppMode, selected: bool) -> egui::Response {
    let (fill, color, stroke) = if selected {
        (
            palette::accent_deep(),
            palette::accent(),
            Stroke::new(1.0_f32, palette::accent()),
        )
    } else {
        (
            palette::tile(),
            palette::text_muted(),
            Stroke::new(1.0_f32, palette::border()),
        )
    };
    ui.add(
        egui::Button::new(RichText::new(mode.label()).size(10.5).color(color))
            .fill(fill)
            .stroke(stroke)
            .corner_radius(CornerRadius::same(255))
            .min_size(egui::vec2(120.0, 28.0)),
    )
}

/// One theme preview capsule with canvas, accent and surface dots.
fn theme_pill(
    ui: &mut egui::Ui,
    preset: palette::ThemePreset,
    selected: bool,
    width: f32,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(width, THEME_PILL_HEIGHT), Sense::click());
    let colors = preset.colors();
    let ctx = ui.ctx().clone();

    let key = egui::Id::new(("nodcode_settings_theme", preset as u8));
    let target = if response.hovered() || selected { 1.0 } else { 0.0 };
    let mut glow = ctx.data(|data| data.get_temp::<f32>(key).unwrap_or(target));
    let dt = animations::dt(&ctx);
    glow = animations::smooth_lerp(glow, target, 24.0, dt);
    ctx.data_mut(|data| data.insert_temp(key, glow));
    animations::repaint_while(&ctx, (glow - target).abs() > 0.001);

    let painter = ui.painter().clone();
    let radius = CornerRadius::same(palette::RADIUS_TILE);
    painter.rect_filled(rect, radius, colors.card);
    if glow > 0.01 {
        painter.rect_filled(rect, radius, colors.accent.gamma_multiply(0.10 * glow));
    }
    let stroke = if selected {
        Stroke::new(1.4_f32, colors.accent)
    } else {
        Stroke::new(1.0_f32, colors.border)
    };
    painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);

    painter.text(
        egui::pos2(rect.left() + 13.0, rect.center().y),
        Align2::LEFT_CENTER,
        preset.label(),
        FontId::proportional(10.5),
        colors.text,
    );

    for (index, color) in preset.preview().iter().enumerate() {
        let center = egui::pos2(
            rect.right() - 13.0 - 4.0 - (2 - index) as f32 * 11.0,
            rect.center().y,
        );
        painter.circle_filled(center, 4.2, *color);
        painter.circle_stroke(center, 4.2, Stroke::new(1.0_f32, colors.border));
    }

    if selected {
        painter.circle_filled(
            egui::pos2(rect.right() - 8.0, rect.top() + 8.0),
            2.5,
            colors.accent,
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}
