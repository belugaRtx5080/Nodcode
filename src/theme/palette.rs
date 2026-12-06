// NodCode palette and selectable dark theme presets.
//
// Every color is resolved at draw time through an accessor, so changing the
// active preset repaints the whole application without a restart. The four
// presets share one tonal structure: a near-black activity bar, a lifted
// explorer, a deep editor canvas and a tinted status bar. Corners are fluid
// squircles and pill capsules use a fully rounded 255 radius.
use std::sync::atomic::{AtomicU8, Ordering};

use egui::Color32;
use serde::{Deserialize, Serialize};

/// Dark theme presets offered in Settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreset {
    /// Deep purple-black with a violet accent.
    #[default]
    NodCodePurple,
    /// Obsidian blue-black with a crisp sky-blue accent.
    GoogleBlueBlack,
    /// Sleek monochrome graphite with a silver-blue accent.
    ObsidianGraphite,
    /// Deep forest night with a mint accent.
    EmeraldNight,
}

impl ThemePreset {
    /// Every preset in display order.
    pub const ALL: [ThemePreset; 4] = [
        ThemePreset::NodCodePurple,
        ThemePreset::GoogleBlueBlack,
        ThemePreset::ObsidianGraphite,
        ThemePreset::EmeraldNight,
    ];

    /// Human readable preset name.
    pub fn label(self) -> &'static str {
        match self {
            ThemePreset::NodCodePurple => "NodCode Purple",
            ThemePreset::GoogleBlueBlack => "Google Blue-Black",
            ThemePreset::ObsidianGraphite => "Obsidian Graphite",
            ThemePreset::EmeraldNight => "Emerald Night",
        }
    }

    /// The resolved color table for this preset.
    pub fn colors(self) -> &'static ThemeColors {
        match self {
            ThemePreset::NodCodePurple => &NODCODE_PURPLE,
            ThemePreset::GoogleBlueBlack => &GOOGLE_BLUE_BLACK,
            ThemePreset::ObsidianGraphite => &OBSIDIAN_GRAPHITE,
            ThemePreset::EmeraldNight => &EMERALD_NIGHT,
        }
    }

    /// Three preview colors: canvas, accent and raised surface.
    pub fn preview(self) -> [Color32; 3] {
        let colors = self.colors();
        [colors.background, colors.accent, colors.tile]
    }
}

/// Resolved color table for one preset.
pub struct ThemeColors {
    pub background: Color32,
    pub activity_bar: Color32,
    pub sidebar: Color32,
    pub editor: Color32,
    pub tab_bar: Color32,
    pub breadcrumb: Color32,
    pub status_bar: Color32,
    pub card: Color32,
    pub tile: Color32,
    pub tile_hover: Color32,
    pub border: Color32,
    pub accent: Color32,
    pub accent_deep: Color32,
    pub run: Color32,
    pub run_hover: Color32,
    pub text: Color32,
    pub text_muted: Color32,
    pub text_dim: Color32,
    pub grid_dot: Color32,
    pub danger: Color32,
    pub warn: Color32,
    pub ok: Color32,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Deep purple-black with a violet accent.
static NODCODE_PURPLE: ThemeColors = ThemeColors {
    background: rgb(0x0B, 0x0A, 0x10),
    activity_bar: rgb(0x0B, 0x0A, 0x10),
    sidebar: rgb(0x10, 0x0F, 0x17),
    editor: rgb(0x13, 0x12, 0x1C),
    tab_bar: rgb(0x0E, 0x0D, 0x14),
    breadcrumb: rgb(0x0E, 0x0D, 0x14),
    status_bar: rgb(0x1E, 0x16, 0x33),
    card: rgb(0x16, 0x15, 0x1F),
    tile: rgb(0x1B, 0x19, 0x26),
    tile_hover: rgb(0x24, 0x21, 0x35),
    border: rgb(0x25, 0x22, 0x36),
    accent: rgb(0xA7, 0x8B, 0xFA),
    accent_deep: rgb(0x7C, 0x3A, 0xED),
    run: rgb(0x7C, 0x3A, 0xED),
    run_hover: rgb(0x8B, 0x5C, 0xF6),
    text: rgb(0xF3, 0xF1, 0xFA),
    text_muted: rgb(0x8A, 0x85, 0xA3),
    text_dim: rgb(0x5B, 0x57, 0x70),
    grid_dot: rgb(0x21, 0x1E, 0x30),
    danger: rgb(0xF8, 0x71, 0x71),
    warn: rgb(0xFB, 0xBF, 0x24),
    ok: rgb(0x4A, 0xDE, 0x80),
};

/// Obsidian blue-black with a crisp sky-blue accent.
static GOOGLE_BLUE_BLACK: ThemeColors = ThemeColors {
    background: rgb(0x0D, 0x11, 0x17),
    activity_bar: rgb(0x0D, 0x11, 0x17),
    sidebar: rgb(0x13, 0x17, 0x20),
    editor: rgb(0x13, 0x17, 0x20),
    tab_bar: rgb(0x0B, 0x0F, 0x14),
    breadcrumb: rgb(0x0B, 0x0F, 0x14),
    status_bar: rgb(0x17, 0x22, 0x34),
    card: rgb(0x16, 0x1B, 0x24),
    tile: rgb(0x1B, 0x22, 0x30),
    tile_hover: rgb(0x24, 0x30, 0x44),
    border: rgb(0x25, 0x30, 0x44),
    accent: rgb(0x8A, 0xB4, 0xF8),
    accent_deep: rgb(0x1A, 0x73, 0xE8),
    run: rgb(0x1A, 0x73, 0xE8),
    run_hover: rgb(0x2B, 0x85, 0xF0),
    text: rgb(0xE8, 0xEA, 0xED),
    text_muted: rgb(0x9A, 0xA0, 0xA6),
    text_dim: rgb(0x5F, 0x63, 0x68),
    grid_dot: rgb(0x1D, 0x26, 0x34),
    danger: rgb(0xF2, 0x8B, 0x82),
    warn: rgb(0xFD, 0xD6, 0x63),
    ok: rgb(0x81, 0xC9, 0x95),
};

/// Sleek monochrome graphite with a silver-blue accent.
static OBSIDIAN_GRAPHITE: ThemeColors = ThemeColors {
    background: rgb(0x11, 0x12, 0x14),
    activity_bar: rgb(0x11, 0x12, 0x14),
    sidebar: rgb(0x16, 0x17, 0x1A),
    editor: rgb(0x18, 0x19, 0x1C),
    tab_bar: rgb(0x10, 0x11, 0x13),
    breadcrumb: rgb(0x10, 0x11, 0x13),
    status_bar: rgb(0x19, 0x1A, 0x1E),
    card: rgb(0x1C, 0x1D, 0x21),
    tile: rgb(0x23, 0x24, 0x28),
    tile_hover: rgb(0x2B, 0x2D, 0x33),
    border: rgb(0x2E, 0x30, 0x37),
    accent: rgb(0xE2, 0xE8, 0xF0),
    accent_deep: rgb(0x47, 0x55, 0x69),
    run: rgb(0x47, 0x55, 0x69),
    run_hover: rgb(0x5A, 0x6B, 0x83),
    text: rgb(0xF1, 0xF5, 0xF9),
    text_muted: rgb(0x94, 0xA3, 0xB8),
    text_dim: rgb(0x64, 0x74, 0x8B),
    grid_dot: rgb(0x25, 0x27, 0x2C),
    danger: rgb(0xF8, 0x71, 0x71),
    warn: rgb(0xFB, 0xBF, 0x24),
    ok: rgb(0x4A, 0xDE, 0x80),
};

/// Deep forest night with a mint accent.
static EMERALD_NIGHT: ThemeColors = ThemeColors {
    background: rgb(0x0C, 0x14, 0x12),
    activity_bar: rgb(0x0C, 0x14, 0x12),
    sidebar: rgb(0x12, 0x1D, 0x1A),
    editor: rgb(0x10, 0x1A, 0x17),
    tab_bar: rgb(0x0B, 0x12, 0x10),
    breadcrumb: rgb(0x0B, 0x12, 0x10),
    status_bar: rgb(0x0E, 0x1A, 0x16),
    card: rgb(0x14, 0x20, 0x1D),
    tile: rgb(0x1A, 0x2A, 0x26),
    tile_hover: rgb(0x22, 0x35, 0x30),
    border: rgb(0x24, 0x38, 0x32),
    accent: rgb(0x34, 0xD3, 0x99),
    accent_deep: rgb(0x10, 0xB9, 0x81),
    run: rgb(0x10, 0xB9, 0x81),
    run_hover: rgb(0x34, 0xD3, 0x99),
    text: rgb(0xEC, 0xFD, 0xF5),
    text_muted: rgb(0x7F, 0xA7, 0x9A),
    text_dim: rgb(0x4E, 0x6B, 0x61),
    grid_dot: rgb(0x1B, 0x2B, 0x26),
    danger: rgb(0xF8, 0x71, 0x71),
    warn: rgb(0xFB, 0xBF, 0x24),
    ok: rgb(0x34, 0xD3, 0x99),
};

/// Index of the preset currently driving every accessor.
static ACTIVE: AtomicU8 = AtomicU8::new(0);

/// Switches the preset used by all palette accessors.
pub fn set_active(preset: ThemePreset) {
    let index = ThemePreset::ALL
        .iter()
        .position(|candidate| *candidate == preset)
        .unwrap_or(0) as u8;
    ACTIVE.store(index, Ordering::Relaxed);
}

/// Returns the preset currently driving the accessors.
pub fn active() -> ThemePreset {
    let index = ACTIVE.load(Ordering::Relaxed) as usize;
    *ThemePreset::ALL.get(index).unwrap_or(&ThemePreset::NodCodePurple)
}

fn colors() -> &'static ThemeColors {
    active().colors()
}

/// Window background and activity bar.
pub fn background() -> Color32 {
    colors().background
}
/// Activity bar rail.
pub fn activity_bar() -> Color32 {
    colors().activity_bar
}
/// Sidebar explorer surface.
pub fn sidebar() -> Color32 {
    colors().sidebar
}
/// Editor canvas.
pub fn editor() -> Color32 {
    colors().editor
}
/// Tab strip and document bar.
pub fn tab_bar() -> Color32 {
    colors().tab_bar
}
/// Breadcrumb strip.
pub fn breadcrumb() -> Color32 {
    colors().breadcrumb
}
/// Status bar surface.
pub fn status_bar() -> Color32 {
    colors().status_bar
}
/// Raised cards and popups.
pub fn card() -> Color32 {
    colors().card
}
/// Tiles, inputs and inactive widgets.
pub fn tile() -> Color32 {
    colors().tile
}
/// Hovered tile.
pub fn tile_hover() -> Color32 {
    colors().tile_hover
}
/// Soft structural border.
pub fn border() -> Color32 {
    colors().border
}
/// Light accent used for icons and labels.
pub fn accent() -> Color32 {
    colors().accent
}
/// Deep accent used for fills.
pub fn accent_deep() -> Color32 {
    colors().accent_deep
}
/// Run button fill.
pub fn run() -> Color32 {
    colors().run
}
/// Run button hover fill.
pub fn run_hover() -> Color32 {
    colors().run_hover
}
/// Primary text.
pub fn text() -> Color32 {
    colors().text
}
/// Secondary text.
pub fn text_muted() -> Color32 {
    colors().text_muted
}
/// Tertiary text.
pub fn text_dim() -> Color32 {
    colors().text_dim
}
/// Canvas grid dots.
pub fn grid_dot() -> Color32 {
    colors().grid_dot
}
/// Error color.
pub fn danger() -> Color32 {
    colors().danger
}
/// Warning color.
pub fn warn() -> Color32 {
    colors().warn
}
/// Success color.
pub fn ok() -> Color32 {
    colors().ok
}

/// Fluid squircle card corner radius.
pub const RADIUS_CARD: u8 = 18;
/// Tile, control and input corner radius.
pub const RADIUS_TILE: u8 = 14;
/// Popup card corner radius.
pub const RADIUS_POPUP: u8 = 16;
/// Fully rounded pill capsule radius.
pub const RADIUS_PILL: u8 = 255;
/// Activity bar width.
pub const ACTIVITY_WIDTH: f32 = 44.0;
/// Top document bar height.
pub const TITLE_BAR_HEIGHT: f32 = 38.0;

/// Fallback color for languages without a dedicated hue.
const LANGUAGE_OTHER: Color32 = Color32::from_rgb(0x71, 0x71, 0x7A);

/// Returns the accent color with a custom alpha.
pub fn accent_alpha(alpha: u8) -> Color32 {
    let accent = accent();
    Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), alpha)
}

/// Returns the color assigned to a language name.
pub fn language_color(language_name: &str) -> Color32 {
    match language_name {
        "Rust" => Color32::from_rgb(0xF7, 0x4C, 0x00),
        "C++" => Color32::from_rgb(0x5C, 0x9C, 0xF5),
        "C" => Color32::from_rgb(0xA8, 0xB9, 0xCC),
        "Go" => Color32::from_rgb(0x00, 0xAD, 0xD8),
        "Kotlin" => Color32::from_rgb(0xA9, 0x7B, 0xFF),
        "Basic" => Color32::from_rgb(0x34, 0xD3, 0x99),
        "Python" => Color32::from_rgb(0xFA, 0xCC, 0x15),
        "HTML" => Color32::from_rgb(0xFF, 0x6D, 0x3F),
        "CSS" => Color32::from_rgb(0x38, 0xBD, 0xF8),
        "JS" => Color32::from_rgb(0xF5, 0x9E, 0x0B),
        "TypeScript" => Color32::from_rgb(0x31, 0x78, 0xC6),
        "WebAssembly" => Color32::from_rgb(0x65, 0x4F, 0xF0),
        "Assembly" => Color32::from_rgb(0xEC, 0x48, 0x99),
        "Zig" => Color32::from_rgb(0xF7, 0xA4, 0x1D),
        "Lua" => Color32::from_rgb(0x3B, 0x82, 0xF6),
        "SQL" => Color32::from_rgb(0x14, 0xB8, 0xA6),
        "Shell" => Color32::from_rgb(0x22, 0xC5, 0x5E),
        "JSON" => Color32::from_rgb(0xC5, 0x8A, 0xF9),
        "Markdown" => Color32::from_rgb(0x8A, 0x85, 0xA3),
        _ => LANGUAGE_OTHER,
    }
}
