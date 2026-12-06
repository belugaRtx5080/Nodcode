// Theme definitions and live preset switching for the NodCode desktop IDE.
pub mod icons;
pub mod palette;

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle};

/// Sans-serif body font (index 0 of the proportional family).
const FONT_SANS: &str = "/usr/share/fonts/noto/NotoSans-Regular.ttf";
/// Symbols font fallback for arbitrary file content (index 1 of the proportional family).
const FONT_SYMBOLS: &str = "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf";
/// Monospace font (index 0 of the monospace family).
const FONT_MONO: &str = "/usr/share/fonts/noto/NotoSansMono-Regular.ttf";
/// Context memory flag marking that fonts were already installed.
const FONTS_LOADED_ID: &str = "nodcode_fonts_loaded";
/// Custom text style name for subheadings.
const SUBHEADING_STYLE: &str = "Subheading";

/// Applies a dark preset to the given context and makes it the active one.
pub fn apply(ctx: &egui::Context, preset: palette::ThemePreset) {
    palette::set_active(preset);
    install_fonts(ctx);

    let mut style = (*ctx.style()).clone();

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = palette::background();
    visuals.window_fill = palette::card();
    visuals.window_stroke = Stroke::new(1.0_f32, palette::border());
    visuals.window_corner_radius = CornerRadius::same(palette::RADIUS_CARD);
    visuals.menu_corner_radius = CornerRadius::same(palette::RADIUS_TILE);
    visuals.extreme_bg_color = palette::editor();
    visuals.faint_bg_color = palette::tile();
    visuals.code_bg_color = palette::editor();
    visuals.hyperlink_color = palette::accent();
    visuals.warn_fg_color = palette::warn();
    visuals.error_fg_color = palette::danger();
    visuals.selection.bg_fill = palette::accent_deep();
    visuals.selection.stroke = Stroke::new(1.0_f32, palette::text());

    // Soft tonal elevation instead of hard drop shadows.
    let soft_shadow = egui::epaint::Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(110),
    };
    visuals.window_shadow = soft_shadow;
    visuals.popup_shadow = soft_shadow;

    let radius = CornerRadius::same(palette::RADIUS_TILE);

    visuals.widgets.noninteractive.bg_fill = palette::tile();
    visuals.widgets.noninteractive.weak_bg_fill = palette::tile();
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, palette::border());
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, palette::text());
    visuals.widgets.noninteractive.corner_radius = radius;
    visuals.widgets.noninteractive.expansion = 0.0;

    visuals.widgets.inactive.bg_fill = palette::tile();
    visuals.widgets.inactive.weak_bg_fill = palette::tile();
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, palette::border());
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, palette::text_muted());
    visuals.widgets.inactive.corner_radius = radius;
    visuals.widgets.inactive.expansion = 0.0;

    visuals.widgets.hovered.bg_fill = palette::tile_hover();
    visuals.widgets.hovered.weak_bg_fill = palette::tile_hover();
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, palette::accent_deep());
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, palette::text());
    visuals.widgets.hovered.corner_radius = radius;
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = palette::accent_deep();
    visuals.widgets.active.weak_bg_fill = palette::accent_deep();
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, palette::accent());
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, palette::text());
    visuals.widgets.active.corner_radius = radius;
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = palette::tile_hover();
    visuals.widgets.open.weak_bg_fill = palette::tile_hover();
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, palette::border());
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, palette::text());
    visuals.widgets.open.corner_radius = radius;
    visuals.widgets.open.expansion = 0.0;

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.window_margin = Margin::same(12);
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating = true;
    style.spacing.interact_size.y = 22.0;

    let mut text_styles = egui::style::default_text_styles();
    text_styles.insert(TextStyle::Heading, FontId::proportional(20.0));
    text_styles.insert(
        TextStyle::Name(SUBHEADING_STYLE.into()),
        FontId::proportional(15.0),
    );
    text_styles.insert(TextStyle::Body, FontId::proportional(13.5));
    text_styles.insert(TextStyle::Button, FontId::proportional(13.0));
    text_styles.insert(TextStyle::Small, FontId::proportional(11.5));
    text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));
    style.text_styles = text_styles;

    // Short built-in tweens feel instant; custom motion lives in `animations`.
    style.animation_time = 0.05;

    ctx.set_style(style);
}

/// Installs the Noto fonts once per context; egui's default fonts stay as fallback.
fn install_fonts(ctx: &egui::Context) {
    let loaded_id = egui::Id::new(FONTS_LOADED_ID);
    if ctx.data(|data| data.get_temp::<bool>(loaded_id).unwrap_or(false)) {
        return;
    }
    ctx.data_mut(|data| data.insert_temp(loaded_id, true));

    let mut fonts = FontDefinitions::default();
    install_font(&mut fonts, "noto_sans", FONT_SANS, FontFamily::Proportional, 0);
    install_font(&mut fonts, "noto_symbols2", FONT_SYMBOLS, FontFamily::Proportional, 1);
    install_font(&mut fonts, "noto_mono", FONT_MONO, FontFamily::Monospace, 0);
    ctx.set_fonts(fonts);
}

/// Reads one font file and inserts it at `index` of the given family, if it exists.
fn install_font(
    fonts: &mut FontDefinitions,
    name: &str,
    path: &str,
    family: FontFamily,
    index: usize,
) {
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    fonts
        .font_data
        .insert(name.to_owned(), FontData::from_owned(bytes).into());
    let list = fonts.families.entry(family).or_default();
    let index = index.min(list.len());
    list.insert(index, name.to_owned());
}

/// Returns the standard IDE card frame with soft tonal elevation.
pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(palette::card())
        .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
        .inner_margin(Margin::same(16))
        .stroke(Stroke::new(1.0_f32, palette::border()))
        .shadow(egui::epaint::Shadow {
            offset: [0, 6],
            blur: 20,
            spread: 0,
            color: Color32::from_black_alpha(90),
        })
}
