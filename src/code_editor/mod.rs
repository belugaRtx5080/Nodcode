// NodCode purple-black code editor: tabs, gutter, minimap, autocomplete.
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use egui::text::{CCursor, CCursorRange};
use egui::{
    Align2, Color32, Context, CornerRadius, FontId, Id, Order, Pos2, Rect, RichText, Sense,
    Stroke, StrokeKind, Vec2,
};

use crate::modules::animations::{self, spring_step, Transition, STIFFNESS};
use crate::modules::fmt_num::fmt_num;
use crate::modules::highlight;
use crate::modules::lsp_client::{self, LspClient};
use crate::modules::storage::Language;
use crate::modules::text_engine::RopeBuffer;
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::palette;

/// Squiggly underline for LSP errors.
const LSP_ERROR: Color32 = Color32::from_rgb(0xF8, 0x71, 0x71);
/// Squiggly underline for LSP warnings.
const LSP_WARNING: Color32 = Color32::from_rgb(0xFA, 0xCC, 0x15);

/// Active-line highlight.
fn active_line_fill() -> Color32 {
    palette::tile()
}

/// Classic Mode full-bleed canvas (`#181A1F` graphite).
fn classic_canvas() -> Color32 {
    Color32::from_rgb(0x18, 0x1A, 0x1F)
}

/// Classic Mode tab-bar surface (`#14161A`).
fn classic_tab_bar() -> Color32 {
    Color32::from_rgb(0x14, 0x16, 0x1A)
}

/// Sentinel path of the in-memory untitled scratchpad tab.
const UNTITLED_PATH: &str = "untitled";

/// Minimap track.
fn minimap_bg() -> Color32 {
    palette::editor()
}

/// Autocomplete popup fill.
fn popup_bg() -> Color32 {
    palette::card()
}
/// Autocomplete popup border.
fn popup_border() -> Color32 {
    palette::border()
}
/// Popup width.
const POPUP_WIDTH: f32 = 238.0;
/// Height of one suggestion row.
const POPUP_ROW: f32 = 22.0;
/// Popup vertical padding.
const POPUP_PAD: f32 = 5.0;
/// Maximum number of suggestions.
const COMPLETION_LIMIT: usize = 8;

/// Run button edge length.
const RUN_SIZE: f32 = 44.0;
/// Run button corner radius.
const RUN_RADIUS: u8 = palette::RADIUS_TILE;
/// Gap between the run button and the minimap.
const RUN_MARGIN: f32 = 14.0;

/// Tab strip height.
const TAB_HEIGHT: f32 = 36.0;
/// Breadcrumb strip height.
const CRUMB_HEIGHT: f32 = 24.0;
/// Status bar height.
const STATUS_HEIGHT: f32 = 22.0;
/// Subtle, interactive minimap width.
const MINIMAP_WIDTH: f32 = 68.0;
/// Height of the animated tab indicator.
const TAB_INDICATOR_HEIGHT: f32 = 2.0;

/// Bottom-right anchor for the run button, sitting left of the minimap.
fn run_button_rect(editor_rect: Rect) -> Rect {
    let right = editor_rect.right() - MINIMAP_WIDTH - RUN_MARGIN;
    Rect::from_min_size(
        Pos2::new(
            right - RUN_SIZE,
            editor_rect.bottom() - RUN_SIZE - RUN_MARGIN,
        ),
        Vec2::new(RUN_SIZE, RUN_SIZE),
    )
}

/// A compact square icon pill used in the tab strip.
fn action_pill(
    ui: &egui::Ui,
    rect: Rect,
    id: Id,
    icon: Icon,
    label: &str,
) -> egui::Response {
    let response = ui.interact(rect, id, Sense::click());
    let fill = if response.hovered() {
        palette::tile_hover()
    } else {
        palette::tile()
    };
    let color = if response.hovered() {
        palette::text()
    } else {
        palette::text_muted()
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(palette::RADIUS_TILE), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(palette::RADIUS_TILE),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );
    icons::paint(
        ui.painter(),
        Pos2::new(rect.left() + 12.0, rect.center().y),
        11.0,
        color,
        icon,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 21.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(10.0),
        color,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

/// Small vector-only tool button used by the floating find bar.
fn icon_tool(ui: &mut egui::Ui, icon: Icon, size: Vec2, hover_text: &str) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(
            rect,
            CornerRadius::same(palette::RADIUS_TILE),
            palette::tile_hover(),
        );
    }
    icons::paint(
        ui.painter(),
        rect.center(),
        9.0,
        if response.hovered() {
            palette::text()
        } else {
            palette::text_muted()
        },
        icon,
    );
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.on_hover_text(hover_text)
}

fn abbreviate(name: &str, max: usize) -> String {
    let count = name.chars().count();
    if count <= max {
        return name.to_owned();
    }
    let mut short: String = name.chars().take(max.saturating_sub(3)).collect();
    short.push_str("...");
    short
}

fn char_at(text: &str, index: usize) -> Option<char> {
    text.get(index..)?.chars().next()
}

/// Indentation blocks and trailing-brace flag for one line, read from the rope.
fn line_meta(rope: &RopeBuffer, line: usize) -> (u16, bool) {
    match rope.line_text(line) {
        Some(text) => {
            let spaces = text.chars().take_while(|c| *c == ' ').count();
            ((spaces / 4) as u16, text.trim_end().ends_with('{'))
        }
        None => (0, false),
    }
}

fn identifier_prefix(text: &str, cursor: usize, language: Language) -> (usize, String) {
    let chars: Vec<char> = text.chars().collect();
    let cursor = cursor.min(chars.len());
    let mut start = cursor;
    while start > 0 {
        let c = chars[start - 1];
        let allowed = c.is_alphanumeric()
            || c == '_'
            || c == '$'
            || c == '-'
            || (language == Language::WebAssembly && c == '.');
        if allowed {
            start -= 1;
        } else {
            break;
        }
    }
    // Zig builtins carry an `@` sigil that belongs to the completion itself.
    if language == Language::Zig && start > 0 && chars[start - 1] == '@' {
        start -= 1;
    }
    (start, chars[start..cursor].iter().collect())
}

/// Identifiers already present in the buffer, with a call-site flag.
fn file_identifiers(text: &str) -> Vec<(String, bool)> {
    let mut found = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    let mut i = 0usize;
    while i < text.len() && found.len() < 160 {
        let Some(c) = char_at(text, i) else {
            break;
        };
        if c.is_alphabetic() || c == '_' || c == '$' {
            let mut end = i + c.len_utf8();
            while let Some(next) = char_at(text, end) {
                if next.is_alphanumeric() || next == '_' || next == '$' {
                    end += next.len_utf8();
                } else {
                    break;
                }
            }
            let word = &text[i..end];
            if word.chars().count() >= 2 && seen.insert(word.to_owned()) {
                let mut k = end;
                while let Some(next) = char_at(text, k) {
                    if next.is_whitespace() {
                        k += next.len_utf8();
                    } else {
                        break;
                    }
                }
                found.push((word.to_owned(), char_at(text, k) == Some('(')));
            }
            i = end;
        } else {
            i += c.len_utf8();
        }
    }
    found
}

/// Per-tab buffer so switching tabs keeps unsaved edits.
#[derive(Clone)]
struct Buffer {
    text: String,
    language: Language,
    dirty: bool,
}

/// Contents captured by one successful save, used by telemetry.
pub struct SavedFile {
    pub path: PathBuf,
    pub previous: String,
    pub current: String,
}

/// Actions requested by the editor UI.
#[derive(Default)]
pub struct EditorAction {
    pub run: bool,
    pub bench: bool,
    pub close: bool,
    pub terminal: bool,
    /// The user asked to flip between Classic and NodCode Full.
    pub toggle_mode: bool,
    /// Go-to-definition target in another file, opened by the app.
    pub definition: Option<(PathBuf, usize)>,
}

/// Actions requested by the empty-editor watermark.
#[derive(Default)]
pub struct EmptyAction {
    pub new_file: bool,
    pub new_folder: bool,
    pub open_canvas: bool,
}

/// Right-hand pane of the split-view workspace.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum SplitMode {
    /// The editor owns the full workspace width.
    #[default]
    Single,
    /// The editor sits beside the embedded Localhost Preview.
    Preview,
    /// The editor sits beside the Architecture Canvas.
    Canvas,
    /// The editor sits beside the Compiler X-Ray pane.
    Xray,
}

impl SplitMode {
    /// True when a right-hand pane is visible.
    pub fn is_split(self) -> bool {
        !matches!(self, SplitMode::Single)
    }

    /// Segment label in the tab-strip toggle.
    fn label(self) -> &'static str {
        match self {
            SplitMode::Single => "Single",
            SplitMode::Preview => "Split Preview",
            SplitMode::Canvas => "Split Canvas",
            SplitMode::Xray => "Split X-Ray",
        }
    }
}

/// Width of each segment in the split-view toggle, in order.
const SPLIT_SEGMENTS: [(SplitMode, f32); 4] = [
    (SplitMode::Single, 58.0),
    (SplitMode::Preview, 92.0),
    (SplitMode::Canvas, 88.0),
    (SplitMode::Xray, 82.0),
];
/// Height of the segmented toggle.
const SPLIT_TOGGLE_HEIGHT: f32 = 22.0;
/// Inner padding of the segmented toggle capsule.
const SPLIT_TOGGLE_PAD: f32 = 2.0;

/// Suggestion badge kind.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CompletionKind {
    Keyword,
    Function,
    Tag,
    Property,
    Identifier,
    Snippet,
}

impl CompletionKind {
    fn badge(self) -> &'static str {
        match self {
            CompletionKind::Keyword => "kw",
            CompletionKind::Function => "fn",
            CompletionKind::Tag => "tag",
            CompletionKind::Property => "prop",
            CompletionKind::Identifier => "id",
            CompletionKind::Snippet => "snip",
        }
    }

    fn color(self) -> Color32 {
        match self {
            CompletionKind::Keyword => highlight::KEYWORD,
            CompletionKind::Function => highlight::FUNCTION_CALL,
            CompletionKind::Tag => highlight::TAG,
            CompletionKind::Property => highlight::PROPERTY,
            CompletionKind::Identifier => palette::text_muted(),
            CompletionKind::Snippet => highlight::FUNCTION,
        }
    }
}

#[derive(Clone)]
struct Completion {
    label: String,
    kind: CompletionKind,
}

struct CompletionState {
    open: bool,
    items: Vec<Completion>,
    selected: usize,
    prefix_start: usize,
    fade: Transition,
}

impl Default for CompletionState {
    fn default() -> Self {
        Self {
            open: false,
            items: Vec::new(),
            selected: 0,
            prefix_start: 0,
            fade: Transition::new(0.0, 30.0),
        }
    }
}

fn push_completion(
    items: &mut Vec<Completion>,
    seen: &mut HashSet<String>,
    label: &str,
    kind: CompletionKind,
    needle: &str,
    show_all: bool,
) {
    if items.len() >= COMPLETION_LIMIT || label.is_empty() {
        return;
    }
    if !show_all && !label.to_ascii_lowercase().starts_with(needle) {
        return;
    }
    if seen.insert(label.to_ascii_lowercase()) {
        items.push(Completion {
            label: label.to_owned(),
            kind,
        });
    }
}

fn with_alpha(color: Color32, value: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), value)
}

/// Editor state for the currently opened file.
pub struct CodeEditor {
    pub path: Option<PathBuf>,
    pub text: String,
    /// Rope-backed engine that owns insert/remove, line slicing and history.
    rope: RopeBuffer,
    pub language: Language,
    pub dirty: bool,
    /// True while the active tab is the in-memory untitled scratchpad.
    pub untitled: bool,
    /// Ultra-clean Classic Mode skin: graphite canvas and minimal chrome.
    classic: bool,
    pub error: Option<String>,
    /// Every file currently open in the tab strip.
    pub open_tabs: Vec<PathBuf>,
    buffers: HashMap<PathBuf, Buffer>,
    /// Clears the stored text cursor the next time the editor is shown.
    reset_cursor: bool,
    /// Line the cursor must jump to on the next frame (1-based).
    pending_goto: Option<usize>,
    find_open: bool,
    find_query: String,
    find_active: usize,
    find_matches: Vec<(usize, usize)>,
    find_dirty: bool,
    scroll_offset: f32,
    scroll_target: Option<f32>,
    minimap_cache: Option<(usize, Language, Vec<Vec<(f32, f32, Color32)>>)>,
    minimap_dirty: bool,
    valid: bool,
    /// Animated x position of the active tab indicator.
    tab_indicator_x: f32,
    /// Animated width of the active tab indicator.
    tab_indicator_w: f32,
    tab_velocity_x: f32,
    tab_velocity_w: f32,
    completion: CompletionState,
    completion_dirty: bool,
    completion_force: bool,
    completion_suppress: bool,
    completion_cursor: usize,
    caret_screen: Option<Pos2>,
    /// Cursor line (1-based) of the last rendered frame, shared with X-Ray.
    cursor_line: usize,
    /// Last successful save, drained by the app to record telemetry.
    pending_save: Option<SavedFile>,
    /// Active right-hand pane of the split-view workspace.
    split_mode: SplitMode,
    /// Animated x position of the split-toggle indicator.
    split_indicator_x: f32,
    /// Animated width of the split-toggle indicator.
    split_indicator_w: f32,
    split_velocity_x: f32,
    split_velocity_w: f32,
    /// Background LSP session: diagnostics, hover, go-to-definition.
    lsp: LspClient,
    /// Position of the last hover request, so the tooltip only shows matches.
    hover_position: Option<lsp_client::Position>,
    /// Run rustfmt / clang-format / gofmt before writing a save.
    format_on_save: bool,
    /// Text queued by the touch symbol bar, inserted at the live cursor.
    pending_insert: Option<String>,
}

impl Default for CodeEditor {
    fn default() -> Self {
        Self {
            path: None,
            text: String::new(),
            rope: RopeBuffer::default(),
            language: Language::Other,
            dirty: false,
            untitled: false,
            classic: false,
            error: None,
            open_tabs: Vec::new(),
            buffers: HashMap::new(),
            reset_cursor: false,
            pending_goto: None,
            find_open: false,
            find_query: String::new(),
            find_active: 0,
            find_matches: Vec::new(),
            find_dirty: false,
            scroll_offset: 0.0,
            scroll_target: None,
            minimap_cache: None,
            minimap_dirty: true,
            valid: true,
            tab_indicator_x: 0.0,
            tab_indicator_w: 0.0,
            tab_velocity_x: 0.0,
            tab_velocity_w: 0.0,
            completion: CompletionState::default(),
            completion_dirty: false,
            completion_force: false,
            completion_suppress: false,
            completion_cursor: 0,
            caret_screen: None,
            cursor_line: 1,
            pending_save: None,
            split_mode: SplitMode::Single,
            split_indicator_x: 0.0,
            split_indicator_w: 0.0,
            split_velocity_x: 0.0,
            split_velocity_w: 0.0,
            lsp: LspClient::default(),
            hover_position: None,
            format_on_save: false,
            pending_insert: None,
        }
    }
}

impl CodeEditor {
    /// True while the active tab is the in-memory untitled scratchpad.
    pub fn is_untitled(&self) -> bool {
        self.untitled
    }

    /// Switches the editor between the Classic graphite skin and the full skin.
    pub fn set_classic(&mut self, classic: bool) {
        if self.classic != classic {
            self.classic = classic;
            self.minimap_dirty = true;
        }
    }

    /// Canvas fill: graphite in Classic Mode, theme editor surface otherwise.
    fn canvas_color(&self) -> Color32 {
        if self.classic {
            classic_canvas()
        } else {
            palette::editor()
        }
    }

    /// Tab-bar fill: `#14161A` in Classic Mode, theme tab bar otherwise.
    fn tab_bar_color(&self) -> Color32 {
        if self.classic {
            classic_tab_bar()
        } else {
            palette::tab_bar()
        }
    }

    /// Status-bar fill: graphite in Classic Mode, theme status bar otherwise.
    fn status_color(&self) -> Color32 {
        if self.classic {
            classic_tab_bar()
        } else {
            palette::status_bar()
        }
    }

    /// True when the active buffer has no extension yet, so content detection
    /// owns the highlighter language.
    fn should_detect_language(&self) -> bool {
        self.untitled
            || self
                .path
                .as_ref()
                .map_or(true, |path| path.extension().is_none())
    }

    /// Opens the in-memory untitled scratchpad with no filename prompt.
    ///
    /// Existing scratch content is preserved, so `Ctrl+N` never discards an
    /// unfinished buffer. Language detection seeds the highlighter immediately.
    pub fn open_untitled(&mut self) {
        if self.untitled {
            return;
        }
        self.stash();
        let path = PathBuf::from(UNTITLED_PATH);
        let buffer = self
            .buffers
            .get(&path)
            .cloned()
            .unwrap_or_else(|| Buffer {
                text: String::new(),
                language: Language::Other,
                dirty: false,
            });
        if !self.open_tabs.contains(&path) {
            self.open_tabs.push(path.clone());
        }
        self.path = Some(path);
        self.untitled = true;
        self.apply_buffer(buffer);
        if !self.text.is_empty() {
            self.language = Language::detect_from_content(&self.text);
            self.sync_active_buffer();
        }
        self.reset_cursor = true;
    }

    /// Opens a file and loads its contents, or activates an open tab.
    pub fn open(&mut self, path: &Path) -> Result<(), String> {
        let path = path.to_path_buf();
        if self.path.as_deref() == Some(path.as_path()) {
            return Ok(());
        }
        self.stash();

        if let Some(buffer) = self.buffers.get(&path).cloned() {
            if !self.open_tabs.contains(&path) {
                self.open_tabs.push(path.clone());
            }
            self.path = Some(path);
            self.apply_buffer(buffer);
            return Ok(());
        }

        match RopeBuffer::from_file(&path) {
            Ok(rope) => {
                let text = rope.to_string();
                let language = Language::from_path(&path);
                let buffer = Buffer {
                    text: text.clone(),
                    language,
                    dirty: false,
                };
                self.buffers.insert(path.clone(), buffer);
                if !self.open_tabs.contains(&path) {
                    self.open_tabs.push(path.clone());
                }
                self.path = Some(path);
                self.text = text;
                self.rope = rope;
                self.language = language;
                self.dirty = false;
                self.untitled = false;
                self.error = None;
                self.reset_cursor = true;
                self.find_dirty = true;
                self.find_active = 0;
                self.minimap_dirty = true;
                self.valid = highlight::balanced(&self.text);
                self.scroll_offset = 0.0;
                self.scroll_target = Some(0.0);
                self.clear_completion();
                Ok(())
            }
            Err(error) => {
                self.error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Reloads one file from disk after an external change, or drops a deleted one.
    ///
    /// Used by the NodHarness rollback: when an AI edit is undone on disk the
    /// open buffer must show the restored bytes without losing other tabs.
    pub fn reload_from_disk(&mut self, path: &Path) {
        let active = self.path.as_deref() == Some(path);
        let in_tabs = self.open_tabs.iter().any(|tab| tab == path);
        self.buffers.remove(path);
        if !path.is_file() {
            self.open_tabs.retain(|tab| tab != path);
            if active {
                self.path = None;
                self.untitled = false;
                self.text.clear();
                self.dirty = false;
                self.error = None;
                self.reset_cursor = true;
                self.minimap_dirty = true;
            }
            return;
        }
        if !active && !in_tabs {
            return;
        }
        let Ok(rope) = RopeBuffer::from_file(path) else {
            return;
        };
        let text = rope.to_string();
        let language = Language::from_path(path);
        self.buffers.insert(
            path.to_path_buf(),
            Buffer {
                text: text.clone(),
                language,
                dirty: false,
            },
        );
        if active {
            self.text = text;
            self.rope = rope;
            self.language = language;
            self.dirty = false;
            self.untitled = false;
            self.error = None;
            self.reset_cursor = true;
            self.find_dirty = true;
            self.minimap_dirty = true;
            self.valid = highlight::balanced(&self.text);
        }
    }

    /// Saves the current buffer.
    pub fn save(&mut self) -> Result<(), String> {
        if self.untitled {
            return self.save_untitled();
        }
        let Some(path) = self.path.clone() else {
            let error = "No file is open".to_owned();
            self.error = Some(error.clone());
            return Err(error);
        };
        // Formatting happens before the snapshot and the write so telemetry
        // records the exact bytes that reach the disk.
        if self.format_on_save {
            let _ = self.format_buffer();
        }
        // Capture the previous saved snapshot before the write so telemetry can
        // build the unified diff and the line/byte deltas.
        let previous = std::fs::read_to_string(&path).unwrap_or_default();
        match std::fs::write(&path, &self.text) {
            Ok(()) => {
                self.dirty = false;
                self.error = None;
                if let Some(buffer) = self.buffers.get_mut(&path) {
                    buffer.text = self.text.clone();
                    buffer.language = self.language;
                    buffer.dirty = false;
                }
                self.pending_save = Some(SavedFile {
                    path,
                    previous,
                    current: self.text.clone(),
                });
                Ok(())
            }
            Err(error) => {
                let message = format!("Could not save {}: {error}", path.display());
                self.error = Some(message.clone());
                Err(message)
            }
        }
    }

    /// Takes the last successful save so the app can record its telemetry.
    pub fn take_saved(&mut self) -> Option<SavedFile> {
        self.pending_save.take()
    }

    /// Enables or disables formatter execution before every save.
    pub fn set_format_on_save(&mut self, enabled: bool) {
        self.format_on_save = enabled;
    }

    /// Queues text from the touch symbol bar for insertion at the live cursor.
    pub fn request_insert(&mut self, text: &str) {
        if !text.is_empty() {
            self.pending_insert = Some(text.to_owned());
        }
    }

    /// Formats the active buffer through the language's native formatter.
    pub fn format_now(&mut self) -> Result<(), String> {
        self.format_buffer().map(|_| ())
    }

    /// Runs rustfmt / clang-format / gofmt over the buffer, returning whether
    /// the document changed. Missing formatters are a silent no-op.
    fn format_buffer(&mut self) -> Result<bool, String> {
        if !cfg!(all(target_os = "linux", target_arch = "x86_64")) || self.untitled {
            return Ok(false);
        }
        let Some(path) = self.path.clone() else {
            return Ok(false);
        };
        let Some((program, args)) = formatter_for(&path) else {
            return Ok(false);
        };
        if !command_exists(program) {
            return Ok(false);
        }
        let mut child = match Command::new(program)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(_) => return Ok(false),
        };
        let source = self.text.clone();
        let stdin = child.stdin.take();
        let writer = std::thread::spawn(move || {
            if let Some(mut pipe) = stdin {
                let _ = pipe.write_all(source.as_bytes());
            }
        });
        let output = child
            .wait_with_output()
            .map_err(|error| format!("{program} failed: {error}"))?;
        let _ = writer.join();
        if !output.status.success() {
            return Ok(false);
        }
        let formatted = String::from_utf8(output.stdout)
            .map_err(|_| format!("{program} emitted invalid UTF-8"))?;
        if formatted.is_empty() || formatted == self.text {
            return Ok(false);
        }
        let line = self.current_line().max(1);
        self.set_text(formatted);
        self.pending_goto = Some(line.min(self.rope.line_count().max(1)));
        Ok(true)
    }

    /// Saves the untitled scratchpad through the native save dialog, pre-filled
    /// with the extension of the auto-detected language.
    fn save_untitled(&mut self) -> Result<(), String> {
        let language = Language::detect_from_content(&self.text);
        let default_name = format!("untitled.{}", language.suggested_extension());
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .save_file()
        else {
            return Ok(());
        };
        match std::fs::write(&path, &self.text) {
            Ok(()) => {
                let old = self.path.take();
                if let Some(old) = old {
                    self.open_tabs.retain(|tab| tab != &old);
                    self.buffers.remove(&old);
                }
                self.untitled = false;
                self.language = Language::from_path(&path);
                self.dirty = false;
                self.error = None;
                self.buffers.insert(
                    path.clone(),
                    Buffer {
                        text: self.text.clone(),
                        language: self.language,
                        dirty: false,
                    },
                );
                if !self.open_tabs.contains(&path) {
                    self.open_tabs.push(path.clone());
                }
                self.pending_save = Some(SavedFile {
                    path: path.clone(),
                    previous: String::new(),
                    current: self.text.clone(),
                });
                self.path = Some(path);
                Ok(())
            }
            Err(error) => {
                let message = format!("Could not save {}: {error}", path.display());
                self.error = Some(message.clone());
                Err(message)
            }
        }
    }

    /// Replaces the whole buffer through the rope engine.
    ///
    /// External agents (NodHarness tools) use this instead of assigning the
    /// text field, so the rope and the undo history stay in sync.
    pub fn set_text(&mut self, text: String) {
        self.rope.sync_from_str(&text);
        self.text = text;
        self.mark_changed();
    }

    /// Appends text at the end of the buffer through the rope engine.
    pub fn append_text(&mut self, text: &str) {
        let end = self.text.len();
        self.rope.insert(end, text);
        self.text.push_str(text);
        self.mark_changed();
    }

    /// Shared dirty-state bookkeeping for programmatic buffer writes.
    fn mark_changed(&mut self) {
        self.dirty = true;
        self.find_dirty = true;
        self.minimap_dirty = true;
        self.valid = highlight::balanced(&self.text);
        self.sync_active_buffer();
    }

    /// Applies one undo or redo step from the rope history.
    fn apply_history(&mut self, ctx: &Context, text_id: Id, undo: bool) -> Option<usize> {
        let byte = if undo { self.rope.undo() } else { self.rope.redo() }?;
        self.text = self.rope.to_string();
        let cursor = self.rope.byte_to_char(byte);
        let mut state = egui::text_edit::TextEditState::load(ctx, text_id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(cursor))));
        state.clone().store(ctx, text_id);
        self.dirty = true;
        self.find_dirty = true;
        self.minimap_dirty = true;
        self.valid = highlight::balanced(&self.text);
        self.sync_active_buffer();
        self.clear_completion();
        self.completion_dirty = false;
        ctx.request_repaint();
        Some(cursor)
    }

    /// True when a file is loaded.
    pub fn is_open(&self) -> bool {
        self.path.is_some()
    }

    /// Active right-hand pane of the split-view workspace.
    pub fn split_mode(&self) -> SplitMode {
        self.split_mode
    }

    /// Switches the split-view mode from outside the editor.
    pub fn set_split_mode(&mut self, mode: SplitMode) {
        self.split_mode = mode;
    }

    /// Moves the cursor to a 1-based line on the next frame.
    pub fn goto_line(&mut self, line: usize) {
        self.pending_goto = Some(line.max(1));
    }

    /// Cursor line (1-based) of the last rendered frame.
    pub fn current_line(&self) -> usize {
        self.cursor_line.max(1)
    }

    /// Converts a byte offset into a UTF-16 LSP position.
    fn lsp_position(&self, byte: usize) -> lsp_client::Position {
        let (line, column) = self
            .rope
            .byte_to_line_col(byte.min(self.rope.len_bytes()));
        let character = self
            .rope
            .line_text(line.saturating_sub(1))
            .map(|text| {
                text.chars()
                    .take(column.saturating_sub(1))
                    .map(|c| c.len_utf16())
                    .sum::<usize>()
            })
            .unwrap_or(0);
        lsp_client::Position {
            line: line.saturating_sub(1) as u32,
            character: character as u32,
        }
    }

    /// Closes every tab.
    pub fn close(&mut self) {
        self.path = None;
        self.text.clear();
        self.rope = RopeBuffer::default();
        self.language = Language::Other;
        self.dirty = false;
        self.untitled = false;
        self.error = None;
        self.open_tabs.clear();
        self.buffers.clear();
        self.reset_cursor = true;
        self.pending_goto = None;
        self.find_open = false;
        self.find_matches.clear();
        self.find_query.clear();
        self.find_active = 0;
        self.minimap_cache = None;
        self.minimap_dirty = true;
        self.scroll_offset = 0.0;
        self.scroll_target = None;
        self.valid = true;
        self.tab_indicator_x = 0.0;
        self.tab_indicator_w = 0.0;
        self.tab_velocity_x = 0.0;
        self.tab_velocity_w = 0.0;
        self.clear_completion();
        self.caret_screen = None;
        self.split_mode = SplitMode::Single;
        self.split_indicator_x = 0.0;
        self.split_indicator_w = 0.0;
        self.split_velocity_x = 0.0;
        self.split_velocity_w = 0.0;
        self.lsp = LspClient::default();
        self.hover_position = None;
    }

    /// Title shown in the tab strip when no path is available.
    pub fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Untitled".to_owned())
    }

    fn apply_buffer(&mut self, buffer: Buffer) {
        self.text = buffer.text;
        self.rope = RopeBuffer::new(&self.text);
        self.language = buffer.language;
        self.dirty = buffer.dirty;
        self.error = None;
        self.reset_cursor = true;
        self.find_dirty = true;
        self.minimap_dirty = true;
        self.valid = highlight::balanced(&self.text);
        self.scroll_offset = 0.0;
        self.scroll_target = Some(0.0);
        self.clear_completion();
    }

    fn stash(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        if let Some(buffer) = self.buffers.get_mut(&path) {
            buffer.text = self.text.clone();
            buffer.language = self.language;
            buffer.dirty = self.dirty;
        }
    }

    fn sync_active_buffer(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        if let Some(buffer) = self.buffers.get_mut(&path) {
            buffer.text = self.text.clone();
            buffer.language = self.language;
            buffer.dirty = self.dirty;
        }
    }

    fn activate(&mut self, path: PathBuf) {
        if self.path.as_ref() == Some(&path) {
            return;
        }
        self.stash();
        if let Some(buffer) = self.buffers.get(&path).cloned() {
            self.untitled = path == PathBuf::from(UNTITLED_PATH);
            self.path = Some(path);
            self.apply_buffer(buffer);
        }
    }

    fn close_tab(&mut self, path: &Path) {
        self.stash();
        self.buffers.remove(path);
        self.open_tabs.retain(|open| open != path);
        if self.path.as_deref() == Some(path) {
            if let Some(next) = self.open_tabs.last().cloned() {
                if let Some(buffer) = self.buffers.get(&next).cloned() {
                    self.untitled = next == PathBuf::from(UNTITLED_PATH);
                    self.path = Some(next);
                    self.apply_buffer(buffer);
                }
            } else {
                self.close();
            }
        }
    }

    fn breadcrumb(&self) -> Vec<String> {
        let mut parts = vec!["project".to_owned()];
        let Some(path) = &self.path else {
            return parts;
        };
        let mut components: Vec<String> = path
            .iter()
            .filter_map(|component| {
                let name = component.to_string_lossy();
                if name.is_empty() || name == "/" {
                    None
                } else {
                    Some(name.into_owned())
                }
            })
            .collect();
        let start = components.len().saturating_sub(2);
        parts.extend(components.drain(start..));
        parts
    }

    fn refresh_find(&mut self) {
        self.find_matches = if self.find_query.is_empty() {
            Vec::new()
        } else {
            highlight::find_matches(&self.text, &self.find_query, true)
        };
        if self.find_matches.is_empty() {
            self.find_active = 0;
        } else {
            self.find_active = self.find_active.min(self.find_matches.len() - 1);
        }
        self.find_dirty = false;
    }

    fn toggle_find(&mut self, ctx: &Context, text_id: Id, find_id: Id) {
        self.find_open = !self.find_open;
        if self.find_open {
            self.find_dirty = true;
            self.find_active = 0;
            ctx.memory_mut(|memory| memory.request_focus(find_id));
        } else {
            ctx.memory_mut(|memory| memory.request_focus(text_id));
        }
    }

    fn jump_match(&mut self, step: i32, ctx: &Context, text_id: Id, find_id: Id, row_height: f32) {
        if self.find_matches.is_empty() {
            return;
        }
        let len = self.find_matches.len() as i32;
        let next = (self.find_active as i32 + step).rem_euclid(len);
        self.find_active = next as usize;
        let start = self.find_matches[self.find_active].0;
        let char_index = highlight::char_index_of_byte(&self.text, start);
        let mut state = egui::text_edit::TextEditState::load(ctx, text_id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(char_index))));
        state.clone().store(ctx, text_id);
        let (line, _) = highlight::line_of_offset(&self.text, char_index);
        self.scroll_target = Some(line.saturating_sub(1) as f32 * row_height);
        ctx.memory_mut(|memory| memory.request_focus(find_id));
        ctx.request_repaint();
    }

    fn clear_completion(&mut self) {
        self.completion.open = false;
        self.completion.items.clear();
        self.completion.selected = 0;
        self.completion.prefix_start = 0;
        self.completion_suppress = false;
    }

    fn build_completions(&self, prefix: &str, show_all: bool) -> Vec<Completion> {
        let needle = prefix.to_ascii_lowercase();
        let mut items = Vec::with_capacity(COMPLETION_LIMIT);
        let mut seen: HashSet<String> = HashSet::new();

        match self.language {
            Language::Html => {
                for label in highlight::HTML_TAGS.iter().copied() {
                    push_completion(
                        &mut items,
                        &mut seen,
                        label,
                        CompletionKind::Tag,
                        &needle,
                        show_all,
                    );
                }
                for label in highlight::snippet_completions(Language::Html).iter().copied() {
                    push_completion(
                        &mut items,
                        &mut seen,
                        label,
                        CompletionKind::Snippet,
                        &needle,
                        show_all,
                    );
                }
            }
            Language::Css => {
                for label in highlight::CSS_PROPERTIES.iter().copied() {
                    push_completion(
                        &mut items,
                        &mut seen,
                        label,
                        CompletionKind::Property,
                        &needle,
                        show_all,
                    );
                }
                for label in highlight::CSS_AT_RULES.iter().copied() {
                    push_completion(
                        &mut items,
                        &mut seen,
                        label,
                        CompletionKind::Keyword,
                        &needle,
                        show_all,
                    );
                }
                for label in highlight::snippet_completions(Language::Css).iter().copied() {
                    push_completion(
                        &mut items,
                        &mut seen,
                        label,
                        CompletionKind::Snippet,
                        &needle,
                        show_all,
                    );
                }
            }
            other => {
                for label in highlight::keyword_completions(other).iter().copied() {
                    push_completion(
                        &mut items,
                        &mut seen,
                        label,
                        CompletionKind::Keyword,
                        &needle,
                        show_all,
                    );
                }
                for label in highlight::snippet_completions(other).iter().copied() {
                    push_completion(
                        &mut items,
                        &mut seen,
                        label,
                        CompletionKind::Snippet,
                        &needle,
                        show_all,
                    );
                }
            }
        }

        for (word, is_call) in file_identifiers(&self.text) {
            let kind = if is_call {
                CompletionKind::Function
            } else {
                CompletionKind::Identifier
            };
            push_completion(&mut items, &mut seen, &word, kind, &needle, show_all);
        }

        items
    }

    /// Recomputes the popup for the word that ends at `cursor`.
    fn recompute_completion(&mut self, cursor: usize, force: bool) {
        if !highlight::is_code_position(&self.text, cursor, self.language) {
            self.clear_completion();
            return;
        }
        let (start, prefix) = identifier_prefix(&self.text, cursor, self.language);
        let count = prefix.chars().count();
        let starts_like_identifier = prefix.chars().next().map_or(false, |c| {
            c.is_alphabetic() || c == '_' || c == '-' || c == '@' || c == '$'
        });
        if !force && (count < 2 || !starts_like_identifier) {
            self.clear_completion();
            return;
        }

        let items = self.build_completions(&prefix, force && count == 0);
        if items.is_empty() {
            self.clear_completion();
            return;
        }
        self.completion.selected = self.completion.selected.min(items.len() - 1);
        self.completion.items = items;
        self.completion.prefix_start = start;
        self.completion.open = true;
        self.completion_cursor = cursor;
    }

    /// Replaces the typed prefix with the selected suggestion.
    fn accept_completion(&mut self, ctx: &Context, text_id: Id) -> Option<usize> {
        let Some(item) = self.completion.items.get(self.completion.selected).cloned() else {
            self.clear_completion();
            return None;
        };
        let start = self.completion.prefix_start;
        let cursor = self.completion_cursor.min(self.rope.len_chars());
        if start > cursor {
            self.clear_completion();
            return None;
        }
        let start_byte = self.rope.char_to_byte(start);
        let end_byte = self.rope.char_to_byte(cursor);
        self.rope.replace(start_byte, end_byte, &item.label);
        self.text.replace_range(start_byte..end_byte, &item.label);
        let next = start + item.label.chars().count();
        let mut state = egui::text_edit::TextEditState::load(ctx, text_id).unwrap_or_default();
        state
            .cursor
            .set_char_range(Some(CCursorRange::one(CCursor::new(next))));
        state.clone().store(ctx, text_id);
        self.dirty = true;
        self.find_dirty = true;
        self.minimap_dirty = true;
        self.valid = highlight::balanced(&self.text);
        self.sync_active_buffer();
        self.clear_completion();
        self.completion_dirty = false;
        self.completion_suppress = true;
        ctx.memory_mut(|memory| memory.request_focus(text_id));
        ctx.request_repaint();
        Some(next)
    }

    /// Draws the editor.
    pub fn show(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> EditorAction {
        let mut action = EditorAction::default();
        let full = ui.available_rect_before_wrap();
        if full.width() < 160.0 || full.height() < 140.0 {
            return action;
        }

        let dt = animations::dt(ctx);
        let text_id = Id::new("nodcode_code_editor_text");
        let find_id = Id::new("nodcode_find_input");
        let font_id = FontId::monospace(13.0);
        let (row_height, char_width) = ui.fonts(|fonts| {
            (
                fonts.row_height(&font_id),
                fonts.glyph_width(&font_id, '0'),
            )
        });

        // Global editor shortcuts.
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::S)) {
            let _ = self.save();
        }
        if ctx.input_mut(|input| {
            input.consume_key(
                egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
                egui::Key::I,
            )
        }) {
            let _ = self.format_now();
            ctx.request_repaint();
        }
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::COMMAND, egui::Key::F)) {
            self.toggle_find(ctx, text_id, find_id);
        }
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::CTRL, egui::Key::Space)) {
            self.completion_force = true;
        }

        // Layout bands: tabs, breadcrumbs, code canvas, status bar.
        let tab_rect = Rect::from_min_size(full.min, Vec2::new(full.width(), TAB_HEIGHT));
        let crumb_height = if self.classic { 0.0 } else { CRUMB_HEIGHT };
        let crumb_rect = Rect::from_min_size(
            Pos2::new(full.left(), tab_rect.bottom()),
            Vec2::new(full.width(), crumb_height),
        );
        let status_rect = Rect::from_min_size(
            Pos2::new(full.left(), full.bottom() - STATUS_HEIGHT),
            Vec2::new(full.width(), STATUS_HEIGHT),
        );
        let editor_rect = Rect::from_min_max(
            Pos2::new(full.left(), crumb_rect.bottom()),
            Pos2::new(full.right(), status_rect.top()),
        );
        if editor_rect.height() < 60.0 {
            return action;
        }

        // Language server: open or swap the session and flush debounced edits.
        // Everything is channel based, so this call never waits on a pipe.
        // The in-memory scratchpad stays out of LSP until it gains a real path.
        let lsp_path = if self.untitled {
            None
        } else {
            self.path.as_deref()
        };
        let lsp_changed = self.lsp.sync(lsp_path, self.language, &self.text);
        if lsp_changed {
            ctx.request_repaint();
        }

        ui.painter().rect_filled(full, 0.0, self.canvas_color());

        let mut state = egui::text_edit::TextEditState::load(ctx, text_id).unwrap_or_default();
        if self.reset_cursor {
            state
                .cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(0))));
            state.clone().store(ctx, text_id);
            self.reset_cursor = false;
        }
        if let Some(line) = self.pending_goto.take() {
            let offset = self.rope.line_col_to_byte(line, 1);
            let char_index = self.rope.byte_to_char(offset);
            state
                .cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(char_index))));
            state.clone().store(ctx, text_id);
            self.scroll_target = Some(line.saturating_sub(2) as f32 * row_height);
            ctx.memory_mut(|memory| memory.request_focus(text_id));
            ctx.request_repaint();
        }
        let mut cursor_index = state
            .cursor
            .char_range()
            .map(|range| range.primary.index)
            .unwrap_or(0);
        // Touch symbol bar insertion: apply the queued text at the live cursor
        // through the rope engine before the widget lays out this frame.
        if let Some(inserted) = self.pending_insert.take() {
            let byte = self.rope.char_to_byte(cursor_index);
            if self.rope.insert(byte, &inserted) {
                self.text = self.rope.to_string();
                self.mark_changed();
                cursor_index += inserted.chars().count();
                state
                    .cursor
                    .set_char_range(Some(CCursorRange::one(CCursor::new(cursor_index))));
                state.clone().store(ctx, text_id);
                ctx.memory_mut(|memory| memory.request_focus(text_id));
                ctx.request_repaint();
            }
        }
        let editor_focused = ctx.memory(|memory| memory.has_focus(text_id));
        let find_focused = ctx.memory(|memory| memory.has_focus(find_id));

        // Rope-backed undo/redo: consume the shortcuts before the text widget so
        // egui's own string history never applies a second, diverging edit.
        if editor_focused && !find_focused {
            let redo = ctx.input_mut(|input| {
                input.consume_key(
                    egui::Modifiers::CTRL | egui::Modifiers::SHIFT,
                    egui::Key::Z,
                ) || input.consume_key(egui::Modifiers::CTRL, egui::Key::Y)
            });
            let undo = !redo
                && ctx.input_mut(|input| {
                    input.consume_key(egui::Modifiers::CTRL, egui::Key::Z)
                });
            if (redo && self.rope.can_redo()) || (undo && self.rope.can_undo()) {
                if let Some(next) = self.apply_history(ctx, text_id, undo) {
                    cursor_index = next;
                }
            }
        }

        // Completion navigation is handled before the text widget so arrows and
        // Tab never reach the buffer while the popup is open.
        if editor_focused && !find_focused {
            if self.completion.open && !self.completion.items.is_empty() {
                let len = self.completion.items.len() as i32;
                let mut moved = false;
                if ctx.input_mut(|input| {
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown)
                }) {
                    self.completion.selected =
                        (self.completion.selected as i32 + 1).rem_euclid(len) as usize;
                    moved = true;
                }
                if ctx.input_mut(|input| {
                    input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp)
                }) {
                    self.completion.selected =
                        (self.completion.selected as i32 - 1).rem_euclid(len) as usize;
                    moved = true;
                }
                if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Tab))
                    || ctx.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                    })
                {
                    if let Some(next) = self.accept_completion(ctx, text_id) {
                        cursor_index = next;
                    }
                } else if ctx
                    .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                {
                    self.clear_completion();
                }
                if moved {
                    ctx.request_repaint();
                }
            }
        }

        if self.find_open
            && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.find_open = false;
            ctx.memory_mut(|memory| memory.request_focus(text_id));
        }

        // --- Tab strip -----------------------------------------------------
        let tab_painter = ui.painter_at(tab_rect);
        tab_painter.rect_filled(tab_rect, 0.0, self.tab_bar_color());
        tab_painter.line_segment(
            [tab_rect.left_bottom(), tab_rect.right_bottom()],
            Stroke::new(1.0_f32, palette::border()),
        );

        let mut right = tab_rect.right() - 8.0;
        let save_rect = Rect::from_min_size(
            Pos2::new(right - 64.0, tab_rect.top() + 8.0),
            Vec2::new(64.0, 22.0),
        );
        right = save_rect.left() - 6.0;
        let find_rect = Rect::from_min_size(
            Pos2::new(right - 64.0, tab_rect.top() + 8.0),
            Vec2::new(64.0, 22.0),
        );
        let toggle_width = SPLIT_SEGMENTS
            .iter()
            .map(|(_, width)| *width)
            .sum::<f32>()
            + SPLIT_TOGGLE_PAD * 2.0;
        let toggle_rect = if self.classic {
            None
        } else {
            Some(Rect::from_min_size(
                Pos2::new(find_rect.left() - 8.0 - toggle_width, tab_rect.top() + 7.0),
                Vec2::new(toggle_width, SPLIT_TOGGLE_HEIGHT),
            ))
        };
        let tabs_right = match toggle_rect {
            Some(toggle_rect) => (toggle_rect.left() - 8.0).max(tab_rect.left() + 90.0),
            None => (find_rect.left() - 8.0).max(tab_rect.left() + 90.0),
        };

        let mut switch_to: Option<PathBuf> = None;
        let mut close_path: Option<PathBuf> = None;
        let mut active_tab_rect: Option<Rect> = None;
        let mut x = tab_rect.left() + 6.0;
        for path in self.open_tabs.clone() {
            let name = path
                .file_name()
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Untitled".to_owned());
            let width = (name.chars().count() as f32 * 6.6 + 44.0).clamp(96.0, 190.0);
            if x + width > tabs_right {
                break;
            }
            let rect = Rect::from_min_size(
                Pos2::new(x, tab_rect.top() + 4.0),
                Vec2::new(width, TAB_HEIGHT - 4.0),
            );
            let active = self.path.as_deref() == Some(path.as_path());
            if active {
                active_tab_rect = Some(rect);
            }
            let tab_response = ui.interact(
                rect,
                Id::new(("nodcode_tab", path.clone())),
                Sense::click(),
            );
            let hovered = tab_response.hovered();
            let tab_language = if active {
                self.language
            } else {
                self.buffers
                    .get(&path)
                    .map(|buffer| buffer.language)
                    .unwrap_or_else(|| Language::from_path(&path))
            };
            let fill = if active {
                self.canvas_color()
            } else if hovered {
                palette::tile_hover()
            } else {
                self.tab_bar_color()
            };
            tab_painter.rect_filled(rect, CornerRadius::same(0), fill);

            tab_painter.circle_filled(
                Pos2::new(rect.left() + 13.0, rect.center().y),
                3.4,
                tab_language.color(),
            );
            tab_painter.text(
                Pos2::new(rect.left() + 23.0, rect.center().y),
                Align2::LEFT_CENTER,
                abbreviate(&name, 18),
                FontId::proportional(11.5),
                if active {
                    palette::text()
                } else {
                    palette::text_muted()
                },
            );

            let dirty = if active {
                self.dirty
            } else {
                self.buffers
                    .get(&path)
                    .map(|buffer| buffer.dirty)
                    .unwrap_or(false)
            };
            if dirty {
                let dot_x = if hovered {
                    rect.right() - 30.0
                } else {
                    rect.right() - 15.0
                };
                tab_painter.circle_filled(
                    Pos2::new(dot_x, rect.center().y),
                    2.4,
                    palette::accent(),
                );
            }

            let mut close_clicked = false;
            if hovered {
                let close_rect = Rect::from_center_size(
                    Pos2::new(rect.right() - 14.0, rect.center().y),
                    Vec2::new(17.0, 17.0),
                );
                let close_response = ui.interact(
                    close_rect,
                    Id::new(("nodcode_tab_close", path.clone())),
                    Sense::click(),
                );
                if close_response.hovered() {
                    tab_painter.rect_filled(
                        close_rect,
                        CornerRadius::same(3),
                        palette::tile_hover(),
                    );
                }
                icons::paint(
                    &tab_painter,
                    close_rect.center(),
                    9.0,
                    if close_response.hovered() {
                        palette::text()
                    } else {
                        palette::text_muted()
                    },
                    Icon::Close,
                );
                close_clicked = close_response.clicked();
            }

            if close_clicked {
                close_path = Some(path.clone());
            } else if tab_response.clicked() {
                switch_to = Some(path);
            }
            x += width + 2.0;
        }

        // Frame-rate independent slide of the active tab accent bar.
        if let Some(active_rect) = active_tab_rect {
            let previous_x = self.tab_indicator_x;
            let previous_w = self.tab_indicator_w;
            spring_step(
                &mut self.tab_indicator_x,
                &mut self.tab_velocity_x,
                active_rect.left(),
                STIFFNESS,
                dt,
            );
            spring_step(
                &mut self.tab_indicator_w,
                &mut self.tab_velocity_w,
                active_rect.width(),
                STIFFNESS,
                dt,
            );
            let indicator = Rect::from_min_size(
                Pos2::new(self.tab_indicator_x, tab_rect.top()),
                Vec2::new(self.tab_indicator_w.max(0.0), TAB_INDICATOR_HEIGHT),
            );
            tab_painter.rect_filled(indicator, CornerRadius::same(1), palette::accent());
            let moving = (self.tab_indicator_x - previous_x).abs() > 0.01
                || (self.tab_indicator_w - previous_w).abs() > 0.01;
            animations::repaint_while(ctx, moving);
        }

        // --- Split-view segmented toggle ----------------------------------
        if let Some(toggle_rect) = toggle_rect {
            tab_painter.rect_filled(
                toggle_rect,
                CornerRadius::same(palette::RADIUS_PILL),
                palette::tile(),
            );
            let mut active_segment = toggle_rect;
            let mut segment_x = toggle_rect.left() + SPLIT_TOGGLE_PAD;
            for (mode, width) in SPLIT_SEGMENTS {
                let segment = Rect::from_min_size(
                    Pos2::new(segment_x, toggle_rect.top() + SPLIT_TOGGLE_PAD),
                    Vec2::new(width, toggle_rect.height() - SPLIT_TOGGLE_PAD * 2.0),
                );
                let response = ui.interact(
                    segment,
                    Id::new(("nodcode_split_segment", mode.label())),
                    Sense::click(),
                );
                if response.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if response.clicked() && self.split_mode != mode {
                    self.split_mode = mode;
                    ctx.request_repaint();
                }
                if self.split_mode == mode {
                    active_segment = segment;
                }
                segment_x += width;
            }

            // The indicator width and position ease towards the active segment
            // at the 280 Hz frame budget, mirroring the active tab accent rail.
            if self.split_indicator_w <= 0.0 {
                self.split_indicator_x = active_segment.left();
                self.split_indicator_w = active_segment.width();
            }
            spring_step(
                &mut self.split_indicator_x,
                &mut self.split_velocity_x,
                active_segment.left(),
                STIFFNESS,
                dt,
            );
            spring_step(
                &mut self.split_indicator_w,
                &mut self.split_velocity_w,
                active_segment.width(),
                STIFFNESS,
                dt,
            );
            let split_indicator = Rect::from_center_size(
                Pos2::new(
                    self.split_indicator_x + self.split_indicator_w * 0.5,
                    toggle_rect.center().y,
                ),
                Vec2::new(
                    self.split_indicator_w.max(0.0),
                    toggle_rect.height() - SPLIT_TOGGLE_PAD * 2.0,
                ),
            );
            tab_painter.rect_filled(
                split_indicator,
                CornerRadius::same(palette::RADIUS_PILL),
                palette::accent_deep(),
            );

            let mut label_x = toggle_rect.left() + SPLIT_TOGGLE_PAD;
            for (mode, width) in SPLIT_SEGMENTS {
                tab_painter.text(
                    Pos2::new(label_x + width * 0.5, toggle_rect.center().y),
                    Align2::CENTER_CENTER,
                    mode.label(),
                    FontId::proportional(9.5),
                    if self.split_mode == mode {
                        palette::accent()
                    } else {
                        palette::text_muted()
                    },
                );
                label_x += width;
            }
            let split_moving = (self.split_indicator_x - active_segment.left()).abs() > 0.5
                || (self.split_indicator_w - active_segment.width()).abs() > 0.5;
            animations::repaint_while(ctx, split_moving);
        }

        if action_pill(
            ui,
            find_rect,
            Id::new("nodcode_editor_find_pill"),
            Icon::Search,
            "Find",
        )
        .clicked()
        {
            self.toggle_find(ctx, text_id, find_id);
        }
        if action_pill(
            ui,
            save_rect,
            Id::new("nodcode_editor_save_pill"),
            Icon::Save,
            "Save",
        )
        .clicked()
        {
            let _ = self.save();
        }

        if let Some(path) = close_path {
            if self.open_tabs.len() <= 1 {
                action.close = true;
                return action;
            }
            self.close_tab(&path);
        } else if let Some(path) = switch_to {
            self.activate(path);
        }

        // --- Breadcrumbs ---------------------------------------------------
        if !self.classic {
            let crumb_painter = ui.painter_at(crumb_rect);
            crumb_painter.rect_filled(crumb_rect, 0.0, palette::breadcrumb());
            crumb_painter.line_segment(
                [crumb_rect.left_bottom(), crumb_rect.right_bottom()],
                Stroke::new(1.0_f32, palette::border()),
            );
            let crumb_font = FontId::proportional(10.5);
            let breadcrumb = self.breadcrumb();
            let breadcrumb_len = breadcrumb.len();
            let mut crumb_x = crumb_rect.left() + 12.0;
            for (index, part) in breadcrumb.iter().enumerate() {
                if index > 0 {
                    icons::paint(
                        &crumb_painter,
                        Pos2::new(crumb_x + 3.0, crumb_rect.center().y),
                        7.0,
                        palette::text_dim(),
                        Icon::ChevronRight,
                    );
                    crumb_x += 10.0;
                }
                crumb_painter.text(
                    Pos2::new(crumb_x, crumb_rect.center().y),
                    Align2::LEFT_CENTER,
                    part,
                    crumb_font.clone(),
                    if index + 1 == breadcrumb_len {
                        palette::text_muted()
                    } else {
                        palette::text_dim()
                    },
                );
                crumb_x += part.chars().count() as f32 * 5.9 + 5.0;
                if crumb_x > crumb_rect.right() - MINIMAP_WIDTH {
                    break;
                }
            }
        }

        // --- Typing behavior ------------------------------------------------
        let has_selection = state
            .cursor
            .char_range()
            .map(|range| range.primary.index != range.secondary.index)
            .unwrap_or(false);
        let mut text_changed = false;

        if editor_focused && !find_focused {
            // Tab inserts four spaces unless the completion popup owns it.
            if !self.completion.open
                && ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Tab))
            {
                let byte = self.rope.char_to_byte(cursor_index);
                self.rope.insert(byte, "    ");
                self.text.insert_str(byte, "    ");
                cursor_index += 4;
                state
                    .cursor
                    .set_char_range(Some(CCursorRange::one(CCursor::new(cursor_index))));
                state.clone().store(ctx, text_id);
                text_changed = true;
            }

            // Auto-close brackets and quotes, and step over existing closers.
            if !has_selection {
                let mut typed: Vec<char> = Vec::new();
                ctx.input_mut(|input| {
                    input.events.retain(|event| {
                        if let egui::Event::Text(text) = event {
                            let mut chars = text.chars();
                            if let Some(c) = chars.next() {
                                if chars.next().is_none()
                                    && matches!(
                                        c,
                                        '(' | ')' | '[' | ']' | '{' | '}' | '"' | '\''
                                    )
                                {
                                    typed.push(c);
                                    return false;
                                }
                            }
                        }
                        true
                    });
                });
                for c in typed {
                    let cursor = state
                        .cursor
                        .char_range()
                        .map(|range| range.primary.index)
                        .unwrap_or(0);
                    let byte = self.rope.char_to_byte(cursor);
                    let next = self.text[byte..].chars().next();
                    let closer = match c {
                        '(' => Some(')'),
                        '[' => Some(']'),
                        '{' => Some('}'),
                        '"' => Some('"'),
                        '\'' => Some('\''),
                        _ => None,
                    };
                    let mut inserted = false;
                    if let Some(close) = closer {
                        if next == Some(close) {
                            cursor_index = cursor + 1;
                        } else if next.map_or(true, |n| {
                            n.is_whitespace() || matches!(n, ')' | ']' | '}' | ',' | ';' | ':')
                        }) {
                            let mut pair = String::new();
                            pair.push(c);
                            pair.push(close);
                            self.rope.insert(byte, &pair);
                            self.text.insert_str(byte, &pair);
                            cursor_index = cursor + 1;
                            inserted = true;
                        } else {
                            self.rope.insert(byte, &c.to_string());
                            self.text.insert(byte, c);
                            cursor_index = cursor + 1;
                            inserted = true;
                        }
                    } else if next == Some(c) {
                        cursor_index = cursor + 1;
                    } else {
                        self.rope.insert(byte, &c.to_string());
                        self.text.insert(byte, c);
                        cursor_index = cursor + 1;
                        inserted = true;
                    }
                    if inserted {
                        text_changed = true;
                    }
                    state
                        .cursor
                        .set_char_range(Some(CCursorRange::one(CCursor::new(cursor_index))));
                    state.clone().store(ctx, text_id);
                }
            }
        }

        if self.find_dirty {
            self.refresh_find();
        }

        let line_count = self.rope.line_count().max(1);
        let (cursor_line, _) = self
            .rope
            .byte_to_line_col(self.rope.char_to_byte(cursor_index));
        let active_line = cursor_line.saturating_sub(1).min(line_count - 1);

        let digits = fmt_num(line_count as u64).chars().count();
        let gutter_width = char_width * digits as f32 + 30.0;
        let code_rect = Rect::from_min_max(
            editor_rect.min,
            Pos2::new(
                (editor_rect.right() - MINIMAP_WIDTH).max(editor_rect.left() + 40.0),
                editor_rect.bottom(),
            ),
        );
        let content_height = (line_count as f32 * row_height + 12.0).max(code_rect.height());

        // Find highlighting is computed at the start of the frame; when text
        // changes, the next frame picks up the refreshed ranges.
        let layout_matches = if self.find_open && !self.find_query.is_empty() {
            self.find_matches.clone()
        } else {
            Vec::new()
        };
        let active_start = self.find_matches.get(self.find_active).map(|m| m.0);
        let language = self.language;

        let mut apply_scroll = None;
        if let Some(target) = self.scroll_target {
            let next = animations::smooth_lerp(self.scroll_offset, target, 26.0, dt).max(0.0);
            apply_scroll = Some(next);
            if (target - next).abs() < 0.75 {
                self.scroll_target = None;
            } else {
                ctx.request_repaint();
            }
        }

        let mut view_offset = Vec2::ZERO;
        let mut caret_screen = None;
        let mut hover_candidate: Option<usize> = None;
        let mut hover_pointer: Option<Pos2> = None;
        let mut definition_byte: Option<usize> = None;
        let rope = &self.rope;
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(code_rect),
            |ui| {
                let mut scroll = egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .id_salt("nodcode_editor_scroll");
                if let Some(y) = apply_scroll {
                    scroll = scroll.vertical_scroll_offset(y);
                }
                let output = scroll.show(ui, |ui| {
                    ui.horizontal_top(|ui| {
                        let (gutter_rect, _) = ui.allocate_exact_size(
                            Vec2::new(gutter_width, content_height),
                            Sense::hover(),
                        );
                        let clip = ui.clip_rect();
                        let row_top = gutter_rect.top() + 3.0;

                        // Full-width active line highlight.
                        let active_top = row_top + active_line as f32 * row_height;
                        if active_top + row_height > clip.top() && active_top < clip.bottom() {
                            ui.painter().rect_filled(
                                Rect::from_min_max(
                                    Pos2::new(gutter_rect.left(), active_top),
                                    Pos2::new(clip.right(), active_top + row_height),
                                ),
                                0.0,
                                active_line_fill(),
                            );
                        }

                        // Line numbers and fold chevrons.
                        let first = (((clip.top() - row_top) / row_height).floor()).max(0.0)
                            as usize;
                        let last = ((((clip.bottom() - row_top) / row_height).ceil()).max(0.0)
                            as usize
                            + 1)
                            .min(line_count);
                        let gutter_painter =
                            ui.painter_at(gutter_rect.intersect(clip));
                        // Line numbers, fold chevrons and indentation guides.
                        // Only the visible window is sliced from the rope, so a
                        // 100 000-line document costs the same as a small one.
                        for line in first..last {
                            let y = row_top
                                + line as f32 * row_height
                                + row_height * 0.5;
                            gutter_painter.text(
                                Pos2::new(gutter_rect.right() - 18.0, y),
                                Align2::RIGHT_CENTER,
                                fmt_num((line + 1) as u64),
                                font_id.clone(),
                                if line == active_line {
                                    palette::text()
                                } else {
                                    palette::text_dim()
                                },
                            );
                            let (blocks, brace) = line_meta(rope, line);
                            if brace {
                                icons::paint(
                                    &gutter_painter,
                                    Pos2::new(gutter_rect.right() - 6.0, y),
                                    8.0,
                                    palette::text_dim(),
                                    Icon::ChevronDown,
                                );
                            }

                            // Indentation guides every four columns.
                            let blocks = blocks as usize;
                            if blocks == 0 {
                                continue;
                            }
                            let y0 = row_top + line as f32 * row_height + 2.0;
                            let y1 = y0 + row_height - 2.0;
                            for block in 1..=blocks {
                                let x = gutter_rect.right()
                                    + 8.0
                                    + char_width * 4.0 * block as f32;
                                if x > clip.right() {
                                    break;
                                }
                                ui.painter().line_segment(
                                    [Pos2::new(x, y0), Pos2::new(x, y1)],
                                    Stroke::new(1.0_f32, palette::border()),
                                );
                            }
                        }

                        let mut layouter =
                            |ui: &egui::Ui, text: &str, _wrap_width: f32| {
                                let job = highlight::layout_job_annotated(
                                    text,
                                    language,
                                    font_id.clone(),
                                    f32::INFINITY,
                                    &layout_matches,
                                    active_start,
                                );
                                ui.fonts(|fonts| fonts.layout_job(job))
                            };

                        let output = egui::TextEdit::multiline(&mut self.text)
                            .id(text_id)
                            .font(font_id.clone())
                            .code_editor()
                            .frame(false)
                            .desired_width(f32::INFINITY)
                            .margin(egui::Margin::symmetric(8, 2))
                            .min_size(Vec2::new(
                                0.0,
                                (content_height - 4.0).max(row_height * 3.0),
                            ))
                            .layouter(&mut layouter)
                            .show(ui);

                        if output.response.changed() {
                            text_changed = true;
                        }
                        if let Some(range) = output.cursor_range {
                            cursor_index = range.primary.ccursor.index;
                            let rect = output.galley.pos_from_ccursor(range.primary.ccursor);
                            caret_screen = Some(Pos2::new(
                                output.galley_pos.x + rect.left(),
                                output.galley_pos.y + rect.bottom(),
                            ));
                        }

                        // Hover and Ctrl+Click hit testing against the laid out
                        // galley, so both reuse the exact rendered glyph grid.
                        if output.response.hovered()
                            && !ui.ctx().input(|input| input.pointer.any_down())
                        {
                            if let Some(pointer) = ui.ctx().input(|input| input.pointer.hover_pos()) {
                                let local = pointer - output.galley_pos;
                                if local.x >= 0.0 && local.y >= 0.0 {
                                    let cursor = output.galley.cursor_from_pos(local);
                                    hover_candidate = Some(rope.char_to_byte(cursor.ccursor.index));
                                    hover_pointer = Some(pointer);
                                }
                            }
                        }
                        let ctrl_click = ui.ctx().input(|input| {
                            input.modifiers.ctrl || input.modifiers.command
                        });
                        if ctrl_click && output.response.clicked() {
                            if let Some(pointer) = output.response.interact_pointer_pos() {
                                let local = pointer - output.galley_pos;
                                let cursor = output.galley.cursor_from_pos(local);
                                definition_byte = Some(rope.char_to_byte(cursor.ccursor.index));
                            }
                        }
                    });
                });
                view_offset = output.state.offset;
                self.scroll_offset = view_offset.y;
            },
        );
        self.caret_screen = caret_screen;

        if text_changed {
            self.rope.sync_from_str(&self.text);
            self.dirty = true;
            self.find_dirty = true;
            self.minimap_dirty = true;
            self.valid = highlight::balanced(&self.text);
            // Untitled scratchpads and extension-less buffers follow the code
            // they contain, so the highlighter and the badge stay in sync.
            if self.should_detect_language() {
                let detected = Language::detect_from_content(&self.text);
                if detected != self.language {
                    self.language = detected;
                    self.minimap_dirty = true;
                    self.completion_dirty = true;
                }
            }
            self.sync_active_buffer();
            self.completion_dirty = true;
            self.lsp.mark_dirty();
        }

        let force = std::mem::take(&mut self.completion_force);
        let suppress = std::mem::take(&mut self.completion_suppress);
        if self.completion_dirty || force {
            if suppress && !force {
                self.clear_completion();
            } else {
                // The cursor may have moved with the edit; refresh the prefix
                // and the candidate list against the current buffer.
                self.recompute_completion(cursor_index, force);
            }
            self.completion_dirty = false;
        } else if self.completion.open && cursor_index != self.completion_cursor {
            self.clear_completion();
        }

        let (cursor_line, cursor_col) = self
            .rope
            .byte_to_line_col(self.rope.char_to_byte(cursor_index));
        self.cursor_line = cursor_line;

        // --- Language server: definition, hover and squiggles --------------
        if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::F12)) {
            definition_byte = Some(self.rope.char_to_byte(cursor_index));
        }
        if self.lsp.is_ready() {
            if let Some(byte) = definition_byte {
                if let Some((start, _)) = lsp_client::identifier_range(&self.text, byte) {
                    self.lsp.request_definition(self.lsp_position(start));
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
            }
            if let Some(byte) = hover_candidate {
                if let Some((start, _)) = lsp_client::identifier_range(&self.text, byte) {
                    let position = self.lsp_position(start);
                    if self.hover_position != Some(position) && self.lsp.request_hover(position) {
                        self.hover_position = Some(position);
                        ctx.request_repaint_after(Duration::from_millis(160));
                    }
                }
            }
        }

        // Squiggly underlines use the same glyph grid as the bracket boxes.
        let squiggle_painter = ui.painter_at(code_rect);
        for diagnostic in self.lsp.diagnostics() {
            let color = match diagnostic.severity {
                lsp_client::Severity::Error => LSP_ERROR,
                lsp_client::Severity::Warning => LSP_WARNING,
                _ => continue,
            };
            if diagnostic.line >= line_count {
                continue;
            }
            let y = code_rect.top()
                + 3.0
                + diagnostic.line as f32 * row_height
                + row_height
                - 4.0
                - view_offset.y;
            if y < code_rect.top() || y > code_rect.bottom() {
                continue;
            }
            let x0 = code_rect.left()
                + gutter_width
                + 8.0
                + diagnostic.start_col as f32 * char_width
                - view_offset.x;
            let mut x1 = code_rect.left()
                + gutter_width
                + 8.0
                + diagnostic.end_col as f32 * char_width
                - view_offset.x;
            if diagnostic.end_line != diagnostic.line || x1 <= x0 {
                x1 = x0 + char_width * 4.0;
            }
            let x0 = x0.max(code_rect.left() + gutter_width);
            let x1 = x1.min(code_rect.right()).min(x0 + 2_400.0);
            if x1 <= x0 {
                continue;
            }
            let mut x = x0;
            let mut up = true;
            while x < x1 {
                let next = (x + 4.0).min(x1);
                let (y0, y1) = if up { (y, y + 1.8) } else { (y + 1.8, y) };
                squiggle_painter.line_segment(
                    [Pos2::new(x, y0), Pos2::new(next, y1)],
                    Stroke::new(1.2_f32, color),
                );
                x = next;
                up = !up;
            }
        }

        // Tooltip combining the diagnostic on the hovered line with the
        // language server hover type information for the hovered symbol.
        let current_position = hover_candidate.and_then(|byte| {
            lsp_client::identifier_range(&self.text, byte)
                .map(|(start, _)| self.lsp_position(start))
        });
        let hover_text = current_position
            .and_then(|position| self.lsp.hover_text(position))
            .map(str::to_owned);
        let mut tooltip: Vec<(String, Color32)> = Vec::new();
        if let Some(byte) = hover_candidate {
            let line = self
                .rope
                .byte_to_line_col(byte.min(self.rope.len_bytes()))
                .0
                .saturating_sub(1);
            for diagnostic in self.lsp.diagnostics().iter().filter(|d| d.line == line) {
                let color = match diagnostic.severity {
                    lsp_client::Severity::Error => LSP_ERROR,
                    lsp_client::Severity::Warning => LSP_WARNING,
                    _ => palette::text_muted(),
                };
                tooltip.push((
                    format!("{}: {}", diagnostic.severity.label(), diagnostic.message),
                    color,
                ));
            }
        }
        if let Some(text) = hover_text {
            tooltip.push((text, palette::text()));
        }
        if let Some(pointer) = hover_pointer {
            if !tooltip.is_empty() {
                let screen = ctx.screen_rect();
                let mut pos = pointer + Vec2::new(16.0, 18.0);
                pos.x = pos.x.min(screen.right() - 300.0).max(screen.left() + 8.0);
                pos.y = pos.y.min(screen.bottom() - 90.0).max(screen.top() + 8.0);
                egui::Area::new(Id::new("nodcode_lsp_tooltip"))
                    .order(Order::Tooltip)
                    .fixed_pos(pos)
                    .interactable(false)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(palette::card())
                            .stroke(Stroke::new(1.0_f32, palette::border()))
                            .corner_radius(CornerRadius::same(palette::RADIUS_POPUP))
                            .inner_margin(egui::Margin::same(8))
                            .show(ui, |ui| {
                                ui.set_max_width(360.0);
                                for (text, color) in &tooltip {
                                    ui.label(RichText::new(text).size(10.5).color(*color));
                                }
                            });
                    });
            }
        }


        // Bracket match boxes adjacent to the cursor.
        if let Some((open, close)) = highlight::matching_bracket(&self.text, cursor_index) {
            let painter = ui.painter_at(code_rect);
            for index in [open, close] {
                let (line, column) = highlight::line_of_offset(&self.text, index);
                let x = code_rect.left()
                    + gutter_width
                    + 8.0
                    + column.saturating_sub(1) as f32 * char_width
                    - view_offset.x;
                let y = code_rect.top()
                    + 3.0
                    + line.saturating_sub(1) as f32 * row_height
                    - view_offset.y;
                let rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(char_width, row_height));
                if code_rect.intersects(rect) && rect.width() > 0.0 {
                    painter.rect_filled(rect, CornerRadius::same(2), palette::accent_alpha(38));
                    painter.rect_stroke(
                        rect,
                        CornerRadius::same(2),
                        Stroke::new(1.0_f32, palette::accent()),
                        StrokeKind::Inside,
                    );
                }
            }
        }

        // --- Minimap -------------------------------------------------------
        let minimap_rect = Rect::from_min_max(
            Pos2::new(editor_rect.right() - MINIMAP_WIDTH, editor_rect.top()),
            editor_rect.max,
        );
        let minimap_painter = ui.painter_at(minimap_rect);
        minimap_painter.rect_filled(minimap_rect, 0.0, minimap_bg());
        minimap_painter.line_segment(
            [minimap_rect.left_top(), minimap_rect.left_bottom()],
            Stroke::new(1.0_f32, palette::border()),
        );

        let cache_valid = self
            .minimap_cache
            .as_ref()
            .map(|(len, lang, _)| *len == self.rope.len_bytes() && *lang == self.language)
            .unwrap_or(false);
        if self.minimap_dirty || !cache_valid {
            let strokes = highlight::minimap_strokes(&self.text, self.language);
            self.minimap_cache = Some((self.rope.len_bytes(), self.language, strokes));
            self.minimap_dirty = false;
        }

        if let Some((_, _, strokes)) = self.minimap_cache.as_ref() {
            let total = strokes.len().max(1);
            let sample = (total / 2400).max(1);
            let line_height = minimap_rect.height() / total as f32;
            for (index, segments) in strokes.iter().enumerate().step_by(sample) {
                let y = minimap_rect.top() + index as f32 * line_height;
                if y < minimap_rect.top() || y > minimap_rect.bottom() {
                    continue;
                }
                for &(x0, x1, color) in segments {
                    let start_x =
                        minimap_rect.left() + 4.0 + x0 * (MINIMAP_WIDTH - 8.0);
                    let end_x = (minimap_rect.left()
                        + 4.0
                        + x1 * (MINIMAP_WIDTH - 8.0))
                        .max(start_x + 0.8);
                    minimap_painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(start_x, y),
                            Vec2::new(
                                (end_x - start_x).min(MINIMAP_WIDTH),
                                (line_height * 0.9).max(1.0),
                            ),
                        ),
                        0.0,
                        Color32::from_rgba_unmultiplied(
                            color.r(),
                            color.g(),
                            color.b(),
                            215,
                        ),
                    );
                }
            }
        }

        let content_h = content_height.max(1.0);
        let visible_h = code_rect.height().min(content_h);
        let scrollable = (content_h - visible_h).max(1.0);
        let ratio = (self.scroll_offset / scrollable).clamp(0.0, 1.0);
        let slider_height =
            (visible_h / content_h * minimap_rect.height()).clamp(24.0, minimap_rect.height());
        let track = (minimap_rect.height() - slider_height).max(1.0);
        let slider_top = minimap_rect.top() + ratio * track;
        let slider_rect = Rect::from_min_size(
            Pos2::new(minimap_rect.left() + 2.0, slider_top),
            Vec2::new(MINIMAP_WIDTH - 4.0, slider_height),
        );
        minimap_painter.rect_filled(
            slider_rect,
            CornerRadius::same(3),
            palette::accent_alpha(34),
        );
        minimap_painter.rect_stroke(
            slider_rect,
            CornerRadius::same(3),
            Stroke::new(1.0_f32, palette::accent_alpha(84)),
            StrokeKind::Inside,
        );

        let minimap_response = ui.interact(
            minimap_rect,
            Id::new("nodcode_editor_minimap"),
            Sense::click_and_drag(),
        );
        if minimap_response.clicked() || minimap_response.dragged() {
            if let Some(pointer) = minimap_response.interact_pointer_pos() {
                let fraction = ((pointer.y - minimap_rect.top() - slider_height * 0.5)
                    / track)
                    .clamp(0.0, 1.0);
                self.scroll_target = Some(fraction * scrollable);
                ctx.request_repaint();
            }
        }
        if minimap_response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        // --- Run and Bench buttons ------------------------------------------
        let run_rect = run_button_rect(editor_rect);
        let bench_rect = Rect::from_min_size(
            Pos2::new(run_rect.left() - RUN_SIZE - 8.0, run_rect.top()),
            Vec2::new(RUN_SIZE, RUN_SIZE),
        );
        let bench_response = ui.interact(
            bench_rect,
            Id::new("nodcode_editor_bench"),
            Sense::click(),
        );
        let bench_fill = if bench_response.hovered() {
            palette::tile_hover()
        } else {
            palette::tile()
        };
        ui.painter().rect_filled(
            bench_rect.translate(Vec2::new(0.0, 3.0)),
            CornerRadius::same(RUN_RADIUS),
            Color32::from_black_alpha(70),
        );
        ui.painter().rect_filled(
            bench_rect,
            CornerRadius::same(RUN_RADIUS),
            bench_fill,
        );
        ui.painter().rect_stroke(
            bench_rect,
            CornerRadius::same(RUN_RADIUS),
            Stroke::new(1.0_f32, palette::border()),
            StrokeKind::Inside,
        );
        icons::paint(
            ui.painter(),
            bench_rect.center(),
            17.0,
            if bench_response.hovered() {
                palette::accent()
            } else {
                palette::text_muted()
            },
            Icon::Chart,
        );
        if bench_response.clicked() {
            action.bench = true;
        }
        if bench_response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let run_response = ui.interact(
            run_rect,
            Id::new("nodcode_editor_run"),
            Sense::click(),
        );
        let fill = if run_response.hovered() {
            palette::run_hover()
        } else {
            palette::run()
        };
        ui.painter().rect_filled(
            run_rect.translate(Vec2::new(0.0, 3.0)),
            CornerRadius::same(RUN_RADIUS),
            Color32::from_black_alpha(70),
        );
        ui.painter()
            .rect_filled(run_rect, CornerRadius::same(RUN_RADIUS), fill);
        icons::paint(
            ui.painter(),
            run_rect.center(),
            18.0,
            Color32::WHITE,
            Icon::Play,
        );
        if run_response.clicked() {
            action.run = true;
        }
        if run_response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        // --- Floating find bar --------------------------------------------
        if self.find_open {
            let max_width = (code_rect.width() - 24.0).max(220.0);
            let pill_width = 340.0_f32.min(max_width);
            let pill_rect = Rect::from_min_size(
                Pos2::new(code_rect.right() - pill_width - 12.0, editor_rect.top() + 10.0),
                Vec2::new(pill_width, 34.0),
            );
            ui.painter().rect_filled(
                pill_rect.expand(3.0),
                CornerRadius::same(palette::RADIUS_POPUP),
                Color32::from_black_alpha(90),
            );
            ui.painter().rect_filled(
                pill_rect,
                CornerRadius::same(palette::RADIUS_POPUP),
                palette::card(),
            );
            ui.painter().rect_stroke(
                pill_rect,
                CornerRadius::same(palette::RADIUS_POPUP),
                Stroke::new(1.0_f32, palette::border()),
                StrokeKind::Inside,
            );

            let total = self.find_matches.len();
            let counter = if total == 0 {
                format!("{} of {}", fmt_num(0), fmt_num(0))
            } else {
                format!(
                    "{} of {}",
                    fmt_num((self.find_active.min(total - 1) + 1) as u64),
                    fmt_num(total as u64)
                )
            };
            let mut jump: Option<i32> = None;
            let mut close_find = false;

            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(pill_rect.shrink2(Vec2::new(8.0, 5.0))),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.horizontal_centered(|ui| {
                        let (search_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
                        icons::paint(
                            ui.painter(),
                            search_rect.center(),
                            10.0,
                            palette::text_muted(),
                            Icon::Search,
                        );
                        let input_width = (pill_width - 196.0).max(70.0);
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut self.find_query)
                                .id(find_id)
                                .hint_text("Find")
                                .frame(false)
                                .desired_width(input_width)
                                .font(FontId::proportional(11.5))
                                .text_color(palette::text()),
                        );
                        if response.changed() {
                            self.find_dirty = true;
                            self.find_active = 0;
                        }
                        ui.label(
                            RichText::new(counter)
                                .size(9.5)
                                .color(palette::text_muted()),
                        );
                        if icon_tool(
                            ui,
                            Icon::ChevronUp,
                            Vec2::new(16.0, 18.0),
                            "Previous match",
                        )
                        .clicked()
                        {
                            jump = Some(-1);
                        }
                        if icon_tool(
                            ui,
                            Icon::ChevronDown,
                            Vec2::new(16.0, 18.0),
                            "Next match",
                        )
                        .clicked()
                        {
                            jump = Some(1);
                        }
                        if icon_tool(
                            ui,
                            Icon::Close,
                            Vec2::new(16.0, 18.0),
                            "Close find",
                        )
                        .clicked()
                        {
                            close_find = true;
                        }
                    });
                },
            );

            if let Some(step) = jump {
                self.jump_match(step, ctx, text_id, find_id, row_height);
            }
            if close_find {
                self.find_open = false;
                ctx.memory_mut(|memory| memory.request_focus(text_id));
            }
        }

        // --- Autocomplete popup -------------------------------------------
        self.completion
            .fade
            .set(if self.completion.open { 1.0 } else { 0.0 });
        let fading = self.completion.fade.update(dt);
        animations::repaint_while(ctx, fading);

        let mut clicked_completion = None;
        let mut popup_hovered = false;
        if self.completion.open && !self.completion.items.is_empty() {
            let items = self.completion.items.clone();
            let mut selected = self.completion.selected;
            let height = POPUP_PAD * 2.0 + items.len() as f32 * POPUP_ROW;
            let anchor = self.caret_screen.unwrap_or_else(|| {
                Pos2::new(code_rect.left() + 40.0, editor_rect.top() + 40.0)
            });
            let screen = ctx.screen_rect();
            let mut pos = Pos2::new(anchor.x + 2.0, anchor.y + 4.0);
            pos.x = pos.x.min(screen.right() - POPUP_WIDTH - 8.0);
            pos.x = pos.x.max(screen.left() + 8.0);
            if pos.y + height > screen.bottom() - 8.0 {
                pos.y = (anchor.y - height - 22.0).max(screen.top() + 8.0);
            }
            let fade = self.completion.fade.value().clamp(0.0, 1.0);
            pos.y += (1.0 - fade) * -4.0;
            let alpha = (fade * 255.0) as u8;
            let rect = Rect::from_min_size(pos, Vec2::new(POPUP_WIDTH, height));

            egui::Area::new(Id::new("nodcode_autocomplete"))
                .order(Order::Foreground)
                .fixed_pos(pos)
                .interactable(true)
                .show(ctx, |ui| {
                    ui.set_min_size(Vec2::new(POPUP_WIDTH, height));
                    let painter = ui.painter().clone();
                    painter.rect_filled(
                        rect.translate(Vec2::new(0.0, 3.0)),
                        CornerRadius::same(5),
                        Color32::from_black_alpha(((alpha as f32) * 0.30) as u8),
                    );
                    painter.rect_filled(rect, CornerRadius::same(5), with_alpha(popup_bg(), alpha));
                    painter.rect_stroke(
                        rect,
                        CornerRadius::same(5),
                        Stroke::new(1.0_f32, with_alpha(popup_border(), alpha)),
                        StrokeKind::Inside,
                    );
                    for (index, item) in items.iter().enumerate() {
                        let row = Rect::from_min_size(
                            Pos2::new(
                                rect.left() + 1.0,
                                rect.top() + POPUP_PAD + index as f32 * POPUP_ROW,
                            ),
                            Vec2::new(rect.width() - 2.0, POPUP_ROW),
                        );
                        let response = ui.interact(
                            row,
                            Id::new(("nodcode_completion_row", index)),
                            Sense::click(),
                        );
                        if response.hovered() {
                            selected = index;
                            popup_hovered = true;
                        }
                        if response.clicked() {
                            clicked_completion = Some(index);
                        }
                        let is_selected = index == selected;
                        if is_selected {
                            painter.rect_filled(
                                row,
                                CornerRadius::same(3),
                                with_alpha(palette::accent_deep(), (alpha as f32 * 0.30) as u8),
                            );
                        }
                        let badge_rect = Rect::from_center_size(
                            Pos2::new(row.left() + 19.0, row.center().y),
                            Vec2::new(24.0, 13.0),
                        );
                        let badge_color = item.kind.color();
                        painter.rect_filled(
                            badge_rect,
                            CornerRadius::same(3),
                            with_alpha(badge_color, (alpha as f32 * 0.20) as u8),
                        );
                        painter.text(
                            badge_rect.center(),
                            Align2::CENTER_CENTER,
                            item.kind.badge(),
                            FontId::proportional(7.5),
                            with_alpha(badge_color, alpha),
                        );
                        painter.text(
                            Pos2::new(row.left() + 38.0, row.center().y),
                            Align2::LEFT_CENTER,
                            &item.label,
                            FontId::proportional(11.0),
                            with_alpha(
                                if is_selected {
                                    palette::text()
                                } else {
                                    palette::text_muted()
                                },
                                alpha,
                            ),
                        );
                    }
                });
            self.completion.selected = selected;
            if let Some(index) = clicked_completion {
                self.completion.selected = index;
                let _ = self.accept_completion(ctx, text_id);
            } else if self.completion.open && !editor_focused && !popup_hovered {
                self.clear_completion();
            }
        }

        // --- Status bar -----------------------------------------------------
        let status_painter = ui.painter_at(status_rect);
        status_painter.rect_filled(status_rect, 0.0, self.status_color());
        status_painter.line_segment(
            [status_rect.left_top(), status_rect.right_top()],
            Stroke::new(1.0_f32, palette::border()),
        );
        let status_font = FontId::proportional(9.5);
        let center_y = status_rect.center().y;
        status_painter.text(
            Pos2::new(status_rect.left() + 10.0, center_y),
            Align2::LEFT_CENTER,
            "NodCode",
            status_font.clone(),
            palette::accent(),
        );
        let left_text = if let Some(error) = &self.error {
            format!(" | {error}")
        } else {
            " | Ready".to_owned()
        };
        status_painter.text(
            Pos2::new(status_rect.left() + 54.0, center_y),
            Align2::LEFT_CENTER,
            left_text,
            status_font.clone(),
            if self.error.is_some() {
                palette::danger()
            } else {
                palette::text_muted()
            },
        );

        let mut right = status_rect.right() - 10.0;
        let terminal_rect = Rect::from_min_size(
            Pos2::new(right - 20.0, center_y - 8.0),
            Vec2::new(20.0, 16.0),
        );
        let terminal_response = ui.interact(
            terminal_rect,
            Id::new("nodcode_editor_terminal"),
            Sense::click(),
        );
        if terminal_response.hovered() {
            status_painter.rect_filled(
                terminal_rect,
                CornerRadius::same(3),
                palette::tile_hover(),
            );
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        icons::paint(
            &status_painter,
            terminal_rect.center(),
            10.0,
            if terminal_response.hovered() {
                palette::accent()
            } else {
                palette::text_muted()
            },
            Icon::Terminal,
        );
        if terminal_response.clicked() {
            action.terminal = true;
        }
        right = terminal_rect.left() - 8.0;

        let valid_width = 54.0;
        let pill_rect = Rect::from_min_size(
            Pos2::new(right - valid_width, center_y - 8.0),
            Vec2::new(valid_width, 16.0),
        );
        status_painter.rect_filled(
            pill_rect,
            CornerRadius::same(palette::RADIUS_TILE),
            palette::accent_deep().linear_multiply(0.45),
        );
        icons::paint(
            &status_painter,
            Pos2::new(pill_rect.left() + 9.0, pill_rect.center().y),
            8.0,
            if self.valid {
                palette::ok()
            } else {
                palette::danger()
            },
            if self.valid { Icon::Check } else { Icon::Close },
        );
        status_painter.text(
            Pos2::new(pill_rect.left() + 16.0, pill_rect.center().y),
            Align2::LEFT_CENTER,
            if self.valid { "Valid" } else { "Invalid" },
            status_font.clone(),
            if self.valid {
                palette::ok()
            } else {
                palette::danger()
            },
        );
        right = pill_rect.left() - 10.0;

        // Subtle experience pill: one click flips between Classic and Full.
        let mode_width = 58.0;
        let mode_rect = Rect::from_min_size(
            Pos2::new(right - mode_width, center_y - 8.0),
            Vec2::new(mode_width, 16.0),
        );
        let mode_response = ui.interact(
            mode_rect,
            Id::new("nodcode_editor_mode_pill"),
            Sense::click(),
        );
        status_painter.rect_filled(
            mode_rect,
            CornerRadius::same(palette::RADIUS_PILL),
            if mode_response.hovered() {
                palette::tile_hover()
            } else {
                palette::tile()
            },
        );
        status_painter.text(
            mode_rect.center(),
            Align2::CENTER_CENTER,
            if self.classic { "Classic" } else { "Full" },
            status_font.clone(),
            if self.classic {
                palette::accent()
            } else {
                palette::text_muted()
            },
        );
        if mode_response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if mode_response.clicked() {
            action.toggle_mode = true;
        }
        right = mode_rect.left() - 10.0;

        let errors = self.lsp.error_count();
        let warnings = self.lsp.warning_count();
        let mut segments: Vec<(String, Color32)> = vec![
            (self.language.name().to_owned(), palette::text_muted()),
            ("UTF-8".to_owned(), palette::text_muted()),
            (format!("Spaces: {}", fmt_num(4)), palette::text_muted()),
            (
                format!(
                    "Ln {}, Col {}",
                    fmt_num(cursor_line as u64),
                    fmt_num(cursor_col as u64)
                ),
                palette::text_muted(),
            ),
        ];
        if errors > 0 {
            let label = if errors == 1 {
                format!("{} error", fmt_num(1))
            } else {
                format!("{} errors", fmt_num(errors as u64))
            };
            segments.push((label, LSP_ERROR));
        }
        if warnings > 0 {
            let label = if warnings == 1 {
                format!("{} warning", fmt_num(1))
            } else {
                format!("{} warnings", fmt_num(warnings as u64))
            };
            segments.push((label, LSP_WARNING));
        }
        segments.push((self.lsp.status_label().to_owned(), palette::text_dim()));
        for (text, color) in segments {
            let width = text.chars().count() as f32 * 5.5;
            status_painter.text(
                Pos2::new(right - width, center_y),
                Align2::LEFT_CENTER,
                text,
                status_font.clone(),
                color,
            );
            right -= width + 14.0;
        }

        if let Some(target) = self.lsp.take_definition() {
            if self.path.as_deref() == Some(target.path.as_path()) {
                self.goto_line(target.line);
                ctx.request_repaint();
            } else {
                action.definition = Some((target.path, target.line));
            }
        }
        if self.lsp.wants_repaint() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }

        action
    }
}

/// Language formatter for the active file, if one applies.
fn formatter_for(path: &Path) -> Option<(&'static str, Vec<String>)> {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "rs" => Some((
            "rustfmt",
            vec!["--edition".to_owned(), "2021".to_owned()],
        )),
        "cpp" | "cc" | "cxx" | "c" | "h" | "hpp" => Some((
            "clang-format",
            vec![format!("-assume-filename={}", path.display())],
        )),
        "go" => Some(("gofmt", Vec::new())),
        _ => None,
    }
}

/// True when an executable is reachable on `PATH`.
fn command_exists(program: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {program} >/dev/null 2>&1"))
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// NodCode-style empty editor watermark with vector shortcut pills.
pub fn empty_watermark(
    ui: &mut egui::Ui,
    ctx: &Context,
    root_name: &str,
    files: u64,
) -> EmptyAction {
    let mut action = EmptyAction::default();
    let rect = ui.available_rect_before_wrap();
    if rect.width() < 160.0 || rect.height() < 120.0 {
        return action;
    }

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, palette::editor());

    let center_x = rect.center().x;
    let watermark_y = rect.top() + (rect.height() * 0.30).max(60.0);
    painter.text(
        Pos2::new(center_x, watermark_y),
        Align2::CENTER_CENTER,
        "NodCode",
        FontId::proportional(44.0),
        palette::border(),
    );
    painter.text(
        Pos2::new(center_x, watermark_y + 38.0),
        Align2::CENTER_CENTER,
        "No file open",
        FontId::proportional(13.0),
        palette::text_muted(),
    );
    painter.text(
        Pos2::new(center_x, watermark_y + 58.0),
        Align2::CENTER_CENTER,
        format!("{}  |  {} files", abbreviate(root_name, 34), fmt_num(files)),
        FontId::proportional(10.5),
        palette::text_dim(),
    );

    let pills = [
        ("New File", Icon::File, 104.0),
        ("New Folder", Icon::Folder, 116.0),
        ("Open Architecture Canvas", Icon::Canvas, 212.0),
    ];
    let gap = 8.0;
    let total: f32 = pills.iter().map(|(_, _, width)| *width).sum::<f32>()
        + gap * (pills.len() as f32 - 1.0);
    let mut x = center_x - total * 0.5;
    let y = watermark_y + 96.0;

    for (index, (label, icon, width)) in pills.iter().enumerate() {
        let pill = Rect::from_min_size(Pos2::new(x, y), Vec2::new(*width, 30.0));
        let response = ui.interact(
            pill,
            Id::new(("nodcode_empty_pill", index)),
            Sense::click(),
        );
        let hover = ctx.animate_bool_with_time(
            Id::new(("nodcode_empty_pill_glow", index)),
            response.hovered(),
            0.10,
        );
        let fill = Color32::from_rgb(
            (palette::tile().r() as f32
                + (palette::tile_hover().r() as f32 - palette::tile().r() as f32) * hover)
                as u8,
            (palette::tile().g() as f32
                + (palette::tile_hover().g() as f32 - palette::tile().g() as f32) * hover)
                as u8,
            (palette::tile().b() as f32
                + (palette::tile_hover().b() as f32 - palette::tile().b() as f32) * hover)
                as u8,
        );
        painter.rect_filled(pill, CornerRadius::same(4), fill);
        painter.rect_stroke(
            pill,
            CornerRadius::same(4),
            Stroke::new(
                1.0_f32,
                if hover > 0.5 {
                    palette::accent_alpha(120)
                } else {
                    palette::border()
                },
            ),
            StrokeKind::Inside,
        );
        let color = if response.hovered() {
            palette::text()
        } else {
            palette::text_muted()
        };
        icons::paint(
            &painter,
            Pos2::new(pill.left() + 16.0, pill.center().y),
            12.0,
            if response.hovered() {
                palette::accent()
            } else {
                color
            },
            *icon,
        );
        painter.text(
            Pos2::new(pill.left() + 28.0, pill.center().y),
            Align2::LEFT_CENTER,
            *label,
            FontId::proportional(11.0),
            color,
        );
        if response.clicked() {
            match index {
                0 => action.new_file = true,
                1 => action.new_folder = true,
                _ => action.open_canvas = true,
            }
        }
        if response.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        x += *width + gap;
    }

    action
}
