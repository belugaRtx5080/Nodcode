// Usage tab: reference-style token analytics over the harness dataset.
//
// The tab is a read-only presentation layer. `BarStats::build` folds the
// append-only `harness_usage.jsonl` records into the cached aggregates, while
// this file only arranges the shared analytics column and the dataset actions.
// Every number renders through `fmt_num`, so the figures and tooltips stay
// exact (`33 312`, never `33.3k`). The dashboard stacks vertically at full
// content width (`max_width: 960.0`) instead of squashing sections side-by-side.
use egui::RichText;

use crate::modules::fmt_num::fmt_num;
use crate::modules::nod_bar::bar_stats::{self, BarStats};
use crate::modules::nod_harness::NodHarness;
use crate::modules::telemetry::Telemetry;
use crate::modules::theme::palette;

use super::Settings;

/// Renders the Usage tab.
pub fn show(
    ui: &mut egui::Ui,
    settings: &mut Settings,
    telemetry: &mut Telemetry,
    harness: &mut NodHarness,
) -> bool {
    let completions = harness.stats.totals.completions;
    if settings.view.ai_stats.is_none() || settings.view.ai_count != completions {
        let range = settings
            .view
            .ai_stats
            .as_ref()
            .map(|stats| stats.range())
            .unwrap_or_default();
        let records = harness.db.records();
        settings.view.ai_stats =
            Some(BarStats::build(&records).with_range(range));
        settings.view.ai_count = completions;
    }
    if let Some(ai) = settings.view.ai_stats.as_mut() {
        ai.body(ui);
    }

    ui.add_space(24.0);
    bar_stats::column(ui, |ui| {
        dataset_card(ui, settings, harness);
    });

    ui.add_space(24.0);
    bar_stats::column(ui, |ui| {
        crate::modules::telemetry::stats_view::system_section(ui, telemetry.monitor());
    });
    false
}

/// Dataset controls card, matched to the analytics surface.
fn dataset_card(ui: &mut egui::Ui, settings: &mut Settings, harness: &mut NodHarness) {
    bar_stats::card_surface().show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(
            RichText::new("Dataset")
                .size(15.0)
                .strong()
                .color(palette::text()),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Every completion is appended to ~/.nodcode/db/harness_usage.jsonl. \
                 Export writes a local copy beside the global dataset.",
            )
            .size(11.0)
            .color(palette::text_dim()),
        );
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            if bar_stats::pill_button(ui, "Export Dataset (JSONL)", false).clicked() {
                settings.view.reset_armed = false;
                settings.view.export_status =
                    Some(match harness.export_usage() {
                        Ok(path) => format!(
                            "Exported {} completions to {}",
                            fmt_num(harness.stats.totals.completions),
                            path.display()
                        ),
                        Err(error) => error,
                    });
            }
            let reset_label = if settings.view.reset_armed {
                "Confirm Reset Usage Data"
            } else {
                "Reset Usage Data"
            };
            if bar_stats::pill_button(ui, reset_label, true).clicked() {
                if settings.view.reset_armed {
                    harness.clear_usage();
                    settings.view.ai_stats = None;
                    settings.view.ai_count = 0;
                    settings.view.reset_armed = false;
                    settings.view.export_status =
                        Some("Usage dataset cleared.".to_owned());
                } else {
                    settings.view.reset_armed = true;
                }
            }
        });
        if let Some(status) = settings.view.export_status.as_ref() {
            ui.add_space(8.0);
            ui.label(
                RichText::new(status)
                    .size(11.0)
                    .color(palette::accent()),
            );
        }
        if settings.view.reset_armed {
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Click Confirm reset to erase harness_usage.jsonl. Code history is untouched.",
                )
                .size(11.0)
                .color(palette::danger()),
            );
        }
    });
}
