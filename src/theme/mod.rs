// Theme definitions.
pub mod palette;

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, Stroke, TextStyle};

/// Dark inset color used for text edit and code backgrounds.
const INSET: Color32 = Color32::from_rgb(0x15, 0x16, 0x18);
/// Subtle inactive widget fill.
const WIDGET_INACTIVE: Color32 = palette::TILE;
/// Hovered widget fill.
const WIDGET_HOVERED: Color32 = palette::TILE_HOVER;

/// Sans-serif body font (index 0 of the proportional family).
const FONT_SANS: &str = "/usr/share/fonts/noto/NotoSans-Regular.ttf";
/// Symbols font for glyphs such as arrows and gears (index 1 of the proportional family).
const FONT_SYMBOLS: &str = "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf";
/// Monospace font (index 0 of the monospace family).
const FONT_MONO: &str = "/usr/share/fonts/noto/NotoSansMono-Regular.ttf";
/// Context memory flag marking that fonts were already installed.
const FONTS_LOADED_ID: &str = "nodcode_fonts_loaded";
/// Custom text style name for subheadings.
const SUBHEADING_STYLE: &str = "Subheading";

/// Applies the Material You Dark style to the given context.
pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);

    let mut style = (*ctx.style()).clone();

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = palette::BACKGROUND;
    visuals.window_fill = palette::CARD;
    visuals.window_stroke = Stroke::NONE;
    visuals.window_corner_radius = CornerRadius::same(palette::RADIUS_CARD);
    visuals.menu_corner_radius = CornerRadius::same(palette::RADIUS_TILE);
    visuals.extreme_bg_color = INSET;
    visuals.faint_bg_color = palette::TILE;
    visuals.code_bg_color = INSET;
    visuals.hyperlink_color = palette::ACCENT;
    visuals.warn_fg_color = palette::WARN;
    visuals.error_fg_color = palette::DANGER;
    visuals.selection.bg_fill = palette::ACCENT_DEEP;
    visuals.selection.stroke = Stroke::new(1.0_f32, palette::TEXT);

    let radius = CornerRadius::same(palette::RADIUS_TILE);

    visuals.widgets.noninteractive.bg_fill = palette::TILE;
    visuals.widgets.noninteractive.weak_bg_fill = palette::TILE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::NONE;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, palette::TEXT);
    visuals.widgets.noninteractive.corner_radius = radius;
    visuals.widgets.noninteractive.expansion = 0.0;

    visuals.widgets.inactive.bg_fill = WIDGET_INACTIVE;
    visuals.widgets.inactive.weak_bg_fill = WIDGET_INACTIVE;
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, palette::TEXT_MUTED);
    visuals.widgets.inactive.corner_radius = radius;
    visuals.widgets.inactive.expansion = 0.0;

    visuals.widgets.hovered.bg_fill = WIDGET_HOVERED;
    visuals.widgets.hovered.weak_bg_fill = WIDGET_HOVERED;
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, palette::TEXT);
    visuals.widgets.hovered.corner_radius = radius;
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = palette::ACCENT_DEEP;
    visuals.widgets.active.weak_bg_fill = palette::ACCENT_DEEP;
    visuals.widgets.active.bg_stroke = Stroke::NONE;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, palette::TEXT);
    visuals.widgets.active.corner_radius = radius;
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = WIDGET_HOVERED;
    visuals.widgets.open.weak_bg_fill = WIDGET_HOVERED;
    visuals.widgets.open.bg_stroke = Stroke::NONE;
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, palette::TEXT);
    visuals.widgets.open.corner_radius = radius;
    visuals.widgets.open.expansion = 0.0;

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    style.spacing.window_margin = Margin::same(16);
    style.spacing.scroll.bar_width = 8.0;
    style.spacing.scroll.floating = false;

    let mut text_styles = egui::style::default_text_styles();
    text_styles.insert(TextStyle::Heading, FontId::proportional(24.0));
    text_styles.insert(
        TextStyle::Name(SUBHEADING_STYLE.into()),
        FontId::proportional(18.0),
    );
    text_styles.insert(TextStyle::Body, FontId::proportional(14.5));
    text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
    text_styles.insert(TextStyle::Small, FontId::proportional(12.5));
    text_styles.insert(TextStyle::Monospace, FontId::monospace(13.5));
    style.text_styles = text_styles;

    style.animation_time = 0.45;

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

/// Returns the standard card frame.
pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(palette::CARD)
        .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
        .inner_margin(Margin::same(20))
        .stroke(Stroke::NONE)
}
