// Material You Dark palette.
use egui::Color32;

/// Canvas background.
pub const BACKGROUND: Color32 = Color32::from_rgb(0x11, 0x12, 0x14);
/// Raised cards.
pub const CARD: Color32 = Color32::from_rgb(0x1B, 0x1C, 0x20);
/// Tiles and inputs.
pub const TILE: Color32 = Color32::from_rgb(0x25, 0x27, 0x2D);
/// Hovered tile.
pub const TILE_HOVER: Color32 = Color32::from_rgb(0x2E, 0x30, 0x38);
/// Google Blue accent.
pub const ACCENT: Color32 = Color32::from_rgb(0xA8, 0xC7, 0xFA);
/// Deep Google Blue accent.
pub const ACCENT_DEEP: Color32 = Color32::from_rgb(0x00, 0x4A, 0x77);
/// Run button fill.
#[allow(dead_code)]
pub const RUN: Color32 = Color32::from_rgb(0x6C, 0x5C, 0xE7);
/// Run button hover fill.
#[allow(dead_code)]
pub const RUN_HOVER: Color32 = Color32::from_rgb(0x7E, 0x6F, 0xF2);
/// Primary text.
pub const TEXT: Color32 = Color32::from_rgb(0xF2, 0xF3, 0xF5);
/// Secondary text.
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x8E, 0x91, 0x9A);
/// Tertiary text.
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x5E, 0x61, 0x6A);
/// Canvas grid dots.
pub const GRID_DOT: Color32 = Color32::from_rgb(0x22, 0x24, 0x29);
/// Error color.
pub const DANGER: Color32 = Color32::from_rgb(0xF2, 0x8B, 0x82);
/// Warning color.
pub const WARN: Color32 = Color32::from_rgb(0xFD, 0xD6, 0x63);
/// Success color.
pub const OK: Color32 = Color32::from_rgb(0x81, 0xC9, 0x95);

/// Card corner radius.
pub const RADIUS_CARD: u8 = 20;
/// Tile and input corner radius.
pub const RADIUS_TILE: u8 = 14;
/// Popup card corner radius.
pub const RADIUS_POPUP: u8 = 16;
/// Pill corner radius.
pub const RADIUS_PILL: u8 = 255;

/// Fallback color for languages without a dedicated hue.
const LANGUAGE_OTHER: Color32 = Color32::from_rgb(0x71, 0x71, 0x7A);

/// Returns the accent color with a custom alpha.
pub fn accent_alpha(alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(ACCENT.r(), ACCENT.g(), ACCENT.b(), alpha)
}

/// Returns the color assigned to a language name.
pub fn language_color(language_name: &str) -> Color32 {
    match language_name {
        "Rust" => Color32::from_rgb(0xF7, 0x4C, 0x00),
        "C++" => Color32::from_rgb(0x5C, 0x9C, 0xF5),
        "HTML" => Color32::from_rgb(0xFF, 0x6D, 0x3F),
        "CSS" => Color32::from_rgb(0x38, 0xBD, 0xF8),
        "JS" => Color32::from_rgb(0xFA, 0xCC, 0x15),
        "JSON" => Color32::from_rgb(0xC5, 0x8A, 0xF9),
        "Markdown" => Color32::from_rgb(0x8E, 0x91, 0x9A),
        _ => LANGUAGE_OTHER,
    }
}
