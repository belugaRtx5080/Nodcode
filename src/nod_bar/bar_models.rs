// NodBar model workspace: quick switcher, model profile and `.gguf` loader.
//
// The list merges the background-discovered Ollama / llama.cpp backends with the
// managed `.gguf` file owned by the harness. Selecting a row switches the active
// model; the editor below tunes sampling, output budget, context and virtual
// pricing. Dropping a `.gguf` anywhere on the window loads it and morphs NodBar
// to this tab. No layout code touches the disk directly.
use egui::{
    Align2, Color32, CornerRadius, FontId, Layout, Margin, RichText, Sense, Stroke,
    StrokeKind, Vec2,
};

use crate::modules::fmt_num::fmt_num;
use crate::modules::nod_harness::backend_discovery::BackendKind;
use crate::modules::nod_harness::gguf_meta;
use crate::modules::nod_harness::NodHarness;
use crate::modules::theme::palette;

/// Deep obsidian card fill.
const CARD_FILL: Color32 = Color32::from_rgb(0x0D, 0x0D, 0x10);
/// Tonal model row surface.
const ROW_FILL: Color32 = Color32::from_rgb(0x16, 0x16, 0x1A);
/// Selected model row surface.
const ROW_SELECTED: Color32 = Color32::from_rgb(0x1E, 0x1C, 0x2A);

/// Renders the Models tab.
pub fn show(ui: &mut egui::Ui, harness: &mut NodHarness) {
    egui::ScrollArea::vertical()
        .id_salt("nod_bar_models_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().slider_width = 196.0;
            ui.spacing_mut().interact_size.y = 22.0;

            header(ui, harness);
            ui.add_space(10.0);
            provider_row(ui, harness);
            if let Some(error) = harness.last_error.as_ref() {
                ui.add_space(6.0);
                ui.label(RichText::new(error).size(11.0).color(palette::danger()));
            }
            ui.add_space(10.0);

            if harness.models.is_empty() {
                empty_models(ui);
            }
            for index in 0..harness.models.len() {
                model_row(ui, harness, index);
                ui.add_space(7.0);
            }

            if harness.selected_model.is_some() {
                ui.add_space(5.0);
                profile_card(ui, harness);
            }

            ui.add_space(12.0);
            gguf_card(ui, harness);
            ui.add_space(10.0);
            drop_zone(ui);
        });
}

/// Large title line with the discovery status and the action pills.
fn header(ui: &mut egui::Ui, harness: &mut NodHarness) {
    let status = if harness.discovery.busy() {
        "Discovering local backends...".to_owned()
    } else if harness.models.is_empty() {
        "No local model discovered".to_owned()
    } else {
        format!(
            "{} models available",
            fmt_num(harness.models.len() as u64)
        )
    };
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.label(
                RichText::new("Models")
                    .size(15.0)
                    .strong()
                    .color(palette::text()),
            );
            ui.label(RichText::new(status).size(11.0).color(palette::text_dim()));
        });
        ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
            if pill_button(ui, "Load .gguf", false).clicked() {
                harness.pick_gguf();
            }
            if pill_button(ui, "Refresh", false).clicked() {
                harness.refresh_models();
            }
        });
    });
}

/// Provider summary chips under the title.
fn provider_row(ui: &mut egui::Ui, harness: &NodHarness) {
    let ollama = harness
        .models
        .iter()
        .filter(|model| matches!(model.backend, BackendKind::Ollama))
        .count() as u64;
    let gguf = harness
        .models
        .iter()
        .filter(|model| matches!(model.backend, BackendKind::LlamaCpp))
        .count() as u64;
    ui.horizontal_wrapped(|ui| {
        provider_chip(ui, "Ollama", ollama);
        provider_chip(ui, "GGUF", gguf);
        if harness.gguf.is_some() {
            provider_chip(ui, "Managed .gguf", 1);
        }
    });
}

/// One provider pill with its model count.
fn provider_chip(ui: &mut egui::Ui, label: &str, count: u64) {
    let text = format!("{label}  {}", fmt_num(count));
    let font = FontId::proportional(11.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.clone(), font.clone(), palette::text());
    let size = Vec2::new(galley.size().x + 22.0, 24.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(255), ROW_FILL);
    painter.rect_stroke(
        rect,
        CornerRadius::same(255),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        font,
        palette::text_muted(),
    );
}

/// One spacious selectable model row.
fn model_row(ui: &mut egui::Ui, harness: &mut NodHarness, index: usize) {
    let selected = harness.selected_model == Some(index);
    let row = egui::Frame::new()
        .fill(if selected { ROW_SELECTED } else { ROW_FILL })
        .corner_radius(CornerRadius::same(14))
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
                let (mark, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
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
                            .size(14.5)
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
                        RichText::new(format!(
                            "temp {} %",
                            fmt_num((model.settings.temperature * 100.0).round() as u64)
                        ))
                        .size(11.0)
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
    painter.rect_filled(rect, CornerRadius::same(255), CARD_FILL);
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

/// Full model profile editor for the selected backend.
fn profile_card(ui: &mut egui::Ui, harness: &mut NodHarness) {
    let Some(index) = harness.selected_model else {
        return;
    };
    let (name, subtitle) = match harness.models.get(index) {
        Some(model) => (model.name.clone(), model.subtitle()),
        None => return,
    };
    egui::Frame::new()
        .fill(CARD_FILL)
        .corner_radius(CornerRadius::same(16))
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Model profile")
                    .size(15.0)
                    .strong()
                    .color(palette::text()),
            );
            ui.add_space(2.0);
            ui.label(RichText::new(name).size(12.0).color(palette::accent()));
            ui.label(
                RichText::new(subtitle)
                    .size(11.0)
                    .color(palette::text_dim()),
            );
            ui.add_space(10.0);

            let Some(model) = harness.models.get_mut(index) else {
                return;
            };
            let settings = &mut model.settings;
            slider_f32(
                ui,
                "Temperature",
                &mut settings.temperature,
                0.0..=2.0,
                0.01,
            );
            slider_u64(
                ui,
                "max_tokens",
                &mut settings.max_tokens,
                64..=32_768,
                64.0,
            );
            slider_u64(
                ui,
                "Context",
                &mut settings.context_limit,
                1_024..=131_072,
                1_024.0,
            );

            ui.add_space(6.0);
            ui.label(
                RichText::new("Virtual pricing per 1 000 000 tokens")
                    .size(11.0)
                    .color(palette::text_dim()),
            );
            ui.add_space(2.0);
            price_row(ui, "Input", &mut settings.input_price_per_million);
            price_row(ui, "Cached", &mut settings.cached_price_per_million);
            price_row(ui, "Output", &mut settings.output_price_per_million);
        });
}

/// Labelled 0..range slider with a numeric DragValue for a f32 value.
fn slider_f32(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    speed: f64,
) {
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
    ui.add_space(8.0);
}

/// Labelled 0..range slider with a numeric DragValue for a u64 value.
fn slider_u64(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut u64,
    range: std::ops::RangeInclusive<u64>,
    step: f64,
) {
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
    ui.add_space(8.0);
}

/// One virtual per-million price with a numeric input.
fn price_row(ui: &mut egui::Ui, label: &str, price: &mut f64) {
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
    ui.add_space(5.0);
}

/// Card describing the managed `.gguf` model when one is loaded.
fn gguf_card(ui: &mut egui::Ui, harness: &NodHarness) {
    let Some(file) = harness.gguf.as_ref() else {
        return;
    };
    let name = file
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| file.path.display().to_string());
    egui::Frame::new()
        .fill(CARD_FILL)
        .corner_radius(CornerRadius::same(16))
        .stroke(Stroke::new(1.0_f32, palette::accent_alpha(90)))
        .inner_margin(Margin::symmetric(16, 13))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(
                RichText::new("Managed .gguf")
                    .size(11.0)
                    .color(palette::accent()),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new(name)
                    .size(14.0)
                    .strong()
                    .color(palette::text()),
            );
            ui.label(
                RichText::new(file.meta.summary())
                    .size(11.0)
                    .color(palette::text_dim()),
            );
            ui.label(
                RichText::new(format!(
                    "llama-server port {}",
                    fmt_num(gguf_meta::LLAMA_PORT as u64)
                ))
                .size(11.0)
                .color(palette::text_dim()),
            );
        });
}

/// Large dashed-style drop target for a `.gguf` file.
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
    let stroke = if hovering {
        Stroke::new(1.5_f32, palette::accent())
    } else {
        Stroke::new(1.0_f32, palette::border())
    };
    egui::Frame::new()
        .fill(Color32::from_rgb(0x0A, 0x0A, 0x0F))
        .corner_radius(CornerRadius::same(16))
        .stroke(stroke)
        .inner_margin(Margin::symmetric(16, 18))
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
                    RichText::new("NodBar launches the managed local server")
                        .size(11.0)
                        .color(palette::text_dim()),
                );
            });
        });
}

fn empty_models(ui: &mut egui::Ui) {
    egui::Frame::new()
        .fill(CARD_FILL)
        .corner_radius(CornerRadius::same(16))
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .inner_margin(Margin::symmetric(16, 20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new("Start Ollama, llama-server or drop a .gguf file")
                        .size(12.5)
                        .color(palette::text_muted()),
                );
                ui.add_space(2.0);
                ui.label(
                    RichText::new("Discovered models appear here automatically")
                        .size(11.0)
                        .color(palette::text_dim()),
                );
            });
        });
}

/// Compact rounded pill button shared by the Models tab.
fn pill_button(ui: &mut egui::Ui, label: &str, active: bool) -> egui::Response {
    let font = FontId::proportional(11.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), Color32::WHITE);
    let size = Vec2::new(galley.size().x + 24.0, 28.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let fill = if active {
        palette::accent_deep()
    } else if response.hovered() {
        palette::tile_hover()
    } else {
        ROW_FILL
    };
    let stroke = if active {
        palette::accent()
    } else {
        palette::border()
    };
    let painter = ui.painter();
    painter.rect_filled(rect, CornerRadius::same(255), fill);
    painter.rect_stroke(
        rect,
        CornerRadius::same(255),
        Stroke::new(1.0_f32, stroke),
        StrokeKind::Inside,
    );
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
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
