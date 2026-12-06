// NodBar: the dedicated NodCode agent surface.
//
// NodBar lives at the top-center of the workspace as a single morphing capsule.
// Collapsed it shows the live agent pulse, the active model, the context
// counter and the decoding speed. Clicking it morphs the same surface down into
// the 560 x 460 expanded card with the Chat, Stats, Models and Settings tabs.
// Motion runs on the shared 280 Hz spring in `animations`.
pub mod bar_models;
pub mod bar_stats;
pub mod expanded_chat;
pub mod pill_island;

use egui::{
    Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2,
};

use crate::modules::animations::{self, Transition};
use crate::modules::code_editor::CodeEditor;
use crate::modules::nod_harness::NodHarness;
use crate::modules::settings::SettingsTab;
use crate::modules::telemetry::sys_monitor::SystemMonitor;
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::palette;

use bar_stats::BarStats;
use expanded_chat::BarChat;
use pill_island::PillMorph;

/// Tabs of the expanded NodBar card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarTab {
    Chat,
    Stats,
    Models,
    Settings,
}

impl BarTab {
    /// Every tab in strip order.
    pub const ALL: [BarTab; 4] = [
        BarTab::Chat,
        BarTab::Stats,
        BarTab::Models,
        BarTab::Settings,
    ];

    /// Text drawn inside the segmented strip.
    pub fn label(self) -> &'static str {
        match self {
            BarTab::Chat => "Chat",
            BarTab::Stats => "Stats",
            BarTab::Models => "Models",
            BarTab::Settings => "Settings",
        }
    }

    /// Index used by the sliding tab indicator.
    pub fn index(self) -> usize {
        match self {
            BarTab::Chat => 0,
            BarTab::Stats => 1,
            BarTab::Models => 2,
            BarTab::Settings => 3,
        }
    }
}

/// Root NodBar state shared by the app shell.
pub struct NodBar {
    expanded: bool,
    tab: BarTab,
    morph: PillMorph,
    tab_slide: Transition,
    chat: BarChat,
    stats: BarStats,
    /// Expand the capsule automatically when an agent task starts.
    auto_expand: bool,
    /// Show the live decoding speed inside the collapsed pill.
    show_speed: bool,
    /// True after the user collapses the card during a turn. Streaming ticks
    /// never force it back open until the current turn finishes.
    user_dismissed_for_turn: bool,
    /// Full Settings tab requested by the Settings strip entry.
    settings_request: Option<SettingsTab>,
}

impl Default for NodBar {
    fn default() -> Self {
        Self::new()
    }
}

impl NodBar {
    /// Starts collapsed on the Chat tab.
    pub fn new() -> Self {
        Self {
            expanded: false,
            tab: BarTab::Chat,
            morph: PillMorph::new(),
            tab_slide: Transition::new(0.0, 22.0),
            chat: BarChat::default(),
            stats: BarStats::default(),
            auto_expand: true,
            show_speed: true,
            user_dismissed_for_turn: false,
            settings_request: None,
        }
    }

    /// Clears cached analytics and returns to the collapsed pill.
    ///
    /// Called when the active project changes, because the harness dataset is
    /// replaced with the new project's records.
    pub fn reset(&mut self) {
        self.expanded = false;
        self.tab = BarTab::Chat;
        self.morph = PillMorph::new();
        self.tab_slide.restart_from(0.0);
        self.chat = BarChat::default();
        self.stats = BarStats::default();
        self.user_dismissed_for_turn = false;
        self.settings_request = None;
    }

    /// Applies the persisted Interface tab preferences.
    pub fn set_preferences(&mut self, auto_expand: bool, show_speed: bool) {
        self.auto_expand = auto_expand;
        self.show_speed = show_speed;
    }

    /// Takes a pending request to open the full Settings center.
    pub fn take_settings_request(&mut self) -> Option<SettingsTab> {
        self.settings_request.take()
    }

    /// Toggles the capsule between collapsed and expanded.
    pub fn toggle(&mut self) {
        self.expanded = !self.expanded;
    }

    /// Morphs NodBar open on a specific tab, used by `.gguf` drag and drop.
    pub fn expand_to(&mut self, tab: BarTab) {
        self.expanded = true;
        self.tab = tab;
        self.user_dismissed_for_turn = false;
        self.morph.set_expanded(true);
    }

    /// Draws the top-center capsule over the workspace.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        harness: &mut NodHarness,
        editor: &mut CodeEditor,
        monitor: &SystemMonitor,
        harness_view_active: bool,
    ) {
        harness.poll_discovery();

        let turning = harness.is_busy() || harness.has_live_thinking();
        // A completed turn clears the dismissal so the next task may expand.
        if !turning {
            self.user_dismissed_for_turn = false;
        }

        // The full NodHarness chat surface owns the conversation, so NodBar
        // stays a compact top pill there and never steals the layout.
        if harness_view_active {
            self.expanded = false;
        } else if self.auto_expand && turning && !self.user_dismissed_for_turn {
            // Interface tab preference: open the card when a task starts.
            self.expanded = true;
        }

        let dt = animations::dt(ctx);
        self.morph.set_expanded(self.expanded);
        let mut active = self.morph.update(dt);
        self.tab_slide.set(self.tab.index() as f32);
        active |= self.tab_slide.update(dt);

        // Rebuild the cached analytics whenever the dataset grows. The docked
        // stats filter can shrink the public total, so only growth triggers a
        // rebuild and the disk is never read on a steady frame.
        let completions = harness.stats.totals.completions;
        if completions > self.stats.completions() {
            self.stats = BarStats::build(&harness.db.records());
            active = true;
        }

        if self.expanded
            && ctx.input_mut(|input| {
                input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
            })
        {
            self.expanded = false;
            self.user_dismissed_for_turn = true;
            ctx.request_repaint();
        }

        let size = self.morph.size();
        let radius = self.morph.radius();
        let screen = ctx.screen_rect();
        let x = (screen.center().x - size.x * 0.5)
            .clamp(screen.left() + 8.0, (screen.right() - size.x - 8.0).max(screen.left()));
        let pos = Pos2::new(x, screen.top() + palette::TITLE_BAR_HEIGHT + 8.0);

        let mut collapse = false;
        let area = egui::Area::new(Id::new("nod_bar_top_capsule"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .movable(false)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                pill_island::paint_shell(ui.painter(), rect, radius);

                let progress = self.morph.progress();
                let fade = (1.0 - progress * 2.4).clamp(0.0, 1.0);
                if fade > 0.01 {
                    pill_island::capsule(
                        ui,
                        rect,
                        harness,
                        monitor,
                        self.morph.pulse(),
                        (fade * 255.0) as u8,
                        self.show_speed,
                    );
                }

                // The collapsed pill is the morph trigger. Once the card is
                // open the tab strip and content own the pointer.
                if progress < 0.55 {
                    let hit = ui.interact(rect, Id::new("nod_bar_pill_hit"), Sense::click());
                    if hit.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if hit.clicked() && !harness_view_active {
                        self.expanded = true;
                        self.user_dismissed_for_turn = false;
                        active = true;
                    }
                }

                if progress > 0.01 {
                    let inner = rect.shrink(12.0);
                    let strip =
                        Rect::from_min_size(inner.min, Vec2::new(inner.width(), 30.0));
                    let (next_tab, collapsed) = self.tab_strip(ui, strip);
                    if let Some(tab) = next_tab {
                        if tab == BarTab::Settings {
                            // The strip Settings entry is a launcher for the
                            // full control center, opened on the model tab that
                            // owns the NodBar model profile controls.
                            self.settings_request = Some(SettingsTab::Models);
                            collapse = true;
                        } else {
                            self.tab = tab;
                        }
                        active = true;
                    }
                    if collapsed {
                        collapse = true;
                    }

                    // Expanded header keeps the live RAM sparkline visible
                    // above the tab content, matching the collapsed pill.
                    let ram_row = Rect::from_min_size(
                        egui::pos2(inner.left(), strip.bottom() + 7.0),
                        Vec2::new(inner.width(), 18.0),
                    );
                    pill_island::expanded_ram(
                        ui,
                        ram_row,
                        monitor,
                        (progress.clamp(0.0, 1.0) * 255.0) as u8,
                    );

                    if inner.height() > 240.0 {
                        let content = Rect::from_min_max(
                            egui::pos2(inner.left(), ram_row.bottom() + 7.0),
                            inner.max,
                        );
                        ui.scope_builder(
                            egui::UiBuilder::new().max_rect(content),
                            |ui| {
                                ui.set_clip_rect(content);
                                ui.set_width(content.width());
                                match self.tab {
                                    BarTab::Chat => {
                                        if expanded_chat::show(
                                            ui,
                                            harness,
                                            editor,
                                            &mut self.chat,
                                        ) {
                                            active = true;
                                        }
                                    }
                                    BarTab::Stats => self.stats.show(ui),
                                    BarTab::Models => bar_models::show(ui, harness),
                                    BarTab::Settings => expanded_chat::settings(ui, harness),
                                }
                            },
                        );
                    }
                }
            });

        // Clicking anywhere outside the open card collapses it at once, even
        // while tokens are actively streaming.
        if self.expanded && !collapse {
            let pointer = ctx.input(|input| input.pointer.interact_pos());
            let clicked = ctx.input(|input| input.pointer.any_click());
            if clicked && pointer.map(|pos| !area.response.rect.contains(pos)).unwrap_or(false) {
                collapse = true;
            }
        }

        if collapse {
            self.expanded = false;
            self.user_dismissed_for_turn = true;
            ctx.request_repaint();
        }
        animations::repaint_while(
            ctx,
            active || harness.has_live_thinking() || harness.is_busy(),
        );
    }

    /// Draws the top segmented tab strip and the collapse control.
    fn tab_strip(&mut self, ui: &mut egui::Ui, rect: Rect) -> (Option<BarTab>, bool) {
        let painter = ui.painter().with_clip_rect(rect);
        let capsule = CornerRadius::same(255);
        painter.rect_filled(rect, capsule, Color32::from_rgb(0x13, 0x12, 0x1C));
        painter.rect_stroke(
            rect,
            capsule,
            Stroke::new(1.0_f32, with_alpha(palette::border(), 200)),
            StrokeKind::Inside,
        );

        let collapse_width = 30.0;
        let tabs_width = (rect.width() - collapse_width - 8.0).max(80.0);
        let segment = tabs_width / BarTab::ALL.len() as f32;
        let slide = self
            .tab_slide
            .value()
            .clamp(0.0, BarTab::ALL.len() as f32 - 1.0);
        let indicator = Rect::from_min_size(
            egui::pos2(rect.left() + 3.0 + slide * segment, rect.top() + 3.0),
            Vec2::new((segment - 6.0).max(4.0), rect.height() - 6.0),
        );
        painter.rect_filled(indicator, capsule, palette::accent_deep());

        let mut clicked = None;
        for (index, tab) in BarTab::ALL.iter().enumerate() {
            let segment_rect = Rect::from_min_size(
                egui::pos2(rect.left() + index as f32 * segment, rect.top()),
                Vec2::new(segment, rect.height()),
            );
            let response = ui.interact(
                segment_rect,
                Id::new(("nod_bar_tab", index)),
                Sense::click(),
            );
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.clicked() {
                clicked = Some(*tab);
            }
            let selected = *tab == self.tab;
            painter.text(
                segment_rect.center(),
                Align2::CENTER_CENTER,
                tab.label(),
                FontId::proportional(10.0),
                if selected {
                    Color32::WHITE
                } else {
                    palette::text_muted()
                },
            );
        }

        let button = Rect::from_min_size(
            egui::pos2(
                rect.right() - collapse_width - 2.0,
                rect.top() + 3.0,
            ),
            Vec2::new(collapse_width - 4.0, rect.height() - 6.0),
        );
        let response = ui.interact(
            button,
            Id::new("nod_bar_collapse"),
            Sense::click(),
        );
        if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            painter.rect_filled(button, CornerRadius::same(255), palette::tile_hover());
        }
        icons::paint(
            &painter,
            button.center(),
            12.0,
            palette::text_muted(),
            Icon::ChevronUp,
        );

        (clicked, response.clicked())
    }
}

/// Applies a global alpha to an existing color.
fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    let scaled = (color.a() as u16 * alpha as u16 / 255) as u8;
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), scaled)
}
