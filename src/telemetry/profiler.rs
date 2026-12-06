// Google / Firefox style frame and execution layer profiler.
//
// The injected page bridge posts batched frame timings, long task durations,
// execution layer timings, DOM statistics, listener and timer snapshots and JS
// heap usage to the preview runner. This module keeps the rolling history,
// renders the profiler drawer and turns a finished session into the summary
// that is written to `telemetry::db` when the preview exits.
use std::collections::VecDeque;
use std::time::Instant;

use egui::{Align, Align2, Color32, CornerRadius, Layout, Rect, RichText, Sense, Stroke, StrokeKind};
use serde::Deserialize;

use crate::modules::animations;
use crate::modules::fmt_num::{fmt_bytes, fmt_num, fmt_zoom};
use crate::modules::theme::{self, palette};

/// Number of frame samples kept by the live frame time strip.
pub const STRIP_FRAMES: usize = 280;
/// Display refresh target that defines the green frame budget.
pub const TARGET_FPS: f32 = 280.0;
/// Green frame budget for a 280 Hz display, in milliseconds.
pub const GREEN_FRAME_MS: f32 = 3.5;
/// Yellow frame budget, in milliseconds.
pub const YELLOW_FRAME_MS: f32 = 16.0;
/// Highest frame rate a sample may report.
const MAX_FPS: f32 = TARGET_FPS;
/// Smallest frame delta that produces a usable sample, in seconds.
const MIN_DELTA: f32 = 0.000_1;
/// Content width of the profiler drawer.
const DRAWER_WIDTH: f32 = 322.0;
/// Execution layer colors.
const LAYOUT_COLOR: Color32 = Color32::from_rgb(0x5C, 0x9C, 0xF5);
const PAINT_COLOR: Color32 = Color32::from_rgb(0xFF, 0x9F, 0x45);
const IDLE_COLOR: Color32 = Color32::from_rgb(0x3A, 0x38, 0x50);
/// Dim threshold lines drawn over the frame strip.
const GREEN_GUIDE: Color32 = Color32::from_rgb(0x2C, 0x4A, 0x38);
const YELLOW_GUIDE: Color32 = Color32::from_rgb(0x5A, 0x4A, 0x24);
/// Readable labels that sit on the frame strip guide lines.
const GREEN_GUIDE_TEXT: Color32 = Color32::from_rgb(0x6F, 0xC2, 0x8A);
const YELLOW_GUIDE_TEXT: Color32 = Color32::from_rgb(0xD8, 0xB4, 0x5A);

/// One event listener family reported by the page bridge.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ListenerStat {
    /// DOM event name, for example `click`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Number of registered listeners for that event.
    pub count: u64,
}

/// One active timer family reported by the page bridge.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct TimerStat {
    /// Timer kind, `timeout` or `interval`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Declared delay in milliseconds.
    pub interval_ms: f32,
    /// Number of active timers with that delay.
    pub count: u64,
}

/// One telemetry batch posted by the injected page bridge.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ProfileSample {
    /// Frame deltas measured during the reporting window, in milliseconds.
    pub frames: Vec<f32>,
    /// Average frame rate of the reporting window.
    pub fps: f32,
    /// Average JS execution time per frame, in milliseconds.
    pub js_ms: f32,
    /// Average style and layout time per frame, in milliseconds.
    pub layout_ms: f32,
    /// True when style and layout time was measured from long animation frames.
    pub layout_measured: bool,
    /// Average paint and composite time per frame, in milliseconds.
    pub paint_ms: f32,
    /// True when the frame commit span was measured after the last paint.
    pub paint_measured: bool,
    /// Average idle and GPU wait time per frame, in milliseconds.
    pub idle_ms: f32,
    /// Long tasks observed during the reporting window.
    pub long_tasks: u64,
    /// Live DOM node count.
    pub dom_nodes: u64,
    /// Exact number of registered event listeners.
    pub listener_total: u64,
    /// Registered event listener families.
    pub listeners: Vec<ListenerStat>,
    /// Exact number of active timers.
    pub timer_total: u64,
    /// Active timers.
    pub timers: Vec<TimerStat>,
    /// JS heap usage in bytes.
    pub heap_bytes: u64,
}

/// Measured result of one finished preview session.
pub struct PreviewCapture {
    /// Active preview duration in seconds.
    pub seconds: u64,
    /// Highest frame rate measured during the session.
    pub peak_fps: f32,
    /// Mean frame rate across the session.
    pub average_fps: f32,
    /// Mean frame time across the session, in milliseconds.
    pub average_frame_ms: f32,
    /// Mean JS execution time per frame, in milliseconds.
    pub js_ms: f32,
    /// Mean style and layout time per frame, in milliseconds.
    pub layout_ms: f32,
    /// Mean paint and composite time per frame, in milliseconds.
    pub paint_ms: f32,
    /// Mean idle and GPU wait time per frame, in milliseconds.
    pub idle_ms: f32,
    /// Long tasks observed during the session.
    pub long_tasks: u64,
    /// Highest JS heap usage observed, in bytes.
    pub peak_heap_bytes: u64,
    /// True when the peak memory value is the renderer resident set size.
    pub memory_is_rss: bool,
    /// DOM node count at the end of the session.
    pub dom_nodes: u64,
}

impl PreviewCapture {
    /// One compact log line appended to the stored browser session.
    pub fn summary(&self) -> String {
        let memory_label = if self.memory_is_rss {
            "renderer rss"
        } else {
            "js heap"
        };
        format!(
            "profiler | {} fps avg | {} fps peak | frame {} | js {} | style {} | paint {} | idle {} | long tasks {} | {} {} | dom {}",
            fmt_num(self.average_fps.round().max(0.0) as u64),
            fmt_num(self.peak_fps.round().max(0.0) as u64),
            fmt_ms(self.average_frame_ms),
            fmt_ms(self.js_ms),
            fmt_ms(self.layout_ms),
            fmt_ms(self.paint_ms),
            fmt_ms(self.idle_ms),
            fmt_num(self.long_tasks),
            memory_label,
            fmt_bytes(self.peak_heap_bytes),
            fmt_num(self.dom_nodes),
        )
    }
}

/// Drawer animation and visibility state.
struct ProfilerDrawer {
    open: bool,
    slide: animations::Transition,
}

impl Default for ProfilerDrawer {
    fn default() -> Self {
        Self {
            open: false,
            slide: animations::Transition::new(0.0, 18.0),
        }
    }
}

/// Rolling frame and execution layer history of one preview session.
pub struct PreviewProfiler {
    started: Option<Instant>,
    peak_fps: f32,
    frames: VecDeque<f32>,
    latest: ProfileSample,
    long_tasks: u64,
    heap_peak: u64,
    /// True when the live memory figure comes from the renderer RSS.
    memory_is_rss: bool,
    samples: u64,
    fps_sum: f64,
    fps_count: u64,
    frame_sum: f64,
    frame_count: u64,
    js_sum: f64,
    layout_sum: f64,
    paint_sum: f64,
    idle_sum: f64,
    drawer: ProfilerDrawer,
}

impl Default for PreviewProfiler {
    fn default() -> Self {
        Self {
            started: None,
            peak_fps: 0.0,
            frames: VecDeque::with_capacity(STRIP_FRAMES),
            latest: ProfileSample::default(),
            long_tasks: 0,
            heap_peak: 0,
            memory_is_rss: false,
            samples: 0,
            fps_sum: 0.0,
            fps_count: 0,
            frame_sum: 0.0,
            frame_count: 0,
            js_sum: 0.0,
            layout_sum: 0.0,
            paint_sum: 0.0,
            idle_sum: 0.0,
            drawer: ProfilerDrawer::default(),
        }
    }
}

impl PreviewProfiler {
    /// Starts a new preview session and clears the previous history.
    pub fn start(&mut self) {
        self.started = Some(Instant::now());
        self.peak_fps = 0.0;
        self.frames.clear();
        self.latest = ProfileSample::default();
        self.long_tasks = 0;
        self.heap_peak = 0;
        self.memory_is_rss = false;
        self.samples = 0;
        self.fps_sum = 0.0;
        self.fps_count = 0;
        self.frame_sum = 0.0;
        self.frame_count = 0;
        self.js_sum = 0.0;
        self.layout_sum = 0.0;
        self.paint_sum = 0.0;
        self.idle_sum = 0.0;
    }

    /// Samples one app frame delta as a fallback when no bridge data arrives.
    pub fn sample(&mut self, dt: f32) {
        if self.started.is_none() || dt < MIN_DELTA {
            return;
        }
        let fps = (1.0 / dt).min(MAX_FPS);
        self.peak_fps = self.peak_fps.max(fps);
        self.fps_sum += fps as f64;
        self.fps_count += 1;
        if self.samples == 0 {
            self.push_frame(dt * 1000.0);
        }
    }

    /// Merges one telemetry batch posted by the page bridge.
    pub fn ingest(&mut self, mut sample: ProfileSample) {
        if self.started.is_none() {
            return;
        }

        // WebKitGTK exposes no `performance.memory`, so the bridge reports zero.
        // Substitute the live renderer RSS and label it honestly in the drawer.
        if sample.heap_bytes == 0 {
            if let Some(rss) = process_rss_bytes() {
                sample.heap_bytes = rss;
                self.memory_is_rss = true;
            } else {
                self.memory_is_rss = false;
            }
        } else {
            self.memory_is_rss = false;
        }

        for frame in &sample.frames {
            self.push_frame(*frame);
        }

        let average_frame = if sample.frames.is_empty() {
            0.0
        } else {
            sample.frames.iter().sum::<f32>() / sample.frames.len() as f32
        };
        let fps = if sample.fps > 0.0 {
            sample.fps
        } else if average_frame > 0.0 {
            1000.0 / average_frame
        } else {
            0.0
        };

        self.peak_fps = self.peak_fps.max(fps.min(MAX_FPS));
        if fps > 0.0 {
            self.fps_sum += fps as f64;
            self.fps_count += 1;
        }
        if average_frame > 0.0 {
            self.frame_sum += average_frame as f64;
            self.frame_count += 1;
        }

        self.js_sum += sane(sample.js_ms, YELLOW_FRAME_MS) as f64;
        self.layout_sum += sane(sample.layout_ms, YELLOW_FRAME_MS) as f64;
        self.paint_sum += sane(sample.paint_ms, YELLOW_FRAME_MS) as f64;
        self.idle_sum += sane(sample.idle_ms, YELLOW_FRAME_MS * 4.0) as f64;
        self.samples += 1;

        self.long_tasks = self.long_tasks.saturating_add(sample.long_tasks);
        self.heap_peak = self.heap_peak.max(sample.heap_bytes);
        self.latest = sample;
    }

    /// Ends the session and returns its measured runtime, if one was active.
    pub fn finish(&mut self) -> Option<PreviewCapture> {
        let started = self.started.take()?;
        Some(PreviewCapture {
            seconds: started.elapsed().as_secs(),
            peak_fps: self.peak_fps,
            average_fps: mean(self.fps_sum, self.fps_count),
            average_frame_ms: mean(self.frame_sum, self.frame_count),
            js_ms: mean(self.js_sum, self.samples),
            layout_ms: mean(self.layout_sum, self.samples),
            paint_ms: mean(self.paint_sum, self.samples),
            idle_ms: mean(self.idle_sum, self.samples),
            long_tasks: self.long_tasks,
            peak_heap_bytes: self.heap_peak,
            memory_is_rss: self.memory_is_rss,
            dom_nodes: self.latest.dom_nodes,
        })
    }

    /// Shows or hides the profiler drawer.
    pub fn toggle(&mut self) {
        self.drawer.open = !self.drawer.open;
    }

    /// True while the profiler is open or still animating.
    pub fn active(&self) -> bool {
        self.drawer.open || self.drawer.slide.active()
    }

    /// Pushes one frame measurement into the strip history.
    fn push_frame(&mut self, frame_ms: f32) {
        if !frame_ms.is_finite() || frame_ms <= 0.0 || frame_ms > 1000.0 {
            return;
        }
        if self.frames.len() == STRIP_FRAMES {
            self.frames.pop_front();
        }
        self.frames.push_back(frame_ms);
    }

    /// Renders the collapsible DevTools style profiler drawer.
    pub fn ui(&mut self, ctx: &egui::Context) {
        let dt = animations::dt(ctx);
        self.drawer.slide.set(if self.drawer.open { 1.0 } else { 0.0 });
        let moving = self.drawer.slide.update(dt);
        animations::repaint_while(ctx, moving);
        let slide = self.drawer.slide.value();

        if !self.drawer.open && slide <= 0.01 {
            let mut open = false;
            egui::Area::new(egui::Id::new("nodcode_profiler_tab"))
                .order(egui::Order::Foreground)
                .anchor(Align2::RIGHT_TOP, egui::vec2(-12.0, 58.0))
                .show(ctx, |ui| {
                    let button = egui::Button::new(
                        RichText::new("Profiler")
                            .size(11.0)
                            .color(palette::accent()),
                    )
                    .fill(palette::card())
                    .corner_radius(CornerRadius::same(palette::RADIUS_TILE))
                    .min_size(egui::vec2(68.0, 26.0));
                    if ui.add(button).clicked() {
                        open = true;
                    }
                });
            if open {
                self.drawer.open = true;
                ctx.request_repaint();
            }
            return;
        }

        let offset_x = -12.0 - (1.0 - slide) * (DRAWER_WIDTH + 40.0);
        let elapsed = self
            .started
            .map(|started| started.elapsed().as_secs())
            .unwrap_or(0);
        let frames = &self.frames;
        let latest = &self.latest;
        let peak_fps = self.peak_fps;
        let long_tasks = self.long_tasks;
        let heap_peak = self.heap_peak;
        let memory_is_rss = self.memory_is_rss;
        let samples = self.samples;
        let js_sum = self.js_sum;
        let layout_sum = self.layout_sum;
        let paint_sum = self.paint_sum;
        let idle_sum = self.idle_sum;
        let mut close = false;

        egui::Area::new(egui::Id::new("nodcode_profiler_drawer"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_TOP, egui::vec2(offset_x, 58.0))
            .show(ctx, |ui| {
                theme::card_frame().show(ui, |ui| {
                    ui.set_width(DRAWER_WIDTH);

                    let fps = live_fps(frames, latest);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Profiler")
                                .size(12.0)
                                .strong()
                                .color(palette::accent()),
                        );
                        ui.label(
                            RichText::new("280 Hz")
                                .size(10.0)
                                .color(palette::text_dim()),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("Close")
                                            .size(10.5)
                                            .color(palette::text_muted()),
                                    )
                                    .fill(palette::tile())
                                    .corner_radius(CornerRadius::same(palette::RADIUS_TILE)),
                                )
                                .clicked()
                            {
                                close = true;
                            }
                            ui.label(
                                RichText::new(format!("{} fps", fmt_num(fps.round() as u64)))
                                    .size(12.0)
                                    .color(frame_color(latest_frame(frames))),
                            );
                        });
                    });

                    ui.add_space(8.0);
                    section_title(ui, "FRAME TIME TIMELINE");
                    frame_strip(ui, frames);

                    ui.add_space(10.0);
                    section_title(ui, "EXECUTION LAYERS");
                    let js = if latest.js_ms > 0.0 {
                        latest.js_ms
                    } else {
                        mean(js_sum, samples)
                    };
                    let layout = if latest.layout_ms > 0.0 {
                        latest.layout_ms
                    } else {
                        mean(layout_sum, samples)
                    };
                    let paint = if latest.paint_ms > 0.0 {
                        latest.paint_ms
                    } else {
                        mean(paint_sum, samples)
                    };
                    let idle = if latest.idle_ms > 0.0 {
                        latest.idle_ms
                    } else {
                        mean(idle_sum, samples)
                    };
                    let total = (js + layout + paint + idle).max(0.001);
                    layer_row(ui, "JS Script", js, total, palette::accent());
                    if latest.layout_measured {
                        layer_row(ui, "Style & Layout", layout, total, LAYOUT_COLOR);
                    }
                    if latest.paint_measured {
                        let paint_label = if latest.layout_measured {
                            "Paint / Composite"
                        } else {
                            "Layout & Paint"
                        };
                        layer_row(ui, paint_label, paint, total, PAINT_COLOR);
                        layer_row(ui, "Idle / Unmeasured", idle, total, IDLE_COLOR);
                    } else {
                        layer_row(
                            ui,
                            "Composite / Idle",
                            paint + idle,
                            total,
                            IDLE_COLOR,
                        );
                    }

                    ui.add_space(10.0);
                    section_title(ui, "RUNTIME");
                    stat_row(ui, "DOM nodes", fmt_num(latest.dom_nodes));
                    stat_row(
                        ui,
                        "Event listeners",
                        fmt_num(if latest.listener_total > 0 {
                            latest.listener_total
                        } else {
                            latest.listeners.iter().map(|entry| entry.count).sum()
                        }),
                    );
                    stat_row(
                        ui,
                        "Active timers",
                        fmt_num(if latest.timer_total > 0 {
                            latest.timer_total
                        } else {
                            latest.timers.iter().map(|entry| entry.count).sum()
                        }),
                    );
                    let memory_value = latest.heap_bytes.max(heap_peak);
                    if memory_is_rss {
                        stat_row(ui, "Renderer RSS", fmt_bytes(memory_value));
                    } else if memory_value > 0 {
                        stat_row(ui, "JS heap", fmt_bytes(memory_value));
                    } else {
                        stat_row(ui, "JS heap", String::from("unavailable"));
                    }

                    if !latest.listeners.is_empty() {
                        ui.add_space(6.0);
                        section_title(ui, "LISTENER INSPECTOR");
                        for listener in latest.listeners.iter().take(6) {
                            stat_row(ui, &listener.kind, fmt_num(listener.count));
                        }
                    }
                    if !latest.timers.is_empty() {
                        ui.add_space(6.0);
                        section_title(ui, "TIMER INSPECTOR");
                        for timer in latest.timers.iter().take(4) {
                            let label = if timer.interval_ms > 0.0 {
                                format!("{} @ {}", timer.kind, fmt_ms(timer.interval_ms))
                            } else {
                                timer.kind.clone()
                            };
                            stat_row(ui, &label, fmt_num(timer.count));
                        }
                    }

                    ui.add_space(10.0);
                    section_title(ui, "SESSION");
                    stat_row(ui, "Active time", fmt_seconds(elapsed));
                    stat_row(
                        ui,
                        "Peak frame rate",
                        format!("{} fps", fmt_num(peak_fps.round().max(0.0) as u64)),
                    );
                    stat_row(ui, "Long tasks", fmt_num(long_tasks));
                });
            });

        if close {
            self.drawer.open = false;
            ctx.request_repaint();
        }
    }
}

/// Reads the live resident set size of this process, in bytes, on Linux.
///
/// WebKitGTK exposes no `performance.memory`, so the renderer reports zero heap
/// bytes. The kernel resident set is the real live memory figure instead.
#[cfg(target_os = "linux")]
fn process_rss_bytes() -> Option<u64> {
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                if let Some(kb) = rest.split_whitespace().next() {
                    if let Ok(kb) = kb.parse::<u64>() {
                        return Some(kb.saturating_mul(1_024));
                    }
                }
            }
        }
    }
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let resident = statm.split_whitespace().nth(1)?.parse::<u64>().ok()?;
    // `statm` reports resident pages; a Linux page is 4 KiB.
    Some(resident.saturating_mul(4_096))
}

/// Resident memory is only read on Linux; other targets keep the bridge value.
#[cfg(not(target_os = "linux"))]
fn process_rss_bytes() -> Option<u64> {
    None
}

/// Clamps one non-finite or oversized timing value.
fn sane(value: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, max)
    } else {
        0.0
    }
}

/// Averages a sum over a count, returning zero for an empty set.
fn mean(sum: f64, count: u64) -> f32 {
    if count == 0 {
        0.0
    } else {
        (sum / count as f64) as f32
    }
}

/// Color for one frame measurement.
fn frame_color(frame_ms: f32) -> Color32 {
    if frame_ms < GREEN_FRAME_MS {
        palette::ok()
    } else if frame_ms < YELLOW_FRAME_MS {
        palette::warn()
    } else {
        palette::danger()
    }
}

/// Last measured frame time, or zero for an empty strip.
fn latest_frame(frames: &VecDeque<f32>) -> f32 {
    frames.back().copied().unwrap_or(0.0)
}

/// Live frame rate derived from the latest window.
fn live_fps(frames: &VecDeque<f32>, latest: &ProfileSample) -> f32 {
    if latest.fps > 0.0 {
        latest.fps
    } else {
        let frame = latest_frame(frames);
        if frame > 0.0 {
            (1000.0 / frame).min(MAX_FPS)
        } else {
            0.0
        }
    }
}

/// Formats milliseconds with two grouped decimals.
fn fmt_ms(ms: f32) -> String {
    let value = if ms.is_finite() { ms.max(0.0) } else { 0.0 };
    let whole = value as u64;
    let fraction = ((value - whole as f32) * 100.0).round() as u64;
    if fraction >= 100 {
        format!("{} ms", fmt_num(whole.saturating_add(1)))
    } else {
        format!("{}.{:02} ms", fmt_num(whole), fraction)
    }
}

/// Formats an active duration with grouped digits.
fn fmt_seconds(seconds: u64) -> String {
    if seconds >= 60 {
        format!("{}m {}s", fmt_num(seconds / 60), fmt_num(seconds % 60))
    } else {
        format!("{}s", fmt_num(seconds))
    }
}

/// Draws one muted section heading.
fn section_title(ui: &mut egui::Ui, title: &str) {
    ui.label(
        RichText::new(title)
            .size(9.5)
            .color(palette::text_dim()),
    );
}

/// Draws one label/value row with the value right aligned.
fn stat_row(ui: &mut egui::Ui, label: &str, value: String) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(11.0).color(palette::text_muted()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(RichText::new(value).size(11.0).color(palette::text()));
        });
    });
}

/// Draws the live 280 Hz frame time strip.
fn frame_strip(ui: &mut egui::Ui, frames: &VecDeque<f32>) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 74.0),
        Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        CornerRadius::same(palette::RADIUS_TILE),
        palette::editor(),
    );
    painter.rect_stroke(
        rect,
        CornerRadius::same(palette::RADIUS_TILE),
        Stroke::new(1.0_f32, palette::border()),
        StrokeKind::Inside,
    );

    let inner = rect.shrink2(egui::vec2(6.0, 8.0));
    let max_ms = frames
        .iter()
        .copied()
        .fold(YELLOW_FRAME_MS, f32::max)
        .max(1.0);

    let green_label = fmt_ms(GREEN_FRAME_MS);
    let yellow_label = fmt_ms(YELLOW_FRAME_MS);
    let scale_label = format!("scale {}", fmt_ms(max_ms));
    painter.text(
        inner.left_top(),
        Align2::LEFT_TOP,
        scale_label,
        egui::FontId::proportional(8.0),
        palette::text_dim(),
    );

    let guide = |ms: f32, color: Color32, text_color: Color32, label: &str| {
        let y = inner.bottom() - (ms / max_ms).clamp(0.0, 1.0) * inner.height();
        painter.line_segment(
            [egui::pos2(inner.left(), y), egui::pos2(inner.right(), y)],
            Stroke::new(1.0_f32, color),
        );
        if ms <= max_ms {
            let label_y = (y - 1.0).clamp(inner.top() + 8.0, inner.bottom());
            painter.text(
                egui::pos2(inner.right() - 2.0, label_y),
                Align2::RIGHT_BOTTOM,
                label,
                egui::FontId::proportional(8.0),
                text_color,
            );
        }
    };
    guide(GREEN_FRAME_MS, GREEN_GUIDE, GREEN_GUIDE_TEXT, &green_label);
    guide(
        YELLOW_FRAME_MS,
        YELLOW_GUIDE,
        YELLOW_GUIDE_TEXT,
        &yellow_label,
    );

    let slot = inner.width() / STRIP_FRAMES as f32;
    let offset = STRIP_FRAMES.saturating_sub(frames.len());
    for (index, frame_ms) in frames.iter().enumerate() {
        let x = inner.left() + (offset + index) as f32 * slot;
        let height = (frame_ms / max_ms).clamp(0.0, 1.0) * inner.height();
        let bar = Rect::from_min_max(
            egui::pos2(x, inner.bottom() - height),
            egui::pos2((x + slot - 0.4).max(x + 0.6), inner.bottom()),
        );
        painter.rect_filled(bar, CornerRadius::ZERO, frame_color(*frame_ms));
    }

    if frames.is_empty() {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Waiting for bridge samples",
            egui::FontId::proportional(10.0),
            palette::text_dim(),
        );
    }
}

/// Draws one execution layer bar with its timing and percentage.
fn layer_row(ui: &mut egui::Ui, label: &str, ms: f32, total: f32, color: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(11.0).color(palette::text_muted()));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(fmt_zoom((ms / total).clamp(0.0, 1.0)))
                    .size(10.5)
                    .color(palette::text_dim()),
            );
            ui.label(RichText::new(fmt_ms(ms)).size(10.5).color(palette::text()));
        });
    });
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 4.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(2), palette::tile());
    let width = (ms / total).clamp(0.0, 1.0) * rect.width();
    if width > 0.0 {
        painter.rect_filled(
            Rect::from_min_size(rect.min, egui::vec2(width, rect.height())),
            CornerRadius::same(2),
            color,
        );
    }
}
