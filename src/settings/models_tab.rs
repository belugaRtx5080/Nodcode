// Models tab: local backend endpoints, GGUF metadata and virtual token pricing.
//
// Discovery stays on the harness worker thread; the tab only polls the channel
// and renders the cached list. Default temperature, output budget, context and
// per-million pricing are persisted with Settings and can be applied to one or
// every model through the spacious obsidian model editor.
use egui::{
    Align2, Color32, CornerRadius, FontId, Layout, Margin, RichText, Sense, Stroke,
    StrokeKind, Vec2,
};

use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::nod_harness::backend_discovery::BackendKind;
use crate::modules::nod_harness::{gguf_meta, NodHarness};
use crate::modules::theme::palette;

use super::tabs::{action_button, card_section, empty_hint, heading};
use super::Settings;

/// Deep obsidian card fill for the model editor.
const CARD_FILL: Color32 = Color32::from_rgb(0x0D, 0x0D, 0x10);
/// Tonal model row surface.
const ROW_FILL: Color32 = Color32::from_rgb(0x16, 0x16, 0x1A);

/// Renders the Models tab.
pub fn show(ui: &mut egui::Ui, settings: &mut Settings, harness: &mut NodHarness) -> bool {
    let mut changed = false;
    harness.poll_discovery();

    heading(
        ui,
        "Local backends",
        "Ollama, llama.cpp and the managed llama-server",
    );
    card_section(ui, |ui| {
        endpoint_row(
            ui,
            "Ollama",
            "http://127.0.0.1:11434",
            harness.models.iter().any(|model| {
                matches!(model.backend, crate::modules::nod_harness::backend_discovery::BackendKind::Ollama)
            }),
        );
        endpoint_row(
            ui,
            "llama.cpp",
            "http://127.0.0.1:8080",
            harness.models.iter().any(|model| {
                matches!(
                    model.backend,
                    crate::modules::nod_harness::backend_discovery::BackendKind::LlamaCpp
                )
            }),
        );
        endpoint_row(
            ui,
            "Managed llama-server",
            &format!("http://127.0.0.1:{}", fmt_num(gguf_meta::LLAMA_PORT as u64)),
            harness.gguf.is_some(),
        );
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if action_button(ui, "Refresh discovery", false).clicked() {
                harness.refresh_models();
            }
            if action_button(ui, "Load .gguf", true).clicked() {
                harness.pick_gguf();
            }
            ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                let status = if harness.discovery.busy() {
                    "Probing loopback ports...".to_owned()
                } else {
                    format!("{} models", fmt_num(harness.models.len() as u64))
                };
                ui.label(RichText::new(status).size(11.0).color(palette::text_dim()));
            });
        });
        if let Some(error) = harness.last_error.as_ref() {
            ui.add_space(6.0);
            ui.label(RichText::new(error).size(11.0).color(palette::danger()));
        }
    });

    ui.add_space(14.0);
    heading(
        ui,
        "Available models",
        "Select the model NodBar and the docked agent use",
    );
    card_section(ui, |ui| {
        if harness.models.is_empty() {
            empty_hint(
                ui,
                "Start Ollama or llama-server, then refresh the discovery",
            );
            return;
        }
        for index in 0..harness.models.len() {
            let selected = harness.selected_model == Some(index);
            let row = egui::Frame::new()
                .fill(if selected { ROW_FILL } else { CARD_FILL })
                .corner_radius(CornerRadius::same(13))
                .stroke(Stroke::new(
                    1.0_f32,
                    if selected {
                        palette::accent()
                    } else {
                        palette::border()
                    },
                ))
                .inner_margin(Margin::symmetric(14, 11))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (mark, _) =
                            ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                        ui.painter().circle_filled(
                            mark.center(),
                            4.0,
                            if selected {
                                palette::accent()
                            } else {
                                palette::border()
                            },
                        );
                        ui.vertical(|ui| {
                            let model = &harness.models[index];
                            ui.label(
                                RichText::new(&model.name)
                                    .size(13.5)
                                    .strong()
                                    .color(palette::text()),
                            );
                            ui.label(
                                RichText::new(model.subtitle())
                                    .size(11.0)
                                    .color(palette::text_dim()),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                            let model = &harness.models[index];
                            provider_pill(ui, provider_label(model.backend));
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(model.endpoint.clone())
                                    .size(10.5)
                                    .color(palette::text_dim()),
                            );
                        });
                    });
                });
            let response = row.response.interact(Sense::click());
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.clicked() {
                harness.selected_model = Some(index);
            }
            ui.add_space(6.0);
        }
    });

    ui.add_space(14.0);
    heading(
        ui,
        "Default model profile",
        "Applied to new local models and reusable on demand",
    );
    egui::Frame::new()
        .fill(CARD_FILL)
        .corner_radius(CornerRadius::same(16))
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().slider_width = 240.0;
            ui.spacing_mut().interact_size.y = 24.0;

            changed |= control_f32(
                ui,
                "Temperature",
                &mut settings.default_temperature,
                0.0..=2.0,
                0.01,
            );
            changed |= control_u64(
                ui,
                "max_tokens",
                &mut settings.default_max_tokens,
                64..=32_768,
                64.0,
            );
            changed |= control_u64(
                ui,
                "Context",
                &mut settings.default_context_limit,
                1_024..=131_072,
                1_024.0,
            );

            ui.add_space(4.0);
            ui.label(
                RichText::new("Virtual pricing per 1 000 000 tokens")
                    .size(11.5)
                    .color(palette::text_dim()),
            );
            ui.add_space(3.0);
            changed |= price_row(ui, "Input", &mut settings.default_input_price);
            changed |= price_row(ui, "Cached", &mut settings.default_cached_price);
            changed |= price_row(ui, "Output", &mut settings.default_output_price);

            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if action_button(ui, "Apply to selected", true).clicked() {
                    apply_defaults(settings, harness, false);
                }
                if action_button(ui, "Apply to all", false).clicked() {
                    apply_defaults(settings, harness, true);
                }
                ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(
                            harness
                                .selected_model()
                                .map(|model| model.name.clone())
                                .unwrap_or_else(|| "No model selected".to_owned()),
                        )
                        .size(11.0)
                        .color(palette::text_dim()),
                    );
                });
            });
        });

    if let Some(file) = harness.gguf.as_ref() {
        ui.add_space(14.0);
        heading(
            ui,
            "Loaded .gguf metadata",
            "Parsed from the metadata block without reading tensor data",
        );
        card_section(ui, |ui| {
            let name = file
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| file.path.display().to_string());
            ui.label(
                RichText::new(name)
                    .size(13.5)
                    .strong()
                    .color(palette::text()),
            );
            ui.add_space(6.0);
            for (label, value) in file.meta.rows() {
                key_value(ui, &label, &value);
            }
            ui.add_space(5.0);
            ui.label(
                RichText::new(format!(
                    "Managed server on port {}",
                    fmt_num(gguf_meta::LLAMA_PORT as u64)
                ))
                .size(11.0)
                .color(palette::accent()),
            );
        });
    }

    ui.add_space(14.0);
    drop_zone(ui);

    if let Some(model) = harness.selected_model() {
        ui.add_space(12.0);
        ui.label(
            RichText::new(format!(
                "Active: {} % temperature, {} max tokens, {} context, {}",
                fmt_num((model.settings.temperature * 100.0).round() as u64),
                fmt_num(model.settings.max_tokens),
                fmt_num(model.settings.context_limit),
                fmt_bytes(model.size_bytes)
            ))
            .size(11.0)
            .color(palette::text_dim()),
        );
    }
    changed
}

/// Large labelled f32 slider with a numeric DragValue.
fn control_f32(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    speed: f64,
) -> bool {
    let before = *value;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .size(12.5)
                .color(palette::text_muted()),
        );
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::DragValue::new(value)
                    .speed(speed)
                    .max_decimals(2)
                    .range(range.clone()),
            );
        });
    });
    ui.add(egui::Slider::new(value, range).show_value(false).step_by(speed));
    ui.add_space(9.0);
    *value != before
}

/// Large labelled u64 slider with a numeric DragValue.
fn control_u64(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut u64,
    range: std::ops::RangeInclusive<u64>,
    step: f64,
) -> bool {
    let before = *value;
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .size(12.5)
                .color(palette::text_muted()),
        );
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::DragValue::new(value)
                    .speed(step)
                    .range(range.clone()),
            );
        });
    });
    ui.add(egui::Slider::new(value, range).show_value(false).step_by(step));
    ui.add_space(9.0);
    *value != before
}

/// One endpoint row with a status dot.
fn endpoint_row(ui: &mut egui::Ui, name: &str, endpoint: &str, online: bool) {
    ui.horizontal(|ui| {
        let (mark, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
        ui.painter().circle_filled(
            mark.center(),
            3.4,
            if online {
                palette::ok()
            } else {
                palette::text_dim()
            },
        );
        ui.label(RichText::new(name).size(12.0).color(palette::text()));
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(endpoint).size(10.5).color(palette::text_dim()));
        });
    });
    ui.add_space(6.0);
}

/// Provider name shown by the model pills: `Ollama` or `GGUF`.
fn provider_label(backend: BackendKind) -> &'static str {
    match backend {
        BackendKind::Ollama => "Ollama",
        BackendKind::LlamaCpp => "GGUF",
    }
}

/// Crisp provider badge shown inside a model row.
fn provider_pill(ui: &mut egui::Ui, label: &str) {
    let font = FontId::proportional(10.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), palette::accent());
    let size = Vec2::new(galley.size().x + 16.0, 20.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(255), Color32::from_rgb(0x0A, 0x0A, 0x0F));
    painter.rect_stroke(
        rect,
        CornerRadius::same(255),
        Stroke::new(1.0_f32, palette::accent_alpha(110)),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        font,
        palette::accent(),
    );
}

/// One virtual price with a numeric input in dollars per million tokens.
fn price_row(ui: &mut egui::Ui, label: &str, price: &mut f64) -> bool {
    let before = *price;
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.0).color(palette::text_muted()));
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::DragValue::new(price)
                    .speed(0.01)
                    .range(0.0..=100_000.0)
                    .prefix("$ ")
                    .suffix(" / 1M"),
            );
        });
    });
    ui.add_space(6.0);
    *price != before
}

/// Prominent `.gguf` drop target.
fn drop_zone(ui: &mut egui::Ui) {
    let hovering = ui.ctx().input(|input| {
        input.raw.hovered_files.iter().any(|file| {
            file.path
                .as_deref()
                .and_then(|path| path.extension())
                .and_then(|extension| extension.to_str())
                .map(|extension| extension.eq_ignore_ascii_case("gguf"))
                .unwrap_or(false)
        })
    });
    egui::Frame::new()
        .fill(Color32::from_rgb(0x0A, 0x0A, 0x0F))
        .corner_radius(CornerRadius::same(16))
        .stroke(Stroke::new(
            if hovering { 1.5_f32 } else { 1.0_f32 },
            if hovering {
                palette::accent()
            } else {
                palette::border()
            },
        ))
        .inner_margin(Margin::symmetric(16, 20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("Drop a .gguf model here")
                        .size(14.0)
                        .strong()
                        .color(if hovering {
                            palette::accent()
                        } else {
                            palette::text_muted()
                        }),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new("NodBar parses the metadata and launches llama-server")
                        .size(11.0)
                        .color(palette::text_dim()),
                );
            });
        });
}

/// One compact key/value row used by the GGUF card.
fn key_value(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(10.5).color(palette::text_dim()));
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(value).size(11.0).color(palette::text()));
        });
    });
    ui.add_space(3.0);
}

/// Copies the persisted default profile into one or every local model.
fn apply_defaults(settings: &Settings, harness: &mut NodHarness, all: bool) {
    let targets: Vec<usize> = if all {
        (0..harness.models.len()).collect()
    } else {
        harness.selected_model.into_iter().collect()
    };
    for index in targets {
        let Some(model) = harness.models.get_mut(index) else {
            continue;
        };
        model.settings.temperature = settings.default_temperature.clamp(0.0, 2.0);
        model.settings.max_tokens = settings.default_max_tokens.clamp(64, 32_768);
        model.settings.context_limit =
            settings.default_context_limit.clamp(1_024, 131_072);
        model.settings.input_price_per_million = settings.default_input_price.max(0.0);
        model.settings.cached_price_per_million =
            settings.default_cached_price.max(0.0);
        model.settings.output_price_per_million =
            settings.default_output_price.max(0.0);
    }
}
