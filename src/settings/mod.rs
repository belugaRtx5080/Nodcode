// Persisted user settings and the multi-tab Settings control center.
//
// The Settings surface is a full-height two-column workspace view: a 240 px
// categorized navigation rail with an animated active pill and a full-height
// scrollable content pane. The facade in this file owns persistence and the
// shared state; the tab renderers live in `tabs`, `appearance`, `storage_tab`,
// `models_tab` and `stats_tab`.
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::modules::nod_harness::NodHarness;
use crate::modules::storage::{LanguageStat, StorageStats};
use crate::modules::telemetry::Telemetry;

pub mod appearance;
pub mod models_tab;
pub mod stats_tab;
pub mod storage_tab;
pub mod tabs;

pub use tabs::SettingsTab;

use storage_tab::CapsuleState;

/// One binary gigabyte.
pub const GB: u64 = 1_024 * 1_024 * 1_024;
/// One binary megabyte.
pub const MB: u64 = 1_024 * 1_024;

/// Smallest accepted quota (one mebibyte).
const MIN_LIMIT: u64 = MB;

/// Default corner roundness of the Settings chrome.
pub const CORNER: u8 = 20;

/// Top-level workspace experience chosen on first launch.
#[derive(Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AppMode {
    /// Zed-inspired distraction-free editor with instant scratchpad tabs.
    Classic,
    /// Complete multi-panel NodCode IDE.
    #[default]
    Full,
}

impl AppMode {
    /// Human readable label used by the status bar and the Settings pills.
    pub fn label(self) -> &'static str {
        match self {
            AppMode::Classic => "Classic",
            AppMode::Full => "NodCode Full",
        }
    }

    /// One-line description shown on the first-run onboarding card.
    pub fn tagline(self) -> &'static str {
        match self {
            AppMode::Classic => "Pure distraction-free code editor",
            AppMode::Full => "Complete multi-panel NodCode IDE",
        }
    }

    /// Feature highlights rendered on the onboarding card.
    pub fn highlights(self) -> &'static [&'static str] {
        match self {
            AppMode::Classic => &[
                "Instant untitled scratchpads",
                "Automatic language detection",
                "Pull-up bottom terminal",
                "No side panels, no agent chrome",
            ],
            AppMode::Full => &[
                "Architecture Canvas and Explorer",
                "NodBar, NodHarness and ASM X-Ray",
                "Analytics and browser telemetry",
                "Every panel in one workspace",
            ],
        }
    }
}

/// Result of one settings interaction.
#[derive(Clone, Copy, Debug, Default)]
pub struct SettingsOutcome {
    /// The user changed a persisted value.
    pub changed: bool,
    /// The user asked to close the settings surface.
    pub close: bool,
    /// The user asked to execute one plugin from the Plugins tab.
    pub run_plugin: Option<usize>,
}

/// Persisted settings for the NodCode workspace.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Maximum storage quota allocated to NodCode.
    pub storage_limit_bytes: u64,
    /// Enables the 280 Hz smooth animations across Settings.
    pub animations: bool,
    /// Active dark theme preset, persisted on disk.
    pub theme: crate::modules::theme::palette::ThemePreset,
    /// Corner roundness of the Settings chrome, in logical pixels.
    pub ui_roundness: f32,
    /// Expand NodBar automatically when an agent task starts.
    pub nod_bar_auto_expand: bool,
    /// Show the live decoding speed inside the collapsed NodBar pill.
    pub nod_bar_show_speed: bool,
    /// Floating debug performance HUD with RAM, CPU and per-core clocks.
    pub debug_hud: bool,
    /// Editor font size in logical pixels.
    pub editor_font_size: f32,
    /// Editor tab width in spaces.
    pub editor_tab_width: u8,
    /// Draw indent guides inside the editor gutter.
    pub indent_guides: bool,
    /// Show the editor minimap.
    pub minimap: bool,
    /// Insert closing brackets automatically while typing.
    pub auto_close_brackets: bool,
    /// Delay before an editor buffer is saved automatically, in milliseconds.
    pub autosave_delay_ms: u64,
    /// Run rustfmt / clang-format / gofmt before writing a save.
    pub format_on_save: bool,
    /// Active workspace experience persisted on disk.
    pub mode: AppMode,
    /// True once the first-run onboarding selector was resolved.
    pub onboarding_completed: bool,
    /// Default temperature applied to new local model profiles.
    pub default_temperature: f32,
    /// Default context window applied to new local model profiles.
    pub default_context_limit: u64,
    /// Default maximum output tokens applied to new local model profiles.
    pub default_max_tokens: u64,
    /// Default virtual input price per 1M tokens.
    pub default_input_price: f64,
    /// Default virtual cached-input price per 1M tokens.
    pub default_cached_price: f64,
    /// Default virtual output price per 1M tokens.
    pub default_output_price: f64,
    /// Transient capsule animation, never written to disk.
    #[serde(skip)]
    capsule: CapsuleState,
    /// Transient custom quota text typed in megabytes, never written to disk.
    #[serde(skip)]
    custom_quota: String,
    /// Transient navigation and tab state, never written to disk.
    #[serde(skip)]
    view: tabs::SettingsView,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            storage_limit_bytes: 10 * GB,
            animations: true,
            theme: crate::modules::theme::palette::ThemePreset::default(),
            ui_roundness: CORNER as f32,
            nod_bar_auto_expand: true,
            nod_bar_show_speed: true,
            debug_hud: false,
            editor_font_size: 13.0,
            editor_tab_width: 4,
            indent_guides: true,
            minimap: true,
            auto_close_brackets: true,
            autosave_delay_ms: 800,
            format_on_save: false,
            mode: AppMode::default(),
            onboarding_completed: false,
            default_temperature: 0.4,
            default_context_limit: 16_384,
            default_max_tokens: 4_096,
            default_input_price: 0.0,
            default_cached_price: 0.0,
            default_output_price: 0.0,
            capsule: CapsuleState::default(),
            custom_quota: (10 * GB / MB).to_string(),
            view: tabs::SettingsView::default(),
        }
    }
}

/// Applies the only hard limit: a quota is never smaller than one mebibyte.
fn with_min_limit(bytes: u64) -> u64 {
    bytes.max(MIN_LIMIT)
}

/// Parses a custom quota typed in megabytes, ignoring grouping spaces.
fn parse_quota_mb(text: &str) -> Option<u64> {
    let digits: String = text.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return None;
    }
    digits.parse::<u64>().ok()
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
        settings.storage_limit_bytes = with_min_limit(settings.storage_limit_bytes);
        settings.custom_quota = (settings.storage_limit_bytes / MB).to_string();
        settings.ui_roundness = settings.ui_roundness.clamp(8.0, 26.0);
        settings.editor_font_size = settings.editor_font_size.clamp(10.0, 24.0);
        if !matches!(settings.editor_tab_width, 2 | 4 | 8) {
            settings.editor_tab_width = 4;
        }
        settings.autosave_delay_ms = settings.autosave_delay_ms.min(10_000);
        settings.default_temperature = settings.default_temperature.clamp(0.0, 2.0);
        settings.default_context_limit =
            settings.default_context_limit.clamp(1_024, 131_072);
        settings.default_max_tokens = settings.default_max_tokens.clamp(64, 32_768);
        settings.default_input_price = settings.default_input_price.max(0.0);
        settings.default_cached_price = settings.default_cached_price.max(0.0);
        settings.default_output_price = settings.default_output_price.max(0.0);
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

    /// Opens the Settings center directly on one tab.
    pub fn open_tab(&mut self, tab: SettingsTab) {
        if self.view.tab != tab {
            self.view.tab = tab;
            self.view.content.restart_from(0.0);
        }
    }

    /// NodBar behavior toggles: (auto-expand on task run, show tok/s).
    pub fn nod_bar_prefs(&self) -> (bool, bool) {
        (self.nod_bar_auto_expand, self.nod_bar_show_speed)
    }

    /// Records the first-run experience choice and persists it.
    pub fn complete_onboarding(&mut self, mode: AppMode, root: &Path) {
        self.mode = mode;
        self.onboarding_completed = true;
        self.save(root);
    }

    /// Switches the workspace experience and persists the choice.
    pub fn switch_mode(&mut self, mode: AppMode, root: &Path) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.save(root);
    }

    /// Resolved corner radius for the Settings chrome.
    pub fn corner_radius(&self) -> u8 {
        self.ui_roundness.round().clamp(8.0, 26.0) as u8
    }

    /// Renders the complete multi-tab Settings control center.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        stats: &StorageStats,
        languages: &[LanguageStat],
        telemetry: &mut Telemetry,
        harness: &mut NodHarness,
        plugins: &mut crate::modules::plugin_host::PluginHost,
    ) -> SettingsOutcome {
        tabs::shell(ui, self, stats, languages, telemetry, harness, plugins)
    }

    /// Applies and validates one custom quota typed in megabytes.
    fn apply_custom_quota(&mut self) -> bool {
        self.custom_quota
            .retain(|c| c.is_ascii_digit() || c == ' ');
        let Some(mb) = parse_quota_mb(&self.custom_quota) else {
            return false;
        };
        let bytes = mb.max(1).saturating_mul(MB);
        if bytes == self.storage_limit_bytes {
            return false;
        }
        self.storage_limit_bytes = bytes;
        true
    }
}
