// Native micro-benchmark runner.
//
// The runner compiles the active Rust / C++ / C / Go / Zig file in release mode
// (`-O3` or `opt-level=3`), then executes the resulting binary for a
// configurable number of iterations on a worker thread. Every iteration is
// timed with `Instant` and the peak resident set size of the child is read from
// `wait4` on Linux. The facade renders an animated distribution histogram, the
// exact min / median / mean / p99 timings in nanoseconds and microseconds, and
// a run-over-run speedup comparison. Every number goes through `fmt_num`.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::Instant;

use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Pos2, Rect, RichText, Sense, Stroke,
    Vec2,
};

use crate::modules::fmt_num::{fmt_bytes, fmt_num};
use crate::modules::storage::Language;
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::palette;

/// Iterations used by a fresh benchmark.
const DEFAULT_ITERATIONS: u32 = 50;
/// Smallest accepted iteration count.
const MIN_ITERATIONS: u32 = 5;
/// Largest accepted iteration count.
const MAX_ITERATIONS: u32 = 1_000;
/// Number of bars in the distribution histogram.
const BUCKETS: usize = 24;

/// Aggregated result of one completed benchmark run.
#[derive(Clone, Copy, Default)]
struct BenchSummary {
    min_ns: u64,
    median_ns: u64,
    mean_ns: u64,
    p99_ns: u64,
    max_ns: u64,
    peak_rss: u64,
    iterations: u32,
}

/// Messages streamed from the benchmark worker.
enum BenchEvent {
    Progress { completed: u32, total: u32 },
    Sample { nanos: u64, rss_bytes: u64 },
    Done(BenchSummary),
    Failed(String),
}

/// State of the floating benchmark card.
pub struct BenchRunner {
    open: bool,
    running: bool,
    iterations: u32,
    path: Option<PathBuf>,
    root: PathBuf,
    target: String,
    samples: Vec<u64>,
    peak_rss: u64,
    completed: u32,
    summary: Option<BenchSummary>,
    previous: Option<BenchSummary>,
    error: Option<String>,
    rx: Option<Receiver<BenchEvent>>,
}

impl Default for BenchRunner {
    fn default() -> Self {
        Self {
            open: false,
            running: false,
            iterations: DEFAULT_ITERATIONS,
            path: None,
            root: PathBuf::new(),
            target: String::new(),
            samples: Vec::new(),
            peak_rss: 0,
            completed: 0,
            summary: None,
            previous: None,
            error: None,
            rx: None,
        }
    }
}

impl BenchRunner {
    /// True while a benchmark thread is alive.
    pub fn is_running(&self) -> bool {
        self.running
    }

    /// True while the floating card must be painted.
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Starts a release-mode benchmark for `path` on a worker thread.
    pub fn start(&mut self, path: PathBuf, root: PathBuf) {
        if self.running {
            return;
        }
        self.open = true;
        self.running = true;
        self.error = None;
        self.samples.clear();
        self.peak_rss = 0;
        self.completed = 0;
        self.previous = self.summary.take();
        self.target = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("benchmark")
            .to_owned();
        self.path = Some(path.clone());
        self.root = root.clone();
        self.iterations = self.iterations.clamp(MIN_ITERATIONS, MAX_ITERATIONS);

        let (sender, receiver) = mpsc::channel();
        self.rx = Some(receiver);
        let iterations = self.iterations;
        std::thread::spawn(move || worker(path, root, iterations, sender));
    }

    /// Drains worker messages and returns true when the card must repaint.
    pub fn poll(&mut self) -> bool {
        let Some(receiver) = self.rx.take() else {
            return false;
        };
        let mut changed = false;
        let mut finished = false;
        let mut disconnected = false;
        let mut budget = 512;

        while budget > 0 {
            match receiver.try_recv() {
                Ok(BenchEvent::Progress { completed, total }) => {
                    self.completed = completed.min(total);
                    changed = true;
                }
                Ok(BenchEvent::Sample { nanos, rss_bytes }) => {
                    if self.samples.len() < MAX_ITERATIONS as usize {
                        self.samples.push(nanos);
                    }
                    self.peak_rss = self.peak_rss.max(rss_bytes);
                    changed = true;
                }
                Ok(BenchEvent::Done(summary)) => {
                    self.summary = Some(summary);
                    self.completed = summary.iterations;
                    self.running = false;
                    finished = true;
                    changed = true;
                }
                Ok(BenchEvent::Failed(error)) => {
                    self.error = Some(error);
                    self.running = false;
                    finished = true;
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
            budget -= 1;
        }

        if !finished && !disconnected {
            self.rx = Some(receiver);
        } else if disconnected && self.running {
            self.error = Some("Benchmark worker stopped unexpectedly".to_owned());
            self.running = false;
            changed = true;
        }
        changed
    }

    /// Draws the floating benchmark card and its distribution histogram.
    pub fn ui(&mut self, ctx: &egui::Context) {
        if !self.open {
            return;
        }
        let mut close = false;
        let mut restart = false;
        let mut step: i32 = 0;

        egui::Area::new(Id::new("nodcode_bench_panel"))
            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-18.0, -18.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(palette::card())
                    .stroke(Stroke::new(1.0_f32, palette::border()))
                    .corner_radius(CornerRadius::same(palette::RADIUS_CARD))
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_width(392.0);
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("MICRO-BENCHMARK")
                                    .size(9.5)
                                    .strong()
                                    .color(palette::accent()),
                            );
                            ui.label(
                                RichText::new(self.target.clone())
                                    .size(9.5)
                                    .color(palette::text_dim()),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let (rect, response) =
                                    ui.allocate_exact_size(Vec2::splat(18.0), Sense::click());
                                let color = if response.hovered() {
                                    palette::text()
                                } else {
                                    palette::text_muted()
                                };
                                icons::paint(
                                    ui.painter(),
                                    rect.center(),
                                    12.0,
                                    color,
                                    Icon::Close,
                                );
                                if response.clicked() {
                                    close = true;
                                }
                            });
                        });

                        ui.horizontal(|ui| {
                            if compact_button(ui, "-").clicked() {
                                step = -10;
                            }
                            ui.label(
                                RichText::new(format!(
                                    "{} runs",
                                    fmt_num(self.iterations as u64)
                                ))
                                .size(11.0)
                                .color(palette::text()),
                            );
                            if compact_button(ui, "+").clicked() {
                                step = 10;
                            }
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let run = egui::Button::new(
                                    RichText::new("Run Bench")
                                        .size(11.0)
                                        .color(Color32::WHITE),
                                )
                                .fill(if self.running {
                                    palette::tile()
                                } else {
                                    palette::run()
                                })
                                .corner_radius(CornerRadius::same(palette::RADIUS_PILL))
                                .min_size(Vec2::new(92.0, 24.0));
                                if ui.add_enabled(!self.running && self.path.is_some(), run).clicked()
                                {
                                    restart = true;
                                }
                            });
                        });

                        if self.running {
                            let total = self.iterations.max(1);
                            let fraction =
                                (self.completed as f32 / total as f32).clamp(0.0, 1.0);
                            ui.label(
                                RichText::new(format!(
                                    "Compiling and timing {} of {} runs",
                                    fmt_num(self.completed as u64),
                                    fmt_num(total as u64)
                                ))
                                .size(10.0)
                                .color(palette::text_muted()),
                            );
                            progress_bar(ui, fraction);
                        } else if let Some(error) = &self.error {
                            ui.label(
                                RichText::new(error.clone())
                                    .size(10.5)
                                    .color(palette::danger()),
                            );
                        }

                        if let Some(summary) = self.summary {
                            ui.add_space(2.0);
                            stat_row(ui, "Min", summary.min_ns);
                            stat_row(ui, "Median", summary.median_ns);
                            stat_row(ui, "Mean", summary.mean_ns);
                            stat_row(ui, "P99", summary.p99_ns);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Peak RSS")
                                        .size(10.0)
                                        .color(palette::text_dim()),
                                );
                                ui.with_layout(
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(fmt_bytes(
                                                summary.peak_rss.max(self.peak_rss),
                                            ))
                                            .size(11.0)
                                            .strong()
                                            .color(palette::text()),
                                        );
                                    },
                                );
                            });
                            histogram(ui, &self.samples, &summary);
                            speedup_row(ui, self.previous, summary);
                        } else if !self.running && self.error.is_none() {
                            ui.label(
                                RichText::new(
                                    "Compiles the active file in release mode, then times every run.",
                                )
                                .size(10.0)
                                .italics()
                                .color(palette::text_dim()),
                            );
                        }
                    });
            });

        if step != 0 {
            let next = (self.iterations as i32 + step)
                .clamp(MIN_ITERATIONS as i32, MAX_ITERATIONS as i32);
            self.iterations = next as u32;
        }
        if restart {
            if let Some(path) = self.path.clone() {
                self.start(path, self.root.clone());
            }
        }
        if close {
            self.open = false;
        }
    }
}

/// Small square step button used by the iteration counter.
fn compact_button(ui: &mut egui::Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(11.0).color(palette::text()))
            .fill(palette::tile())
            .corner_radius(CornerRadius::same(palette::RADIUS_TILE))
            .min_size(Vec2::new(26.0, 24.0)),
    )
}

/// One timing row shown in nanoseconds and microseconds.
fn stat_row(ui: &mut egui::Ui, label: &str, nanos: u64) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(label)
                .size(10.0)
                .color(palette::text_dim()),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(format!("{} µs", fmt_num(nanos / 1_000)))
                    .size(10.0)
                    .color(palette::text_muted()),
            );
            ui.label(
                RichText::new(format!("{} ns", fmt_num(nanos)))
                    .size(11.0)
                    .strong()
                    .color(palette::text()),
            );
        });
    });
}

/// Smooth fill used for the run progress.
fn progress_bar(ui: &mut egui::Ui, fraction: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(255), palette::tile());
    let filled = Rect::from_min_size(
        rect.min,
        Vec2::new(rect.width() * fraction.clamp(0.0, 1.0), rect.height()),
    );
    ui.painter()
        .rect_filled(filled, CornerRadius::same(255), palette::accent_deep());
}

/// Bar distribution over the measured samples, with the median bar highlighted.
fn histogram(ui: &mut egui::Ui, samples: &[u64], summary: &BenchSummary) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 92.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        CornerRadius::same(palette::RADIUS_TILE),
        palette::tile(),
    );

    let plot = rect.shrink2(Vec2::new(10.0, 16.0));
    let span = summary.max_ns.saturating_sub(summary.min_ns).max(1);
    let mut buckets = [0_u32; BUCKETS];
    for sample in samples {
        let offset = sample.saturating_sub(summary.min_ns) as u128;
        let index = ((offset * BUCKETS as u128) / span as u128) as usize;
        buckets[index.min(BUCKETS - 1)] += 1;
    }
    let peak = buckets.iter().copied().max().unwrap_or(0).max(1);
    let median_offset = summary.median_ns.saturating_sub(summary.min_ns) as u128;
    let median_bucket =
        (((median_offset * BUCKETS as u128) / span as u128) as usize).min(BUCKETS - 1);
    let bar_width = plot.width() / BUCKETS as f32;

    for (index, count) in buckets.iter().enumerate() {
        if *count == 0 {
            continue;
        }
        let height = (*count as f32 / peak as f32) * plot.height();
        let left = plot.left() + index as f32 * bar_width + 1.0;
        let bar = Rect::from_min_max(
            Pos2::new(left, plot.bottom() - height),
            Pos2::new(left + (bar_width - 2.0).max(1.0), plot.bottom()),
        );
        let color = if index == median_bucket {
            palette::accent()
        } else {
            palette::accent_alpha(110)
        };
        painter.rect_filled(bar, CornerRadius::same(2), color);
    }

    painter.text(
        Pos2::new(rect.left() + 8.0, rect.bottom() - 3.0),
        Align2::LEFT_BOTTOM,
        format!("{} ns", fmt_num(summary.min_ns)),
        FontId::proportional(8.5),
        palette::text_dim(),
    );
    painter.text(
        Pos2::new(rect.right() - 8.0, rect.bottom() - 3.0),
        Align2::RIGHT_BOTTOM,
        format!("{} ns", fmt_num(summary.max_ns)),
        FontId::proportional(8.5),
        palette::text_dim(),
    );
}

/// Run-over-run comparison against the previous completed benchmark.
fn speedup_row(ui: &mut egui::Ui, previous: Option<BenchSummary>, current: BenchSummary) {
    let Some(previous) = previous else {
        ui.label(
            RichText::new("First run recorded. Run again to compare speedups.")
                .size(9.5)
                .color(palette::text_dim()),
        );
        return;
    };
    if previous.mean_ns == 0 || current.mean_ns == 0 {
        return;
    }
    let percent = (previous.mean_ns as u128 * 100 / current.mean_ns as u128) as u64;
    let (text, color) = if percent >= 100 {
        (
            format!(
                "{} % of previous runtime · faster",
                fmt_num(percent)
            ),
            palette::ok(),
        )
    } else {
        (
            format!(
                "{} % of previous runtime · slower",
                fmt_num(percent)
            ),
            palette::warn(),
        )
    };
    ui.label(RichText::new(text).size(10.0).color(color));
}

/// Compiles and times the target, streaming progress to the UI.
fn worker(path: PathBuf, root: PathBuf, iterations: u32, sender: Sender<BenchEvent>) {
    let result = compile(&path, &root).and_then(|binary| {
        let mut samples = Vec::with_capacity(iterations as usize);
        let mut peak = 0_u64;
        for index in 0..iterations {
            let (nanos, rss_bytes) = run_once(&binary)?;
            peak = peak.max(rss_bytes);
            samples.push(nanos);
            let _ = sender.send(BenchEvent::Sample { nanos, rss_bytes });
            let _ = sender.send(BenchEvent::Progress {
                completed: index + 1,
                total: iterations,
            });
        }
        Ok((samples, peak))
    });

    match result {
        Ok((samples, peak)) => {
            let summary = summarize(&samples, peak);
            let _ = sender.send(BenchEvent::Done(summary));
        }
        Err(error) => {
            let _ = sender.send(BenchEvent::Failed(error));
        }
    }
}

/// Builds the file in release mode and returns the executable path.
fn compile(path: &Path, root: &Path) -> Result<PathBuf, String> {
    let output = std::env::temp_dir().join(format!("nodcode_bench_{}", std::process::id()));
    match Language::from_path(path) {
        Language::Rust => {
            if root.join("Cargo.toml").is_file() {
                let mut command = Command::new("cargo");
                command
                    .arg("build")
                    .arg("--release")
                    .current_dir(root);
                build(&mut command, "cargo build --release")?;
                let name = cargo_package_name(root)
                    .ok_or_else(|| "Could not read the package name from Cargo.toml".to_owned())?;
                let binary = root.join("target").join("release").join(name);
                if !binary.is_file() {
                    return Err(format!(
                        "Cargo produced no binary at {}",
                        binary.display()
                    ));
                }
                return Ok(binary);
            }
            let mut command = Command::new("rustc");
            command
                .arg("--edition=2021")
                .arg("-C")
                .arg("opt-level=3")
                .arg(path)
                .arg("-o")
                .arg(&output);
            build(&mut command, "rustc")?;
        }
        Language::Cpp => {
            let mut clang = Command::new("clang++");
            clang
                .arg("-std=c++23")
                .arg("-O3")
                .arg(path)
                .arg("-o")
                .arg(&output);
            if build(&mut clang, "clang++").is_err() {
                let mut gcc = Command::new("g++");
                gcc.arg("-std=c++23")
                    .arg("-O3")
                    .arg(path)
                    .arg("-o")
                    .arg(&output);
                build(&mut gcc, "g++")?;
            }
        }
        Language::C => {
            let mut clang = Command::new("clang");
            clang
                .arg("-std=c17")
                .arg("-O3")
                .arg(path)
                .arg("-o")
                .arg(&output);
            if build(&mut clang, "clang").is_err() {
                let mut gcc = Command::new("gcc");
                gcc.arg("-std=c17")
                    .arg("-O3")
                    .arg(path)
                    .arg("-o")
                    .arg(&output);
                build(&mut gcc, "gcc")?;
            }
        }
        Language::Go => {
            let mut command = Command::new("go");
            command.arg("build").arg("-o").arg(&output).arg(path);
            build(&mut command, "go build")?;
        }
        Language::Zig => {
            let mut command = Command::new("zig");
            command
                .arg("build-exe")
                .arg("-OReleaseFast")
                .arg(path)
                .arg("-femit-bin")
                .arg(&output);
            build(&mut command, "zig build-exe")?;
        }
        language => {
            return Err(format!(
                "No benchmark pipeline for {}",
                language.name()
            ));
        }
    }
    Ok(output)
}

/// Runs one compiler command and captures its diagnostics on failure.
fn build(command: &mut Command, label: &str) -> Result<(), String> {
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not run {label}: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let message = stderr.trim();
    if message.is_empty() {
        Err(format!("{label} failed"))
    } else {
        let mut text = message.to_owned();
        if text.len() > 1_800 {
            text.truncate(1_800);
            text.push_str(" …");
        }
        Err(format!("{label} failed: {text}"))
    }
}

/// Reads the first `name = "..."` inside the `[package]` section.
fn cargo_package_name(root: &Path) -> Option<String> {
    let text = std::fs::read_to_string(root.join("Cargo.toml")).ok()?;
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
            continue;
        }
        if !in_package {
            continue;
        }
        let Some(rest) = line.strip_prefix("name") else {
            continue;
        };
        let Some(value) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let name = value.trim().trim_matches('"');
        if !name.is_empty() {
            return Some(name.to_owned());
        }
    }
    None
}

/// Executes the release binary once and returns `(nanoseconds, peak RSS)`.
fn run_once(binary: &Path) -> Result<(u64, u64), String> {
    #[cfg(target_os = "linux")]
    {
        let mut child = Command::new(binary)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("Could not launch benchmark binary: {error}"))?;
        let pid = child.id() as i32;
        let mut status: i32 = 0;
        // SAFETY: `wait4` writes into the two stack values below and only
        // touches the child process identified by `pid`.
        let mut usage = unsafe { std::mem::zeroed::<Rusage>() };
        let start = Instant::now();
        let reaped = unsafe { wait4(pid, &mut status, 0, &mut usage) };
        let elapsed = start.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        if reaped < 0 {
            let _ = child.wait();
            return Err("Could not wait for the benchmark process".to_owned());
        }
        if let Some(code) = exit_code(status) {
            if code != 0 {
                return Err(format!(
                    "Benchmark process exited with code {}",
                    fmt_num(code.max(0) as u64)
                ));
            }
        }
        let rss = (usage.ru_maxrss.max(0) as u64).saturating_mul(1_024);
        Ok((elapsed.max(1), rss))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut child = Command::new(binary)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| format!("Could not launch benchmark binary: {error}"))?;
        let start = Instant::now();
        let status = child
            .wait()
            .map_err(|error| format!("Could not wait for the benchmark process: {error}"))?;
        let elapsed = start.elapsed().as_nanos().min(u64::MAX as u128) as u64;
        if !status.success() {
            return Err("Benchmark process exited with an error".to_owned());
        }
        Ok((elapsed.max(1), 0))
    }
}

/// Linux wait status to exit code.
#[cfg(target_os = "linux")]
fn exit_code(status: i32) -> Option<i32> {
    if status & 0x7f == 0 {
        Some((status >> 8) & 0xff)
    } else {
        None
    }
}

/// Linux `struct timeval`.
#[cfg(target_os = "linux")]
#[repr(C)]
struct Timeval {
    tv_sec: i64,
    tv_usec: i64,
}

/// Linux `struct rusage`, enough for `ru_maxrss`.
#[cfg(target_os = "linux")]
#[repr(C)]
struct Rusage {
    ru_utime: Timeval,
    ru_stime: Timeval,
    ru_maxrss: i64,
    ru_ixrss: i64,
    ru_idrss: i64,
    ru_isrss: i64,
    ru_minflt: i64,
    ru_majflt: i64,
    ru_nswap: i64,
    ru_inblock: i64,
    ru_oublock: i64,
    ru_msgsnd: i64,
    ru_msgrcv: i64,
    ru_nsignals: i64,
    ru_nvcsw: i64,
    ru_nivcsw: i64,
}

#[cfg(target_os = "linux")]
extern "C" {
    /// Waits for `pid` and fills the resource usage record.
    fn wait4(pid: i32, status: *mut i32, options: i32, usage: *mut Rusage) -> i32;
}

/// Computes min / median / mean / p99 over the sorted samples.
fn summarize(samples: &[u64], peak_rss: u64) -> BenchSummary {
    if samples.is_empty() {
        return BenchSummary::default();
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let count = sorted.len();
    let total: u128 = sorted.iter().map(|value| *value as u128).sum();
    let mean = (total / count as u128).min(u64::MAX as u128) as u64;
    let median = if count % 2 == 0 {
        sorted[count / 2 - 1].saturating_add(sorted[count / 2]) / 2
    } else {
        sorted[count / 2]
    };
    let p99_index = (((count - 1) as f64) * 0.99).round() as usize;
    BenchSummary {
        min_ns: sorted[0],
        median_ns: median,
        mean_ns: mean,
        p99_ns: sorted[p99_index.min(count - 1)],
        max_ns: sorted[count - 1],
        peak_rss,
        iterations: count as u32,
    }
}
