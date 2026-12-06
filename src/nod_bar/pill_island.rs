// NodBar collapsed capsule: geometry springs and the obsidian pill surface.
//
// `PillMorph` owns the 280 Hz spring that drives every dimension of the
// morphing container, so the collapsed pill and the expanded card are the same
// surface. The capsule content stays deliberately compact: a live agent pulse,
// the active model badge, a context counter and the current tok/s speed, plus a
// glowing progress rail while a goal or a tool execution is running.
use std::collections::VecDeque;

use egui::{Align2, Color32, CornerRadius, FontId, Rect, Stroke, StrokeKind, Vec2};

use crate::modules::animations;
use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::nod_harness::NodHarness;
use crate::modules::telemetry::sys_monitor::SystemMonitor;
use crate::modules::theme::palette;

/// Collapsed pill width.
pub const PILL_WIDTH: f32 = 384.0;
/// Collapsed pill height.
pub const PILL_HEIGHT: f32 = 34.0;
/// Expanded card width.
pub const CARD_WIDTH: f32 = 560.0;
/// Expanded card height.
pub const CARD_HEIGHT: f32 = 460.0;
/// Fully rounded capsule radius.
pub const PILL_RADIUS: u8 = 255;
/// Expanded card corner radius.
pub const CARD_RADIUS: u8 = 24;
/// Deep obsidian capsule fill.
pub const PILL_FILL: Color32 = Color32::from_rgb(0x0A, 0x0A, 0x0F);
/// Structural capsule border.
pub const PILL_BORDER: Color32 = Color32::from_rgb(0x2A, 0x27, 0x3D);

/// 280 Hz spring state for the morphing top capsule.
pub struct PillMorph {
    /// 0.0 collapsed pill, 1.0 expanded card.
    progress: f32,
    velocity: f32,
    target: f32,
    /// Advanced every frame for the agent pulse.
    pulse: f32,
}

impl Default for PillMorph {
    fn default() -> Self {
        Self::new()
    }
}

impl PillMorph {
    /// Starts fully collapsed.
    pub fn new() -> Self {
        Self {
            progress: 0.0,
            velocity: 0.0,
            target: 0.0,
            pulse: 0.0,
        }
    }

    /// Requests the expanded or collapsed state.
    pub fn set_expanded(&mut self, expanded: bool) {
        self.target = if expanded { 1.0 } else { 0.0 };
    }

    /// Advances the spring and the pulse clock by one frame.
    ///
    /// Returns true while the spring is still moving so the caller can request
    /// another frame without repainting forever.
    pub fn update(&mut self, dt: f32) -> bool {
        animations::spring_step(
            &mut self.progress,
            &mut self.velocity,
            self.target,
            animations::STIFFNESS,
            dt,
        );
        self.progress = self.progress.clamp(0.0, 1.0);
        self.pulse = (self.pulse + dt * 2.6) % std::f32::consts::TAU;
        (self.progress - self.target).abs() > 0.0015 || self.velocity.abs() > 0.02
    }

    /// Eased 0..1 expansion used for fades and clipping.
    pub fn progress(&self) -> f32 {
        let t = self.progress.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// Current animated pulse angle in radians.
    pub fn pulse(&self) -> f32 {
        self.pulse
    }

    /// Animated container size.
    pub fn size(&self) -> Vec2 {
        let p = self.progress();
        Vec2::new(
            PILL_WIDTH + (CARD_WIDTH - PILL_WIDTH) * p,
            PILL_HEIGHT + (CARD_HEIGHT - PILL_HEIGHT) * p,
        )
    }

    /// Animated corner radius between the capsule and the card squircle.
    pub fn radius(&self) -> u8 {
        let p = self.progress();
        let radius = PILL_RADIUS as f32 + (CARD_RADIUS as f32 - PILL_RADIUS as f32) * p;
        radius.clamp(CARD_RADIUS as f32, PILL_RADIUS as f32) as u8
    }
}

/// Paints the obsidian shell with its layered soft drop shadow.
pub fn paint_shell(painter: &egui::Painter, rect: Rect, radius: u8) {
    let corner = CornerRadius::same(radius);
    // Three stacked translucent layers approximate a wide soft shadow without
    // a blur pass, which keeps the 280 Hz frame budget intact.
    for layer in 0..3 {
        let step = layer as f32;
        let shadow = rect
            .translate(Vec2::new(0.0, 5.0 + step * 5.0))
            .expand(9.0 - step * 3.0);
        painter.rect_filled(
            shadow,
            corner,
            Color32::from_black_alpha(10 + layer as u8 * 4),
        );
    }
    painter.rect_filled(rect, corner, PILL_FILL);
    painter.rect_stroke(
        rect,
        corner,
        Stroke::new(1.0_f32, PILL_BORDER),
        StrokeKind::Inside,
    );
}

/// Paints the collapsed capsule content with the given fade alpha.
pub fn capsule(
    ui: &egui::Ui,
    rect: Rect,
    harness: &NodHarness,
    monitor: &SystemMonitor,
    pulse: f32,
    alpha: u8,
    show_speed: bool,
) {
    if alpha == 0 {
        return;
    }
    let painter = ui.painter().with_clip_rect(rect);
    let center_y = rect.center().y;
    let left = rect.left();
    let model = harness
        .selected_model()
        .map(|model| model.name.clone())
        .or_else(|| {
            harness.gguf.as_ref().and_then(|file| {
                file.path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
            })
        })
        .unwrap_or_else(|| "No model".to_owned());
    let running = harness.is_busy()
        || harness.has_live_thinking()
        || harness
            .mode
            .plan
            .as_ref()
            .map(|plan| !plan.completed)
            .unwrap_or(false);
    let dot_color = if running {
        palette::accent()
    } else {
        palette::ok()
    };

    // Animated agent pulse on the left.
    let wobble = pulse.sin() * 0.5 + 0.5;
    let glow = 8.0 + wobble * 3.0;
    painter.circle_filled(
        egui::pos2(left + 17.0, center_y),
        glow,
        with_alpha(dot_color, (alpha as f32 * 0.22) as u8),
    );
    painter.circle_filled(
        egui::pos2(left + 17.0, center_y),
        3.2 + wobble * 0.9,
        with_alpha(dot_color, alpha),
    );

    // Active model badge.
    let badge = Rect::from_min_size(
        egui::pos2(left + 29.0, center_y - 10.0),
        Vec2::new(104.0, 20.0),
    );
    painter.rect_filled(
        badge,
        CornerRadius::same(palette::RADIUS_PILL),
        Color32::from_rgb(0x16, 0x15, 0x1F),
    );
    painter.rect_stroke(
        badge,
        CornerRadius::same(palette::RADIUS_PILL),
        Stroke::new(1.0_f32, with_alpha(palette::accent(), (alpha as f32 * 0.32) as u8)),
        StrokeKind::Inside,
    );
    painter.text(
        badge.center(),
        Align2::CENTER_CENTER,
        truncate(&model, 17),
        FontId::proportional(9.5),
        with_alpha(palette::text(), alpha),
    );

    // Live white context ring plus the streaming token counter.
    let limit = harness.context_limit().max(1);
    let streaming = live_tokens(harness);
    let used = harness.live_context.saturating_add(streaming);
    let fill = (used as f32 / limit as f32).clamp(0.0, 1.0);
    let ring_center = egui::pos2(left + 145.0, center_y);
    context_ring(&painter, ring_center, fill, alpha);
    painter.text(
        egui::pos2(left + 156.0, center_y),
        Align2::LEFT_CENTER,
        format!("{} tok", fmt_num(streaming)),
        FontId::proportional(8.8),
        with_alpha(palette::text(), alpha),
    );

    // Live process RAM sparkline paired with the exact resident size.
    let graph = Rect::from_min_size(
        egui::pos2(left + 214.0, center_y - 8.0),
        Vec2::new(44.0, 16.0),
    );
    ram_graph(
        &painter,
        graph,
        monitor.ram_history(),
        with_alpha(palette::accent(), alpha),
    );
    painter.text(
        egui::pos2(graph.right() + 6.0, center_y),
        Align2::LEFT_CENTER,
        fmt_bytes(monitor.rss_bytes()),
        FontId::proportional(8.8),
        with_alpha(palette::text_muted(), alpha),
    );

    // Live decoding speed on the right, hidden by the Interface preference.
    if show_speed {
        let speed = harness.live_tokens_per_second.max(0.0).round() as u64;
        painter.text(
            egui::pos2(rect.right() - 13.0, center_y),
            Align2::RIGHT_CENTER,
            format!("{} tok/s", fmt_num(speed)),
            FontId::proportional(9.5),
            with_alpha(palette::accent(), alpha),
        );
    }

    // Glowing bottom rail while a goal or an agent step is active.
    let fraction = harness
        .mode
        .plan
        .as_ref()
        .filter(|plan| !plan.completed)
        .map(|plan| plan.fraction());
    let thinking = harness.has_live_thinking() || harness.is_busy();
    if fraction.is_some() || thinking {
        let track = Rect::from_min_max(
            egui::pos2(left + 12.0, rect.bottom() - 3.0),
            egui::pos2(rect.right() - 12.0, rect.bottom() - 1.0),
        );
        painter.rect_filled(track, CornerRadius::same(1), with_alpha(palette::border(), alpha));
        let fill = match fraction {
            Some(value) => Rect::from_min_max(
                track.min,
                egui::pos2(track.left() + track.width() * value.clamp(0.0, 1.0), track.bottom()),
            ),
            None => {
                let span = track.width().max(1.0);
                let travel = ((pulse.sin() * 0.5 + 0.5) * (span - 60.0)).max(0.0);
                Rect::from_min_max(
                    egui::pos2(track.left() + travel, track.top()),
                    egui::pos2(track.left() + travel + 60.0, track.bottom()),
                )
            }
        };
        painter.rect_filled(
            fill.expand(1.0),
            CornerRadius::same(2),
            with_alpha(palette::accent(), (alpha as f32 * 0.25) as u8),
        );
        painter.rect_filled(
            fill,
            CornerRadius::same(1),
            with_alpha(palette::accent(), alpha),
        );
    }
}

/// Approximate tokens produced by the turn that is currently streaming.
fn live_tokens(harness: &NodHarness) -> u64 {
    let Some(item) = harness.feed.iter().rev().find(|item| {
        matches!(
            item.role,
            crate::modules::nod_harness::FeedRole::Assistant
        )
    }) else {
        return 0;
    };
    if harness.is_busy() || harness.has_live_thinking() {
        let think = item
            .think
            .as_ref()
            .map(|block| block.text.chars().count())
            .unwrap_or(0);
        (item.text.chars().count().saturating_add(think) / 4) as u64
    } else {
        item.output_tokens
    }
}

/// Paints the 14px white context progress ring as smooth arc segments.
fn context_ring(painter: &egui::Painter, center: egui::Pos2, fill: f32, alpha: u8) {
    // Centerline radius that keeps the outer diameter at 14.0px.
    let radius = 6.15;
    painter.circle_stroke(
        center,
        radius,
        Stroke::new(
            1.4_f32,
            with_alpha(Color32::WHITE, (alpha as f32 * 0.16) as u8),
        ),
    );
    let ratio = fill.clamp(0.0, 1.0);
    if ratio <= 0.001 {
        return;
    }
    let steps = ((ratio * 48.0).ceil() as usize).max(2);
    let mut points = Vec::with_capacity(steps + 1);
    for step in 0..=steps {
        let angle = -std::f32::consts::FRAC_PI_2
            + std::f32::consts::TAU * ratio * (step as f32 / steps as f32);
        points.push(center + Vec2::new(angle.cos() * radius, angle.sin() * radius));
    }
    painter.add(egui::Shape::line(
        points,
        Stroke::new(1.7_f32, with_alpha(Color32::WHITE, alpha)),
    ));
}

/// Paints a crisp miniature area/line sparkline of resident memory.
///
/// The fill is emitted as adjacent convex quads so concave RSS dips stay
/// correct without a tessellation pass, and at most 64 points are drawn.
pub fn ram_graph(
    painter: &egui::Painter,
    rect: Rect,
    samples: &VecDeque<u64>,
    color: Color32,
) {
    if rect.width() < 4.0 || rect.height() < 3.0 {
        return;
    }
    painter.rect_filled(
        rect,
        CornerRadius::same(3),
        Color32::from_rgba_unmultiplied(0, 0, 0, 28),
    );
    if samples.len() < 2 {
        painter.line_segment(
            [
                egui::pos2(rect.left() + 2.0, rect.bottom() - 1.5),
                egui::pos2(rect.right() - 2.0, rect.bottom() - 1.5),
            ],
            Stroke::new(1.0_f32, color),
        );
        return;
    }

    let count = samples.len();
    let max = samples.iter().copied().max().unwrap_or(0).max(1) as f32;
    let stride = (count / 64).max(1);
    let mut points = Vec::with_capacity(count / stride + 2);
    let mut index = 0;
    while index < count {
        let x = rect.left() + rect.width() * index as f32 / (count - 1) as f32;
        let y = rect.bottom()
            - 1.0
            - (samples[index] as f32 / max) * (rect.height() - 2.0).max(1.0);
        points.push(egui::pos2(x, y));
        index += stride;
    }
    let last_x = rect.right() - 0.5;
    let last_y = rect.bottom()
        - 1.0
        - (samples[count - 1] as f32 / max) * (rect.height() - 2.0).max(1.0);
    if points.last().map(|point| point.x < last_x - 0.5).unwrap_or(true) {
        points.push(egui::pos2(last_x, last_y));
    }

    let fill = Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        (color.a() as f32 * 0.16) as u8,
    );
    for pair in points.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if b.x <= a.x {
            continue;
        }
        painter.add(egui::Shape::convex_polygon(
            vec![
                a,
                b,
                egui::pos2(b.x, rect.bottom()),
                egui::pos2(a.x, rect.bottom()),
            ],
            fill,
            Stroke::NONE,
        ));
    }
    painter.add(egui::Shape::line(
        points,
        Stroke::new(1.2_f32, color),
    ));
}

/// Paints the RAM sparkline strip inside the expanded NodBar header.
pub fn expanded_ram(ui: &egui::Ui, rect: Rect, monitor: &SystemMonitor, alpha: u8) {
    if alpha == 0 || rect.height() < 6.0 {
        return;
    }
    let painter = ui.painter().with_clip_rect(rect);
    painter.text(
        egui::pos2(rect.left(), rect.center().y),
        Align2::LEFT_CENTER,
        "RAM",
        FontId::proportional(8.5),
        with_alpha(palette::text_dim(), alpha),
    );
    let graph = Rect::from_min_size(
        egui::pos2(rect.left() + 28.0, rect.center().y - 8.0),
        Vec2::new(96.0, 16.0),
    );
    ram_graph(
        &painter,
        graph,
        monitor.ram_history(),
        with_alpha(palette::accent(), alpha),
    );
    painter.text(
        egui::pos2(graph.right() + 7.0, rect.center().y),
        Align2::LEFT_CENTER,
        fmt_bytes(monitor.rss_bytes()),
        FontId::proportional(9.0),
        with_alpha(palette::text(), alpha),
    );
    painter.text(
        egui::pos2(graph.right() + 84.0, rect.center().y),
        Align2::LEFT_CENTER,
        format!("peak {}", fmt_bytes(monitor.peak_bytes())),
        FontId::proportional(8.5),
        with_alpha(palette::text_dim(), alpha),
    );
    painter.text(
        egui::pos2(rect.right(), rect.center().y),
        Align2::RIGHT_CENTER,
        format!(
            "CPU {} % | {} % peak",
            fmt_num(monitor.cpu_pct().round().max(0.0) as u64),
            fmt_num(fmt_num_percent(monitor))
        ),
        FontId::proportional(8.5),
        with_alpha(palette::text_muted(), alpha),
    );
}

/// Rounded peak process CPU percentage from the ring buffer.
fn fmt_num_percent(monitor: &SystemMonitor) -> u64 {
    monitor
        .cpu_history()
        .iter()
        .copied()
        .fold(0.0_f32, f32::max)
        .round()
        .max(0.0) as u64
}

/// Applies a global alpha to an existing color.
fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    let scaled = (color.a() as u16 * alpha as u16 / 255) as u8;
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), scaled)
}

/// Truncates a label with an ellipsis so the capsule never overflows.
fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_owned();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
