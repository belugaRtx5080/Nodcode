// Persisted user settings.
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::modules::fmt_num;
use crate::modules::theme::palette;

/// One binary gigabyte.
pub const GB: u64 = 1_024 * 1_024 * 1_024;

/// Smallest accepted quota (one mebibyte).
const MIN_LIMIT: u64 = 1_024 * 1_024;
/// Largest accepted quota (one tebibyte).
const MAX_LIMIT: u64 = 1_024 * GB;

/// Persisted settings for the NodCode workspace.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Maximum storage quota allocated to NodCode.
    pub storage_limit_bytes: u64,
    /// Enables the animated storage bar.
    pub animations: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            storage_limit_bytes: 10 * GB,
            animations: true,
        }
    }
}

/// Keeps a quota inside the supported range.
fn clamp_limit(bytes: u64) -> u64 {
    bytes.clamp(MIN_LIMIT, MAX_LIMIT)
}

/// Renders a pill-shaped selection button.
fn pill(ui: &mut egui::Ui, label: &str, selected: bool) -> egui::Response {
    let (fill, text_color) = if selected {
        (palette::ACCENT_DEEP, palette::TEXT)
    } else {
        (palette::TILE, palette::TEXT_MUTED)
    };

    let button = egui::Button::new(egui::RichText::new(label).size(13.0).color(text_color))
        .fill(fill)
        .stroke(egui::Stroke::NONE)
        .corner_radius(egui::CornerRadius::same(palette::RADIUS_PILL))
        .min_size(egui::vec2(0.0, 28.0));

    ui.add(button)
}

impl Settings {
    /// Loads settings from `<root>/.nodcode/settings.json`.
    pub fn load(root: &Path) -> Settings {
        let path = root.join(".nodcode").join("settings.json");
        let Ok(text) = std::fs::read_to_string(path) else {
            return Settings::default();
        };
        let Ok(mut settings) = serde_json::from_str::<Settings>(&text) else {
            return Settings::default();
        };
        settings.storage_limit_bytes = clamp_limit(settings.storage_limit_bytes);
        settings
    }

    /// Saves settings to `<root>/.nodcode/settings.json`.
    pub fn save(&self, root: &Path) {
        let directory = root.join(".nodcode");
        if std::fs::create_dir_all(&directory).is_err() {
            return;
        }
        let Ok(text) = serde_json::to_string_pretty(self) else {
            return;
        };
        let _ = std::fs::write(directory.join("settings.json"), text);
    }

    /// Renders the quota editor and returns true when the settings changed.
    pub fn ui(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Storage quota")
                    .size(13.0)
                    .color(palette::TEXT_MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(fmt_num::fmt_bytes(self.storage_limit_bytes))
                        .size(14.0)
                        .color(palette::TEXT),
                );
            });
        });

        ui.add_space(2.0);

        ui.horizontal_wrapped(|ui| {
            for gigabytes in [1_u64, 5, 10, 50, 100] {
                let target = gigabytes * GB;
                let selected = self.storage_limit_bytes == target;
                let label = format!("{} GB", fmt_num::fmt_num(gigabytes));
                if pill(ui, &label, selected).clicked() && !selected {
                    self.storage_limit_bytes = target;
                    changed = true;
                }
            }
        });

        ui.add_space(4.0);

        let mut gigabytes = ((self.storage_limit_bytes + GB / 2) / GB).clamp(1, 100);
        ui.spacing_mut().slider_width = (ui.available_width() - 8.0).max(120.0);
        let slider = egui::Slider::new(&mut gigabytes, 1..=100)
            .show_value(false)
            .trailing_fill(true);
        if ui.add(slider).changed() {
            let target = gigabytes * GB;
            if target != self.storage_limit_bytes {
                self.storage_limit_bytes = target;
                changed = true;
            }
        }

        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("{} GB", fmt_num::fmt_num(1)))
                    .size(11.0)
                    .color(palette::TEXT_DIM),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("{} GB", fmt_num::fmt_num(100)))
                        .size(11.0)
                        .color(palette::TEXT_DIM),
                );
            });
        });

        ui.add_space(4.0);

        let animations_label = if self.animations {
            "Animations on"
        } else {
            "Animations off"
        };
        if pill(ui, animations_label, self.animations).clicked() {
            self.animations = !self.animations;
            changed = true;
        }

        changed
    }
}
