// Browser runner for local web previews.
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::modules::animations;
use crate::modules::console::{ConsoleState, Level};
use crate::modules::fmt_num::fmt_num;
use crate::modules::telemetry::profiler::ProfileSample;
use crate::modules::theme::icons::{self, Icon};
use crate::modules::theme::{self, palette};

/// Maximum number of page events kept while the UI is not draining them.
const MAX_EVENTS: usize = 2_000;
/// Maximum number of profiler batches kept while the UI is not draining them.
const MAX_PROFILES: usize = 240;
/// Control bar height of the floating preview HUD.
const HUD_BAR_HEIGHT: f32 = 34.0;
/// Animation target refresh rate of the floating preview HUD.
const HUD_HZ: f32 = 280.0;

/// One message forwarded from the injected page bridge.
#[derive(Clone, Debug)]
struct RunnerEvent {
    level: Level,
    text: String,
}

/// Shared channels between the runner, the HTTP worker and the page bridge.
#[derive(Clone, Default)]
struct Bridge {
    events: Arc<Mutex<Vec<RunnerEvent>>>,
    profiles: Arc<Mutex<Vec<ProfileSample>>>,
    close_requested: Arc<AtomicBool>,
    profiler_requested: Arc<AtomicBool>,
    pulse: Arc<AtomicBool>,
    eco: Arc<AtomicBool>,
    pinned: Arc<AtomicBool>,
    waker: Arc<Mutex<Option<egui::Context>>>,
}

/// Local preview server and its injected script bridge.
pub struct Runner {
    server: Option<Arc<Server>>,
    stop_flag: Arc<AtomicBool>,
    events: Arc<Mutex<Vec<RunnerEvent>>>,
    profiles: Arc<Mutex<Vec<ProfileSample>>>,
    close_requested: Arc<AtomicBool>,
    profiler_requested: Arc<AtomicBool>,
    reload_requested: Arc<AtomicBool>,
    pulse: Arc<AtomicBool>,
    eco: Arc<AtomicBool>,
    pinned: Arc<AtomicBool>,
    /// Cloned egui context used by the HTTP worker to wake an idle app.
    waker: Arc<Mutex<Option<egui::Context>>>,
    thread: Option<std::thread::JoinHandle<()>>,
    url: Option<String>,
    child: Option<std::process::Child>,
    main: String,
    main_path: Option<PathBuf>,
    /// Floating HUD spring position and velocity.
    hud_slide: f32,
    hud_velocity: f32,
    hud_pinned: bool,
    hud_hovered: bool,
    /// Last bridge or console activity, used by the idle throttle.
    last_activity: Instant,
    /// Set when a running preview ends and still has to be persisted.
    session_ended: bool,
    /// Last failure reported by the runner, if any.
    pub last_error: Option<String>,
    /// Editable Localhost Port Runner input, defaulting to `8080`.
    pub port_input: String,
    /// Direct localhost preview port, set when no local document is bundled.
    port_preview: Option<u16>,
}

impl Default for Runner {
    fn default() -> Self {
        Self {
            server: None,
            stop_flag: Arc::new(AtomicBool::new(false)),
            events: Arc::new(Mutex::new(Vec::new())),
            profiles: Arc::new(Mutex::new(Vec::new())),
            close_requested: Arc::new(AtomicBool::new(false)),
            profiler_requested: Arc::new(AtomicBool::new(false)),
            reload_requested: Arc::new(AtomicBool::new(false)),
            pulse: Arc::new(AtomicBool::new(false)),
            eco: Arc::new(AtomicBool::new(false)),
            pinned: Arc::new(AtomicBool::new(false)),
            waker: Arc::new(Mutex::new(None)),
            thread: None,
            url: None,
            child: None,
            main: String::new(),
            main_path: None,
            hud_slide: 0.0,
            hud_velocity: 0.0,
            hud_pinned: false,
            hud_hovered: false,
            last_activity: Instant::now(),
            session_ended: false,
            last_error: None,
            port_input: String::from("8080"),
            port_preview: None,
        }
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Runner {
    /// Bundles, serves and launches a web project.
    pub fn run(
        &mut self,
        _root: &Path,
        main_file: &Path,
        console: &mut ConsoleState,
    ) -> Result<(), String> {
        self.stop();
        self.close_requested.store(false, Ordering::Relaxed);
        self.profiler_requested.store(false, Ordering::Relaxed);
        self.reload_requested.store(false, Ordering::Relaxed);
        if let Ok(mut queue) = self.profiles.lock() {
            queue.clear();
        }

        let html = match bundle_html(main_file) {
            Ok(html) => html,
            Err(error) => {
                self.last_error = Some(error.clone());
                console.push(Level::Error, error.clone());
                console.open = true;
                return Err(error);
            }
        };
        let document = inject_bridge(&html);

        let bridge = Bridge {
            events: Arc::clone(&self.events),
            profiles: Arc::clone(&self.profiles),
            close_requested: Arc::clone(&self.close_requested),
            profiler_requested: Arc::clone(&self.profiler_requested),
            pulse: Arc::clone(&self.pulse),
            eco: Arc::clone(&self.eco),
            pinned: Arc::clone(&self.pinned),
            waker: Arc::clone(&self.waker),
        };
        let session = match start_session_with(document, bridge) {
            Ok(session) => session,
            Err(message) => {
                self.last_error = Some(message.clone());
                console.push(Level::Error, message.clone());
                console.open = true;
                return Err(message);
            }
        };
        let url = session.url.clone();
        let port = session.port;

        self.events = Arc::clone(&session.bridge.events);
        self.profiles = Arc::clone(&session.bridge.profiles);
        self.close_requested = Arc::clone(&session.bridge.close_requested);
        self.profiler_requested = Arc::clone(&session.bridge.profiler_requested);
        self.pulse = Arc::clone(&session.bridge.pulse);
        self.eco = Arc::clone(&session.bridge.eco);
        self.pinned = Arc::clone(&session.bridge.pinned);
        self.waker = Arc::clone(&session.bridge.waker);
        self.server = Some(session.server);
        self.stop_flag = session.stop;
        self.thread = Some(session.thread);
        self.url = Some(url.clone());
        self.main = main_file
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.main_path = Some(main_file.to_path_buf());
        self.last_activity = Instant::now();
        self.session_ended = false;

        match launch_preview(&url, port) {
            Ok(child) => self.child = child,
            Err(error) => {
                self.last_error = Some(error.clone());
                console.push(Level::Error, error.clone());
                console.open = true;
                self.stop();
                return Err(error);
            }
        }

        self.last_error = None;
        console.push(Level::Info, format!("Preview started: {}", self.main));
        console.open = false;
        Ok(())
    }

    /// Opens `http://127.0.0.1:<port>` in the preview runner without bundling
    /// a local document.
    ///
    /// The port may still be starting up; the preview window simply loads the
    /// URL directly and the user can reload once the server answers.
    pub fn open_port(&mut self, port: u16, console: &mut ConsoleState) -> Result<(), String> {
        if port == 0 {
            return Err("Enter a port between 1 and 65535.".to_string());
        }
        self.stop();
        self.close_requested.store(false, Ordering::Relaxed);
        self.profiler_requested.store(false, Ordering::Relaxed);
        self.reload_requested.store(false, Ordering::Relaxed);

        let url = format!("http://127.0.0.1:{port}/");
        match launch_preview(&url, port) {
            Ok(child) => self.child = child,
            Err(error) => {
                self.last_error = Some(error.clone());
                console.push(Level::Error, error.clone());
                console.open = true;
                return Err(error);
            }
        }

        self.port_preview = Some(port);
        self.port_input = port.to_string();
        self.url = Some(url.clone());
        self.main = format!("localhost:{port}");
        self.main_path = None;
        self.last_activity = Instant::now();
        self.session_ended = false;
        self.last_error = None;
        console.push(Level::Info, format!("Preview started: {url}"));
        console.open = false;
        Ok(())
    }

    /// URL of the active preview, either bundled or direct localhost.
    pub fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    /// Pulls events from the page bridge into the console.
    ///
    /// Returns true when new bridge activity arrived, so the app can wake the
    /// idle-throttled event loop immediately.
    pub fn drain(&mut self, console: &mut ConsoleState) -> bool {
        let mut activity = false;
        let mut batch = Vec::new();
        if let Ok(mut queue) = self.events.try_lock() {
            if !queue.is_empty() {
                batch = std::mem::take(&mut *queue);
            }
        }
        if !batch.is_empty() {
            activity = true;
        }
        for event in batch {
            console.push(event.level, event.text);
        }

        if self.pulse.swap(false, Ordering::Relaxed) {
            activity = true;
        }

        if self.running() && self.close_requested.load(Ordering::Relaxed) {
            self.close_requested.store(false, Ordering::Relaxed);
            self.stop();
            self.session_ended = true;
            console.push(Level::Info, "Preview closed");
            activity = true;
        }

        if activity {
            self.last_activity = Instant::now();
        }
        activity
    }

    /// Drains the profiler batches posted by the page bridge.
    pub fn take_profiles(&mut self) -> Vec<ProfileSample> {
        let mut batch = Vec::new();
        if let Ok(mut queue) = self.profiles.try_lock() {
            if !queue.is_empty() {
                batch = std::mem::take(&mut *queue);
            }
        }
        batch
    }

    /// True once when the in-page Profiler control requested the drawer.
    pub fn take_profiler_request(&self) -> bool {
        self.profiler_requested.swap(false, Ordering::Relaxed)
    }

    /// True once when the HUD asked for a clean preview restart.
    pub fn take_reload_request(&self) -> bool {
        self.reload_requested.swap(false, Ordering::Relaxed)
    }

    /// True once when a running preview ended and still needs persistence.
    pub fn take_session_end(&mut self) -> bool {
        std::mem::take(&mut self.session_ended)
    }

    /// Main HTML file of the active preview.
    pub fn main_path(&self) -> Option<&Path> {
        self.main_path.as_deref()
    }

    /// True while Eco Mode is enabled.
    pub fn eco(&self) -> bool {
        self.eco.load(Ordering::Relaxed)
    }

    /// True while the HUD drawer is pinned open.
    pub fn pinned(&self) -> bool {
        self.pinned.load(Ordering::Relaxed)
    }

    /// Repaint cadence for the idle throttle.
    ///
    /// The HUD animates at 280 Hz while it moves, follows fresh bridge activity
    /// at display speed, and backs off to one tick per second in Eco Mode.
    pub fn repaint_after(&self) -> Duration {
        let target = if self.pinned() || self.hud_hovered {
            1.0
        } else {
            0.0
        };
        if (self.hud_slide - target).abs() > 0.004 {
            return Duration::from_secs_f32(1.0 / HUD_HZ);
        }
        if self.last_activity.elapsed() < Duration::from_millis(900) {
            Duration::from_secs_f32(1.0 / 60.0)
        } else if self.eco() {
            Duration::from_millis(1_000)
        } else {
            Duration::from_millis(250)
        }
    }

    /// Stops the local server.
    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(child) = self.child.take() {
            reap_preview(child);
        }
        self.server = None;
        self.url = None;
        self.port_preview = None;
        // The worker owns its own Arc<Server> and leaves its recv_timeout loop
        // within one poll window. The handle is detached so the UI never blocks.
        self.thread = None;
        self.main.clear();
        self.main_path = None;
    }

    /// True while a preview server or a direct localhost preview is active.
    pub fn running(&self) -> bool {
        if self.port_preview.is_some() {
            return self.url.is_some();
        }
        self.url.is_some()
            && self.server.is_some()
            && self.thread.is_some()
            && !self.stop_flag.load(Ordering::Relaxed)
    }

    /// Draws the floating preview HUD and the diagnostic console drawer.
    pub fn ui(&mut self, ctx: &egui::Context, console: &mut ConsoleState) {
        if self.running() {
            if let Ok(mut slot) = self.waker.lock() {
                *slot = Some(ctx.clone());
            }
            self.draw_hud(ctx, console);
        }
        if !console.open {
            return;
        }

        let screen = ctx.screen_rect();
        let width = (screen.width() * 0.7).clamp(320.0, (screen.width() - 360.0).max(320.0));
        let mut clear_clicked = false;
        let mut collapse_clicked = false;
        let title = format!("Console  |  {}", fmt_num(console.errors));

        egui::Area::new(egui::Id::new("nodcode_console_drawer"))
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(16.0, -16.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                theme::card_frame().show(ui, |ui| {
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(&title)
                                .color(palette::text())
                                .size(13.0)
                                .strong(),
                        );
                        ui.with_layout(
                            egui::Layout::right_to_left(egui::Align::Center),
                            |ui| {
                                if icon_pill(ui, Icon::Close).clicked() {
                                    collapse_clicked = true;
                                }
                                if pill(ui, "Clear", false).clicked() {
                                    clear_clicked = true;
                                }
                            },
                        );
                    });
                    ui.add_space(6.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(ui.available_width(), 200.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| console.ui(ui),
                    );
                });
            });

        if clear_clicked {
            console.clear();
        }
        if collapse_clicked {
            console.open = false;
        }
    }

    /// Draws the collapsible top-center preview drawer.
    ///
    /// Collapsed, only a 28 x 10 px pull-tab peeks from the top edge. Hovering
    /// or clicking springs the compact dark control bar down at 280 Hz.
    fn draw_hud(&mut self, ctx: &egui::Context, console: &mut ConsoleState) {
        let dt = animations::dt(ctx);
        let screen = ctx.screen_rect();
        let width = 640.0_f32.min((screen.width() - 32.0).max(320.0));
        let center_x = screen.center().x;
        let handle = egui::Rect::from_center_size(
            egui::pos2(center_x, 5.0),
            egui::vec2(28.0, 10.0),
        );
        let bar_center_y =
            -HUD_BAR_HEIGHT * 0.5 + self.hud_slide * (10.0 + HUD_BAR_HEIGHT);
        let bar = egui::Rect::from_center_size(
            egui::pos2(center_x, bar_center_y),
            egui::vec2(width, HUD_BAR_HEIGHT),
        );

        let pointer = ctx.pointer_hover_pos();
        let over_handle = pointer.map(|point| handle.contains(point)).unwrap_or(false);
        let over_bar = pointer.map(|point| bar.contains(point)).unwrap_or(false);
        self.hud_hovered = over_handle || (self.hud_slide > 0.4 && over_bar);

        let target = if self.pinned() || self.hud_hovered {
            1.0
        } else {
            0.0
        };
        self.hud_slide = animations::spring_step(
            &mut self.hud_slide,
            &mut self.hud_velocity,
            target,
            animations::STIFFNESS,
            dt,
        );
        animations::repaint_while(
            ctx,
            (self.hud_slide - target).abs() > 0.002 || self.hud_velocity.abs() > 0.01,
        );

        let eco = self.eco();
        let pinned = self.pinned();
        let slide = self.hud_slide;
        let bar = egui::Rect::from_center_size(
            egui::pos2(center_x, -HUD_BAR_HEIGHT * 0.5 + slide * (10.0 + HUD_BAR_HEIGHT)),
            egui::vec2(width, HUD_BAR_HEIGHT),
        );
        let mut action: Option<HudAction> = None;
        let mut handle_clicked = false;
        let mut hud_port = self.port_input.clone();
        let mut hud_go = false;

        egui::Area::new(egui::Id::new("nodcode_runner_hud"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(center_x - width * 0.5, 0.0))
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(width, 12.0 + HUD_BAR_HEIGHT),
                    egui::Sense::hover(),
                );
                let handle = egui::Rect::from_center_size(
                    egui::pos2(rect.center().x, 5.0),
                    egui::vec2(28.0, 10.0),
                );
                let response = ui.interact(
                    handle,
                    egui::Id::new("nodcode_runner_hud_handle"),
                    egui::Sense::click(),
                );
                if response.clicked() {
                    handle_clicked = true;
                }
                if response.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }

                let fill = if response.hovered() || slide > 0.2 {
                    palette::accent_deep()
                } else {
                    palette::border()
                };
                ui.painter()
                    .rect_filled(handle, egui::CornerRadius::same(5), fill);

                if slide > 0.02 {
                    let painter = ui.painter();
                    painter.rect_filled(
                        bar,
                        egui::CornerRadius::same(palette::RADIUS_CARD),
                        palette::editor(),
                    );
                    painter.rect_stroke(
                        bar,
                        egui::CornerRadius::same(palette::RADIUS_CARD),
                        egui::Stroke::new(1.0_f32, palette::border()),
                        egui::StrokeKind::Inside,
                    );
                    if slide > 0.5 {
                        let inner = bar.shrink2(egui::vec2(6.0, 4.0));
                        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                            ui.horizontal_centered(|ui| {
                                if pill(ui, "\u{2190} Back", false).clicked() {
                                    action = Some(HudAction::Back);
                                }
                                if pill(ui, "Reload", false).clicked() {
                                    action = Some(HudAction::Reload);
                                }
                                if pill(ui, "Profiler", false).clicked() {
                                    action = Some(HudAction::Profiler);
                                }
                                if pill(ui, "Console", console.open).clicked() {
                                    action = Some(HudAction::Console);
                                }
                                if pill(ui, "Eco Mode", eco).clicked() {
                                    action = Some(HudAction::Eco);
                                }
                                if pill(ui, "Pin", pinned).clicked() {
                                    action = Some(HudAction::Pin);
                                }
                                ui.label(
                                    egui::RichText::new("Port")
                                        .size(11.0)
                                        .color(palette::text_dim()),
                                );
                                let field = ui.add(
                                    egui::TextEdit::singleline(&mut hud_port)
                                        .desired_width(48.0)
                                        .font(egui::TextStyle::Small)
                                        .char_limit(5)
                                        .hint_text("8080"),
                                );
                                if field.lost_focus()
                                    && ui.input(|input| input.key_pressed(egui::Key::Enter))
                                {
                                    hud_go = true;
                                }
                                if pill(ui, "Go", false).clicked() {
                                    hud_go = true;
                                }
                            });
                        });
                    }
                }
            });

        self.port_input = hud_port;
        if hud_go {
            match parse_port(&self.port_input) {
                Some(port) => {
                    let _ = self.open_port(port, console);
                    ctx.request_repaint();
                }
                None => {
                    self.last_error =
                        Some("Enter a port between 1 and 65535.".to_string());
                }
            }
        }

        if handle_clicked {
            self.hud_pinned = !self.hud_pinned;
            self.pinned.store(self.hud_pinned, Ordering::Relaxed);
            ctx.request_repaint();
        }

        match action {
            Some(HudAction::Back) => {
                self.stop();
                self.session_ended = true;
                ctx.request_repaint();
            }
            Some(HudAction::Reload) => {
                if let Some(port) = self.port_preview {
                    let _ = self.open_port(port, console);
                } else {
                    self.reload_requested.store(true, Ordering::Relaxed);
                }
                ctx.request_repaint();
            }
            Some(HudAction::Profiler) => {
                self.profiler_requested.store(true, Ordering::Relaxed);
                ctx.request_repaint();
            }
            Some(HudAction::Console) => {
                console.open = !console.open;
                ctx.request_repaint();
            }
            Some(HudAction::Eco) => {
                let next = !self.eco();
                self.eco.store(next, Ordering::Relaxed);
                ctx.request_repaint();
            }
            Some(HudAction::Pin) => {
                self.hud_pinned = !self.hud_pinned;
                self.pinned.store(self.hud_pinned, Ordering::Relaxed);
                ctx.request_repaint();
            }
            None => {}
        }
    }
}

/// Control chosen in the floating preview HUD.
#[derive(Clone, Copy)]
enum HudAction {
    Back,
    Reload,
    Profiler,
    Console,
    Eco,
    Pin,
}

/// Draws one compact pill button.
fn pill(ui: &mut egui::Ui, label: &str, accent: bool) -> egui::Response {
    let (fill, color) = if accent {
        (palette::accent_deep(), palette::accent())
    } else {
        (palette::tile(), palette::text_muted())
    };
    ui.add(
        egui::Button::new(egui::RichText::new(label).size(12.0).color(color))
            .fill(fill)
            .corner_radius(egui::CornerRadius::same(palette::RADIUS_PILL))
            .min_size(egui::vec2(0.0, 26.0)),
    )
}

/// Draws one compact icon-only pill button.
fn icon_pill(ui: &mut egui::Ui, icon: Icon) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(26.0, 26.0), egui::Sense::click());
    let fill = if response.hovered() {
        palette::tile_hover()
    } else {
        palette::tile()
    };
    ui.painter()
        .rect_filled(rect, egui::CornerRadius::same(palette::RADIUS_PILL), fill);
    ui.painter().rect_stroke(
        rect,
        egui::CornerRadius::same(palette::RADIUS_PILL),
        egui::Stroke::new(1.0_f32, palette::border()),
        egui::StrokeKind::Inside,
    );
    icons::paint(
        ui.painter(),
        rect.center(),
        11.0,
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
    response
}

/// A live preview server plus the queues filled by the page bridge.
struct PreviewSession {
    server: Arc<Server>,
    stop: Arc<AtomicBool>,
    bridge: Bridge,
    thread: std::thread::JoinHandle<()>,
    url: String,
    port: u16,
}

/// Starts the local server for an already bundled and bridged document.
#[cfg(test)]
fn start_session(document: String) -> Result<PreviewSession, String> {
    start_session_with(document, Bridge::default())
}

/// Starts the local server with an explicit bridge shared with the runner.
fn start_session_with(document: String, bridge: Bridge) -> Result<PreviewSession, String> {
    let server = Server::http("127.0.0.1:0")
        .map_err(|error| format!("Could not start the local preview server: {error}"))?;
    let port = server
        .server_addr()
        .to_ip()
        .map(|address| address.port())
        .ok_or_else(|| "Could not determine the local preview server port.".to_string())?;
    let url = format!("http://127.0.0.1:{port}/");

    let server = Arc::new(server);
    let stop = Arc::new(AtomicBool::new(false));
    let thread_server = Arc::clone(&server);
    let thread_stop = Arc::clone(&stop);
    let thread_bridge = bridge.clone();
    let thread_document = Arc::new(document.into_bytes());
    let thread = std::thread::Builder::new()
        .name("nodcode-preview".to_string())
        .spawn(move || serve(thread_server, thread_stop, thread_bridge, thread_document))
        .map_err(|error| format!("Could not spawn the preview server thread: {error}"))?;

    Ok(PreviewSession {
        server,
        stop,
        bridge,
        thread,
        url,
        port,
    })
}

/// Serves the bundled document and receives bridge events until stopped.
fn serve(
    server: Arc<Server>,
    stop: Arc<AtomicBool>,
    bridge: Bridge,
    document: Arc<Vec<u8>>,
) {
    while !stop.load(Ordering::Relaxed) {
        match server.recv_timeout(Duration::from_millis(200)) {
            Ok(Some(request)) => handle_request(request, &document, &bridge),
            Ok(None) => {}
            Err(_) => break,
        }
    }
}

/// Reads a small JSON request body.
fn read_json(request: &mut Request, limit: usize) -> Option<serde_json::Value> {
    let mut raw = Vec::new();
    {
        let mut reader = request.as_reader().take(limit as u64);
        let _ = reader.read_to_end(&mut raw);
    }
    serde_json::from_slice::<serde_json::Value>(&raw).ok()
}

/// Wakes the egui event loop immediately after a page input or console event.
fn wake(bridge: &Bridge) {
    if let Ok(slot) = bridge.waker.lock() {
        if let Some(ctx) = slot.as_ref() {
            ctx.request_repaint();
        }
    }
}

/// Handles one HTTP request from the Chromium app window.
fn handle_request(mut request: Request, document: &Arc<Vec<u8>>, bridge: &Bridge) {
    let path = request
        .url()
        .split(['?', '#'])
        .next()
        .unwrap_or("/")
        .to_string();
    let is_get = request.method() == &Method::Get;
    let is_post = request.method() == &Method::Post;

    if is_get && (path == "/" || path == "/index.html") {
        let header = Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
            .expect("static header is valid");
        let response = Response::from_data(document.to_vec())
            .with_status_code(StatusCode(200))
            .with_header(header);
        let _ = request.respond(response);
        return;
    }

    if is_get && path == "/favicon.ico" {
        let _ = request.respond(Response::empty(StatusCode(204)));
        return;
    }

    if is_get && path == "/state" {
        let body = format!(
            "{{\"eco\":{},\"pinned\":{}}}",
            bridge.eco.load(Ordering::Relaxed),
            bridge.pinned.load(Ordering::Relaxed)
        );
        let header = Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
            .expect("static header is valid");
        let _ = request.respond(
            Response::from_string(body)
                .with_status_code(StatusCode(200))
                .with_header(header),
        );
        return;
    }

    if is_post && path == "/pulse" {
        bridge.pulse.store(true, Ordering::Relaxed);
        wake(bridge);
        let _ = request.respond(Response::empty(StatusCode(204)));
        return;
    }

    if is_post && path == "/event" {
        if let Some(value) = read_json(&mut request, 256 * 1024) {
            let level = match value.get("level").and_then(|value| value.as_str()) {
                Some("warn") => Level::Warn,
                Some("error") => Level::Error,
                Some("info") => Level::Info,
                _ => Level::Log,
            };
            if let Some(text) = value.get("text").and_then(|value| value.as_str()) {
                if let Ok(mut queue) = bridge.events.lock() {
                    if queue.len() >= MAX_EVENTS {
                        queue.remove(0);
                    }
                    queue.push(RunnerEvent {
                        level,
                        text: text.to_string(),
                    });
                }
            }
        }
        bridge.pulse.store(true, Ordering::Relaxed);
        wake(bridge);
        let _ = request.respond(Response::empty(StatusCode(204)));
        return;
    }

    if is_post && path == "/profiler" {
        if let Ok(sample) = serde_json::from_slice::<ProfileSample>(
            &read_body(&mut request, 512 * 1024),
        ) {
            if let Ok(mut queue) = bridge.profiles.lock() {
                if queue.len() >= MAX_PROFILES {
                    queue.remove(0);
                }
                queue.push(sample);
            }
        }
        let _ = request.respond(Response::empty(StatusCode(204)));
        return;
    }

    if is_post && path == "/control" {
        if let Some(value) = read_json(&mut request, 64 * 1024) {
            match value.get("action").and_then(|value| value.as_str()) {
                Some("close") | Some("back") => {
                    bridge.close_requested.store(true, Ordering::Relaxed);
                }
                Some("profiler") => {
                    bridge.profiler_requested.store(true, Ordering::Relaxed);
                }
                Some("reload") => {
                    bridge.pulse.store(true, Ordering::Relaxed);
                }
                Some("eco_on") => bridge.eco.store(true, Ordering::Relaxed),
                Some("eco_off") => bridge.eco.store(false, Ordering::Relaxed),
                Some("pin_on") => bridge.pinned.store(true, Ordering::Relaxed),
                Some("pin_off") => bridge.pinned.store(false, Ordering::Relaxed),
                _ => {}
            }
        }
        wake(bridge);
        let _ = request.respond(Response::empty(StatusCode(204)));
        return;
    }

    let _ = request
        .respond(Response::from_string("Not found").with_status_code(StatusCode(404)));
}

/// Reads a raw request body up to a hard limit.
fn read_body(request: &mut Request, limit: usize) -> Vec<u8> {
    let mut raw = Vec::new();
    {
        let mut reader = request.as_reader().take(limit as u64);
        let _ = reader.read_to_end(&mut raw);
    }
    raw
}

/// Stops a preview browser without blocking the UI thread.
fn reap_preview(mut child: std::process::Child) {
    let _ = child.kill();
    std::thread::spawn(move || {
        let _ = child.wait();
    });
}

/// Parses a user-entered port in the range `1..=65535`.
pub fn parse_port(text: &str) -> Option<u16> {
    let trimmed = text.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let port = trimmed.parse::<u16>().ok()?;
    if port == 0 {
        None
    } else {
        Some(port)
    }
}

/// Opens a localhost port in the system browser.
pub fn open_in_system_browser(port: u16) -> Result<(), String> {
    let url = format!("http://127.0.0.1:{port}/");
    open::that(url).map_err(|error| format!("Could not open the system browser: {error}"))
}

/// Launches a chromeless app window, falling back to the desktop opener.
/// Returns the child process when the browser runs with an isolated profile,
/// so the back and close controls can shut the preview window down again.
fn launch_preview(url: &str, port: u16) -> Result<Option<std::process::Child>, String> {
    let candidates = [
        "chromium",
        "google-chrome",
        "chromium-browser",
        "brave-browser",
        "microsoft-edge",
    ];
    let profile = std::env::temp_dir().join(format!("nodcode-preview-{port}"));
    let _ = std::fs::create_dir_all(&profile);
    let mut last_error: Option<String> = None;

    for binary in candidates {
        let spawned = std::process::Command::new(binary)
            .arg(format!("--app={url}"))
            .arg("--window-size=1280,860")
            .arg("--no-first-run")
            .arg("--no-default-browser-check")
            .arg(format!("--user-data-dir={}", profile.display()))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match spawned {
            Ok(child) => return Ok(Some(child)),
            Err(error) => last_error = Some(format!("{binary}: {error}")),
        }
    }

    match open::that(url) {
        Ok(()) => Ok(None),
        Err(error) => Err(format!(
            "Could not open the preview window ({}): {error}",
            last_error.unwrap_or_else(|| "no supported browser was found".to_string())
        )),
    }
}

// ---------------------------------------------------------------------------
// HTML bundling
// ---------------------------------------------------------------------------

/// Inlines every local stylesheet and script into one HTML document.
pub fn bundle_html(html_path: &Path) -> Result<String, String> {
    let html = std::fs::read_to_string(html_path).map_err(|error| {
        format!(
            "Could not read the main HTML file {}: {error}",
            html_path.display()
        )
    })?;
    let parent = html_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let lower = html.to_ascii_lowercase();

    let mut output = String::with_capacity(html.len() + 1024);
    let mut copied = 0usize;
    let mut cursor = 0usize;

    while cursor < html.len() {
        let Some(offset) = html[cursor..].find('<') else {
            break;
        };
        let start = cursor + offset;

        if html[start..].starts_with("<!--") {
            if let Some(end) = html[start + 4..].find("-->") {
                cursor = start + 4 + end + 3;
                continue;
            }
            break;
        }

        let next = html.as_bytes().get(start + 1).copied();
        let looks_like_tag = matches!(next, Some(b'/') | Some(b'!') | Some(b'?'))
            || next.map(|byte| byte.is_ascii_alphabetic()).unwrap_or(false);
        if !looks_like_tag {
            // A bare "<" in text content, not an element boundary.
            cursor = start + 1;
            continue;
        }

        let Some(tag_end) = find_tag_end(&html, start) else {
            break;
        };
        let tag = &html[start..=tag_end];
        let name = tag_name(tag);

        let replacement = match name.as_str() {
            "link" => bundle_link(tag, parent),
            "script" => bundle_script(tag, parent),
            _ => None,
        };
        let replaced = replacement.is_some();

        if let Some(new_tag) = replacement {
            output.push_str(&html[copied..start]);
            output.push_str(&new_tag);
            copied = tag_end + 1;
        }

        if name == "script" || name == "style" {
            // Skip raw text so tags inside scripts or styles are never touched.
            let closing = format!("</{name}");
            if let Some(close_offset) = lower[tag_end + 1..].find(&closing) {
                let close_start = tag_end + 1 + close_offset;
                if let Some(close_end) = find_tag_end(&html, close_start) {
                    if replaced {
                        // The bundled replacement already contains a closing tag.
                        copied = close_end + 1;
                    }
                    cursor = close_end + 1;
                    continue;
                }
            }
        }

        cursor = tag_end + 1;
    }

    output.push_str(&html[copied..]);
    Ok(output)
}

/// Bundles one `<link>` tag when it is a local stylesheet.
fn bundle_link(tag: &str, parent: &Path) -> Option<String> {
    let attributes = parse_attributes(tag);
    let href = stylesheet_href(&attributes)?;
    if is_remote_url(&href) {
        return None;
    }
    let path = local_asset_path(&href, parent);
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    if content.is_empty() {
        Some(String::from("<style></style>"))
    } else {
        Some(format!("<style>\n{content}\n</style>"))
    }
}

/// Bundles one `<script src>` tag when the source is local.
fn bundle_script(tag: &str, parent: &Path) -> Option<String> {
    let attributes = parse_attributes(tag);
    let src = attributes
        .iter()
        .find(|attribute| attribute.name == "src" && !attribute.value.trim().is_empty())?;
    if is_remote_url(&src.value) {
        return None;
    }

    let path = local_asset_path(&src.value, parent);
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    // Keep an inline `</script>` from terminating the generated tag early.
    let content = content.replace("</script", "<\\/script");

    let before = tag[..src.name_start].trim_end();
    let after = tag[src.end..].trim_start();
    let after = after.strip_prefix('/').unwrap_or(after).trim_start();
    let opening = if after.starts_with('>') {
        format!("{before}{after}")
    } else {
        format!("{before} {after}")
    };
    Some(format!("{opening}\n{content}\n</script>"))
}

/// One parsed HTML attribute with the byte span needed to remove it.
struct Attribute {
    name: String,
    value: String,
    name_start: usize,
    end: usize,
}

/// Parses attributes of a single tag (including its angle brackets).
fn parse_attributes(tag: &str) -> Vec<Attribute> {
    let bytes = tag.as_bytes();
    let len = bytes.len();
    let mut index = 1usize;

    while index < len
        && !bytes[index].is_ascii_whitespace()
        && bytes[index] != b'>'
        && bytes[index] != b'/'
    {
        index += 1;
    }

    let mut attributes = Vec::new();
    while index < len {
        while index < len && (bytes[index].is_ascii_whitespace() || bytes[index] == b'/') {
            index += 1;
        }
        if index >= len || bytes[index] == b'>' || bytes[index] == b'<' {
            break;
        }

        let name_start = index;
        while index < len
            && !bytes[index].is_ascii_whitespace()
            && bytes[index] != b'='
            && bytes[index] != b'>'
            && bytes[index] != b'/'
        {
            index += 1;
        }
        let name = tag[name_start..index].to_ascii_lowercase();

        let mut cursor = index;
        while cursor < len && bytes[cursor].is_ascii_whitespace() {
            cursor += 1;
        }

        let mut value = String::new();
        if cursor < len && bytes[cursor] == b'=' {
            cursor += 1;
            while cursor < len && bytes[cursor].is_ascii_whitespace() {
                cursor += 1;
            }
            if cursor < len && (bytes[cursor] == b'"' || bytes[cursor] == b'\'') {
                let quote = bytes[cursor];
                cursor += 1;
                let value_start = cursor;
                while cursor < len && bytes[cursor] != quote {
                    cursor += 1;
                }
                value = tag[value_start..cursor].to_string();
                if cursor < len {
                    cursor += 1;
                }
            } else {
                let value_start = cursor;
                while cursor < len
                    && !bytes[cursor].is_ascii_whitespace()
                    && bytes[cursor] != b'>'
                {
                    cursor += 1;
                }
                value = tag[value_start..cursor].to_string();
            }
        }

        attributes.push(Attribute {
            name,
            value,
            name_start,
            end: cursor,
        });
        index = cursor;
    }
    attributes
}

/// Returns the href of a `<link rel="stylesheet">` tag, if present.
fn stylesheet_href(attributes: &[Attribute]) -> Option<String> {
    let rel = attributes
        .iter()
        .find(|attribute| attribute.name == "rel")?;
    if !rel
        .value
        .split_ascii_whitespace()
        .any(|part| part.eq_ignore_ascii_case("stylesheet"))
    {
        return None;
    }
    let href = attributes
        .iter()
        .find(|attribute| attribute.name == "href")?;
    let value = href.value.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// True for URLs that must be left untouched.
fn is_remote_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("//")
        || lower.starts_with("data:")
        || lower.starts_with("blob:")
        || lower.starts_with("javascript:")
        || lower.starts_with("mailto:")
        || lower.starts_with('#')
}

/// Resolves one local asset URL against the HTML file's parent folder.
fn local_asset_path(url: &str, parent: &Path) -> PathBuf {
    let without_fragment = url.split(['?', '#']).next().unwrap_or(url);
    parent.join(percent_decode(without_fragment))
}

/// Decodes `%XX` escapes so paths with spaces still resolve.
fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0usize;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let high = (bytes[index + 1] as char).to_digit(16);
            let low = (bytes[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                decoded.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8(decoded).unwrap_or_else(|_| input.to_string())
}

/// Returns the index of the `>` that closes a tag, ignoring quoted text.
fn find_tag_end(html: &str, start: usize) -> Option<usize> {
    let bytes = html.as_bytes();
    let mut quote = 0u8;
    for (offset, byte) in bytes[start..].iter().enumerate() {
        match *byte {
            b'"' | b'\'' => {
                if quote == 0 {
                    quote = *byte;
                } else if quote == *byte {
                    quote = 0;
                }
            }
            b'>' if quote == 0 => return Some(start + offset),
            _ => {}
        }
    }
    None
}

/// Returns the lowercase name of a tag.
fn tag_name(tag: &str) -> String {
    let bytes = tag.as_bytes();
    let mut index = 1usize;
    if index < bytes.len() && bytes[index] == b'/' {
        index += 1;
    }
    let start = index;
    while index < bytes.len()
        && (bytes[index].is_ascii_alphanumeric()
            || bytes[index] == b'-'
            || bytes[index] == b'_'
            || bytes[index] == b':')
    {
        index += 1;
    }
    tag[start..index].to_ascii_lowercase()
}

// ---------------------------------------------------------------------------
// Page bridge
// ---------------------------------------------------------------------------

/// Inserts the bridge right after `<head>`, or at the start of the document.
fn inject_bridge(html: &str) -> String {
    let script = format!("<script>\n{BRIDGE_JS}\n</script>");
    let lower = html.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    let mut search = 0usize;

    while let Some(offset) = lower[search..].find("<head") {
        let position = search + offset;
        let boundary = bytes.get(position + 5).copied();
        let is_head_tag = matches!(
            boundary,
            Some(b'>') | Some(b'/') | Some(b' ') | Some(b'\t') | Some(b'\r') | Some(b'\n')
        );
        if is_head_tag {
            if let Some(end) = find_tag_end(html, position) {
                let mut output = String::with_capacity(html.len() + script.len());
                output.push_str(&html[..=end]);
                output.push_str(&script);
                output.push_str(&html[end + 1..]);
                return output;
            }
        }
        search = position + 5;
    }

    let insert_at = if lower.starts_with("<!doctype") {
        html.find('>').map(|position| position + 1).unwrap_or(0)
    } else {
        0
    };
    let mut output = String::with_capacity(html.len() + script.len());
    output.push_str(&html[..insert_at]);
    output.push_str(&script);
    output.push_str(&html[insert_at..]);
    output
}

/// In-page bridge: intercepts alerts and forwards console output to `/event`.
const BRIDGE_JS: &str = r##"
(function () {
  "use strict";

  var EVENT_ENDPOINT = "/event";
  var CONTROL_ENDPOINT = "/control";
  var PROFILER_ENDPOINT = "/profiler";
  var STATE_ENDPOINT = "/state";
  var PULSE_ENDPOINT = "/pulse";
  var MAX_LINES = 500;
  var FRAME_CAP = 280;

  var view = {
    ready: false,
    open: false,
    errors: 0,
    pending: []
  };

  var drawer = {
    open: false,
    pinned: false,
    value: 0,
    velocity: 0,
    raf: 0,
    last: 0,
    bar: null,
    profiler: false
  };

  var eco = false;
  var lastPulse = 0;
  var originalRaf = window.requestAnimationFrame.bind(window);
  var originalCancelRaf = window.cancelAnimationFrame.bind(window);
  var originalAdd = EventTarget.prototype.addEventListener;
  var originalRemove = EventTarget.prototype.removeEventListener;
  var originalSetTimeout = window.setTimeout;
  var originalClearTimeout = window.clearTimeout;
  var originalSetInterval = window.setInterval;
  var originalClearInterval = window.clearInterval;

  // Exact listener and timer tracking plus real frame phase measurement.
  var perf = {
    frames: [],
    jsMs: 0,
    jsSamples: 0,
    layoutMs: 0,
    layoutSamples: 0,
    commitMs: 0,
    commitSamples: 0,
    loafSeen: false,
    commitSeen: false,
    longTasks: 0,
    longTaskMs: 0,
    flushMs: 250,
    lastFlush: 0,
    lastFrame: 0,
    raf: 0,
    flushCount: 0,
    listeners: {},
    registry: new WeakMap(),
    timers: new Map(),
    firstPaint: 0,
    channel: null,
    pending: null
  };

  // Bridge UI must never pollute the page listener and timer counters.
  function listen(target, type, handler, options) {
    return originalAdd.call(target, type, handler, options);
  }

  function unlisten(target, type, handler, options) {
    return originalRemove.call(target, type, handler, options);
  }

  function post(path, payload) {
    try {
      fetch(path, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify(payload)
      }).catch(function () {});
    } catch (error) {
      /* The preview server may already be gone. */
    }
  }

  function report(level, text) {
    post(EVENT_ENDPOINT, { level: level, text: String(text) });
  }

  function postControl(action) {
    var body = JSON.stringify({ action: action });
    try {
      if (navigator.sendBeacon) {
        var blob = new Blob([body], { type: "application/json" });
        if (navigator.sendBeacon(CONTROL_ENDPOINT, blob)) return;
      }
    } catch (error) {
      /* Fall through to fetch. */
    }
    post(CONTROL_ENDPOINT, { action: action });
  }

  function format(value) {
    if (typeof value === "string") return value;
    if (value instanceof Error) return value.stack || value.message || String(value);
    try {
      var json = JSON.stringify(value);
      return json === undefined ? String(value) : json;
    } catch (error) {
      return String(value);
    }
  }

  function joinArgs(args) {
    var parts = [];
    for (var index = 0; index < args.length; index += 1) {
      parts.push(format(args[index]));
    }
    return parts.join(" ");
  }

  function groupNumber(value) {
    return String(value).replace(/\B(?=(\d{3})+(?!\d))/g, " ");
  }

  function colorFor(level) {
    if (level === "warn") return "#FDD663";
    if (level === "error") return "#F28B82";
    if (level === "info") return "#A8C7FA";
    return "#9AA0A6";
  }

  function now() {
    return performance.now();
  }

  function pulse() {
    var t = now();
    if (t - lastPulse < 200) return;
    lastPulse = t;
    post(PULSE_ENDPOINT, {});
  }

  function postProfile(payload, beacon) {
    if (beacon && navigator.sendBeacon) {
      try {
        var blob = new Blob([JSON.stringify(payload)], { type: "application/json" });
        if (navigator.sendBeacon(PROFILER_ENDPOINT, blob)) return;
      } catch (error) {
        /* Fall back to fetch. */
      }
    }
    post(PROFILER_ENDPOINT, payload);
  }

  function captureFlag(options) {
    if (typeof options === "boolean") return options ? "1" : "0";
    if (options && typeof options === "object" && options.capture) return "1";
    return "0";
  }

  function findEntry(record, type, listener, capture) {
    for (var index = 0; index < record.entries.length; index += 1) {
      var entry = record.entries[index];
      if (entry.type === type && entry.listener === listener && entry.capture === capture) {
        return entry;
      }
    }
    return null;
  }

  function releaseEntry(record, entry) {
    var index = record.entries.indexOf(entry);
    if (index < 0) return;
    record.entries.splice(index, 1);
    var remaining = (record.totals[entry.type] || 1) - 1;
    if (remaining > 0) {
      record.totals[entry.type] = remaining;
    } else {
      delete record.totals[entry.type];
    }
    var next = (perf.listeners[entry.type] || 1) - 1;
    if (next > 0) {
      perf.listeners[entry.type] = next;
    } else {
      delete perf.listeners[entry.type];
    }
  }

  function wrapListener(listener) {
    if (typeof listener === "function") {
      return function (event) {
        var start = now();
        try {
          return listener.call(this, event);
        } finally {
          perf.jsMs += now() - start;
          perf.jsSamples += 1;
        }
      };
    }
    if (listener && typeof listener.handleEvent === "function") {
      return {
        handleEvent: function (event) {
          var start = now();
          try {
            return listener.handleEvent(event);
          } finally {
            perf.jsMs += now() - start;
            perf.jsSamples += 1;
          }
        }
      };
    }
    return listener;
  }

  function addTracked(target, type, listener, options) {
    var key = String(type);
    var capture = captureFlag(options);
    var record = perf.registry.get(target);
    if (!record) {
      record = { entries: [], totals: {} };
      perf.registry.set(target, record);
    }
    var entry = findEntry(record, key, listener, capture);
    if (!entry) {
      var wrapped = wrapListener(listener);
      entry = { type: key, listener: listener, capture: capture, wrapped: wrapped };
      if (typeof wrapped === "function" && options && typeof options === "object" && options.once) {
        var inner = wrapped;
        entry.wrapped = function (event) {
          releaseEntry(record, entry);
          return inner.call(this, event);
        };
      }
      record.entries.push(entry);
      record.totals[key] = (record.totals[key] || 0) + 1;
      perf.listeners[key] = (perf.listeners[key] || 0) + 1;
      if (options && typeof options === "object" && options.signal) {
        try {
          originalAdd.call(options.signal, "abort", function () {
            releaseEntry(record, entry);
          }, { once: true });
        } catch (error) {
          /* Signals without abort support keep their entry until removal. */
        }
      }
    }
    return originalAdd.call(target, key, entry.wrapped, options);
  }

  function removeTracked(target, type, listener, options) {
    var key = String(type);
    var capture = captureFlag(options);
    var record = perf.registry.get(target);
    if (record) {
      var entry = findEntry(record, key, listener, capture);
      if (entry) {
        releaseEntry(record, entry);
        return originalRemove.call(target, key, entry.wrapped, options);
      }
    }
    return originalRemove.call(target, key, listener, options);
  }

  function listenerList() {
    var out = [];
    for (var key in perf.listeners) {
      if (perf.listeners[key] > 0) {
        out.push({ type: key, count: perf.listeners[key] });
      }
    }
    out.sort(function (a, b) { return b.count - a.count; });
    return out.slice(0, 12);
  }

  function listenerTotal() {
    var total = 0;
    for (var key in perf.listeners) total += perf.listeners[key];
    return total;
  }

  function timerList() {
    var grouped = {};
    perf.timers.forEach(function (timer) {
      var key = timer.type + ":" + timer.interval_ms;
      if (!grouped[key]) {
        grouped[key] = { type: timer.type, interval_ms: timer.interval_ms, count: 0 };
      }
      grouped[key].count += 1;
    });
    var out = [];
    for (var key in grouped) out.push(grouped[key]);
    return out.slice(0, 8);
  }

  function heapBytes() {
    if (performance.memory && performance.memory.usedJSHeapSize) {
      return performance.memory.usedJSHeapSize;
    }
    // WebKitGTK exposes no heap counters. Report zero so the Rust profiler can
    // substitute the real renderer RSS instead of a fabricated estimate.
    return 0;
  }

  function installProfiler() {
    if (!window.PerformanceObserver) return;
    try {
      new PerformanceObserver(function (list) {
        list.getEntries().forEach(function (entry) {
          if (entry.entryType === "longtask") {
            perf.longTasks += 1;
            perf.longTaskMs += entry.duration || 0;
          } else if (entry.entryType === "long-animation-frame") {
            var renderStart = entry.renderStart || 0;
            var layoutStart = entry.styleAndLayoutStart || 0;
            if (renderStart > 0 && layoutStart >= renderStart) {
              var layout = layoutStart - renderStart;
              if (layout > 0) {
                perf.layoutMs += layout;
                perf.layoutSamples += 1;
                perf.loafSeen = true;
              }
            }
          }
        });
      }).observe({ entryTypes: ["longtask", "long-animation-frame"] });
    } catch (error) {
      try {
        new PerformanceObserver(function (list) {
          list.getEntries().forEach(function (entry) {
            if (entry.entryType === "longtask") perf.longTasks += 1;
          });
        }).observe({ entryTypes: ["longtask"] });
      } catch (inner) {
        /* Long task timing is optional. */
      }
    }
    try {
      new PerformanceObserver(function (list) {
        list.getEntries().forEach(function (entry) {
          if (entry.entryType === "paint" && !perf.firstPaint) {
            perf.firstPaint = entry.startTime || 0;
          }
        });
      }).observe({ entryTypes: ["paint"] });
    } catch (error) {
      /* Paint timing is optional. */
    }
  }

  // Measure the real post-paint commit span with a MessageChannel task.
  function installCommitMeter() {
    if (typeof MessageChannel !== "function") return;
    try {
      perf.channel = new MessageChannel();
      perf.channel.port1.onmessage = function () {
        var pending = perf.pending;
        perf.pending = null;
        if (!pending) return;
        var span = now() - pending.start;
        if (!(span > 0) || span > 1000) return;
        perf.commitMs += span;
        perf.commitSamples += 1;
        perf.commitSeen = true;
      };
    } catch (error) {
      perf.channel = null;
    }
  }

  function measureCommit(start) {
    if (!perf.channel || perf.pending) return;
    perf.pending = { start: start };
    try {
      perf.channel.port2.postMessage(0);
    } catch (error) {
      perf.pending = null;
    }
  }

  // Wrap page callbacks so JS execution time is measured without a trace tool.
  EventTarget.prototype.addEventListener = function (type, listener, options) {
    if (!listener) return originalAdd.call(this, type, listener, options);
    return addTracked(this, type, listener, options);
  };

  EventTarget.prototype.removeEventListener = function (type, listener, options) {
    if (!listener) return originalRemove.call(this, type, listener, options);
    return removeTracked(this, type, listener, options);
  };

  window.requestAnimationFrame = function (callback) {
    if (typeof callback !== "function") return originalRaf(callback);
    return originalRaf(function (timestamp) {
      var start = now();
      try {
        return callback(timestamp);
      } finally {
        perf.jsMs += now() - start;
        perf.jsSamples += 1;
      }
    });
  };

  window.setTimeout = function (callback, delay) {
    var args = Array.prototype.slice.call(arguments, 2);
    var id = originalSetTimeout(function () {
      perf.timers.delete(id);
      if (typeof callback === "function") {
        var start = now();
        try {
          return callback.apply(this, args);
        } finally {
          perf.jsMs += now() - start;
          perf.jsSamples += 1;
        }
      }
    }, delay);
    perf.timers.set(id, { type: "timeout", interval_ms: Number(delay) || 0 });
    return id;
  };

  window.clearTimeout = function (id) {
    perf.timers.delete(id);
    return originalClearTimeout(id);
  };

  window.setInterval = function (callback, delay) {
    var args = Array.prototype.slice.call(arguments, 2);
    var id = originalSetInterval(function () {
      if (typeof callback === "function") {
        var start = now();
        try {
          return callback.apply(this, args);
        } finally {
          perf.jsMs += now() - start;
          perf.jsSamples += 1;
        }
      }
    }, delay);
    perf.timers.set(id, { type: "interval", interval_ms: Number(delay) || 0 });
    return id;
  };

  window.clearInterval = function (id) {
    perf.timers.delete(id);
    return originalClearInterval(id);
  };

  function timerTotal() {
    return perf.timers.size;
  }

  function flushProfile(beacon) {
    if (!perf.frames.length && !beacon) return;
    var frames = perf.frames.slice();
    perf.frames.length = 0;
    var count = frames.length || 1;
    var sum = 0;
    for (var index = 0; index < frames.length; index += 1) sum += frames[index];
    var frameAvg = frames.length ? sum / frames.length : 0;

    // Every layer is derived from measured work, never from fixed ratios.
    var jsAvg = perf.jsMs / count;
    var layoutAvg = perf.loafSeen ? perf.layoutMs / count : 0;
    var commitAvg = perf.commitSeen ? perf.commitMs / count : 0;
    var paintAvg = perf.commitSeen ? Math.max(0, commitAvg - jsAvg - layoutAvg) : 0;
    var idleAvg = frameAvg > 0
      ? Math.max(0, frameAvg - jsAvg - layoutAvg - paintAvg)
      : 0;

    postProfile({
      frames: frames,
      fps: frameAvg > 0 ? Math.min(280, 1000 / frameAvg) : 0,
      js_ms: jsAvg,
      layout_ms: layoutAvg,
      layout_measured: perf.loafSeen,
      paint_ms: paintAvg,
      paint_measured: perf.commitSeen,
      idle_ms: idleAvg,
      long_tasks: perf.longTasks,
      dom_nodes: document.getElementsByTagName("*").length,
      listener_total: listenerTotal(),
      listeners: listenerList(),
      timer_total: timerTotal(),
      timers: timerList(),
      heap_bytes: heapBytes()
    }, beacon);

    perf.jsMs = 0;
    perf.jsSamples = 0;
    perf.layoutMs = 0;
    perf.layoutSamples = 0;
    perf.commitMs = 0;
    perf.commitSamples = 0;
    perf.longTasks = 0;
    perf.longTaskMs = 0;
    perf.flushCount += 1;
    perf.lastFlush = now();
  }

  function scheduleFrame() {
    if (perf.raf) return;
    perf.raf = originalRaf(frameLoop);
  }

  function frameLoop(timestamp) {
    perf.raf = 0;
    var last = perf.lastFrame || timestamp;
    var delta = timestamp - last;
    perf.lastFrame = timestamp;
    if (delta > 0 && delta < 1000) {
      perf.frames.push(delta);
      if (perf.frames.length > FRAME_CAP) perf.frames.shift();
    }
    measureCommit(timestamp);
    if (perf.frames.length && now() - perf.lastFlush >= perf.flushMs) {
      flushProfile(false);
    }
    scheduleFrame();
  }

  function applyEco() {
    var button = document.getElementById("nodcode-eco");
    if (button) {
      button.textContent = eco ? "Eco On" : "Eco Mode";
      button.classList.toggle("active", eco);
      button.title = eco ? "Eco Mode enabled" : "Enable Eco Mode";
    }
    perf.flushMs = eco ? 1000 : 250;
  }

  function syncPin() {
    var button = document.getElementById("nodcode-pin");
    if (!button) return;
    button.classList.toggle("active", drawer.pinned);
    button.title = drawer.pinned ? "Unpin the control bar" : "Pin the control bar";
  }

  function togglePin() {
    drawer.pinned = !drawer.pinned;
    syncPin();
    postControl(drawer.pinned ? "pin_on" : "pin_off");
    if (drawer.pinned) setDrawer(true);
    pulse();
  }

  function startDrawer() {
    if (drawer.raf) return;
    drawer.last = now();
    drawer.raf = originalRaf(stepDrawer);
  }

  function setDrawer(open) {
    if (drawer.open === open) return;
    drawer.open = open;
    startDrawer();
  }

  var closeTimer = 0;

  function cancelClose() {
    if (closeTimer) {
      originalClearTimeout(closeTimer);
      closeTimer = 0;
    }
    setDrawer(true);
  }

  function scheduleClose() {
    if (drawer.pinned) return;
    if (closeTimer) originalClearTimeout(closeTimer);
    closeTimer = originalSetTimeout(function () {
      closeTimer = 0;
      if (!drawer.pinned) setDrawer(false);
    }, 120);
  }

  function stepDrawer() {
    drawer.raf = 0;
    var t = now();
    var dt = Math.min(1 / 30, Math.max(1 / 280, (t - drawer.last) / 1000));
    drawer.last = t;
    var target = drawer.open ? 1 : 0;
    var stiffness = 280;
    var damping = 2 * Math.sqrt(stiffness);
    var force = -stiffness * (drawer.value - target) - damping * drawer.velocity;
    drawer.velocity += force * dt;
    drawer.value += drawer.velocity * dt;
    if (Math.abs(drawer.value - target) < 0.001 && Math.abs(drawer.velocity) < 0.01) {
      drawer.value = target;
      drawer.velocity = 0;
    }
    var bar = drawer.bar;
    if (bar) {
      bar.style.transform = "translateY(" + (-(1 - drawer.value) * 48).toFixed(2) + "px)";
      bar.style.opacity = drawer.value.toFixed(3);
      bar.style.pointerEvents = drawer.value > 0.4 ? "auto" : "none";
    }
    if (drawer.value !== target || Math.abs(drawer.velocity) > 0.01) startDrawer();
  }

  function syncPinState(pinned) {
    if (drawer.pinned === pinned) return;
    drawer.pinned = pinned;
    syncPin();
    if (pinned) setDrawer(true);
  }

  function pullState() {
    if (document.hidden) return;
    fetch(STATE_ENDPOINT, { cache: "no-store" })
      .then(function (response) { return response.json(); })
      .then(function (state) {
        if (typeof state.eco === "boolean" && state.eco !== eco) {
          eco = state.eco;
          applyEco();
        }
        if (typeof state.pinned === "boolean") syncPinState(state.pinned);
      })
      .catch(function () {});
  }

  function installStyles() {
    if (document.getElementById("nodcode-preview-style")) return;
    var style = document.createElement("style");
    style.id = "nodcode-preview-style";
    style.textContent = `
#nodcode-drawer { position: fixed; top: 0; left: 50%; transform: translateX(-50%); z-index: 2147483001; display: flex; flex-direction: column; align-items: center; pointer-events: none; font-family: Roboto, system-ui, -apple-system, sans-serif; }
#nodcode-handle { width: 28px; height: 10px; border-radius: 0 0 6px 6px; background: #252236; border: 1px solid #34304A; border-top: 0; cursor: pointer; pointer-events: auto; opacity: 0.8; box-shadow: 0 4px 12px rgba(0, 0, 0, 0.35); transition: opacity 0.18s ease, background 0.18s ease; }
#nodcode-handle:hover { opacity: 1; background: #7C3AED; border-color: #A78BFA; }
#nodcode-bar { margin-top: 4px; height: 38px; box-sizing: border-box; padding: 0 8px; display: flex; align-items: center; gap: 4px; background: #13121C; border: 1px solid #252236; border-radius: 8px; box-shadow: 0 18px 44px rgba(0, 0, 0, 0.5); opacity: 0; transform: translateY(-48px); pointer-events: none; }
.nodcode-ui-pill { appearance: none; border: 1px solid #252236; margin: 0; padding: 0 11px; height: 26px; min-width: 26px; display: inline-flex; align-items: center; justify-content: center; gap: 6px; border-radius: 4px; background: #1B1926; color: #8A85A3; font: 600 11px/1 Roboto, system-ui, -apple-system, sans-serif; cursor: pointer; transition: background 0.15s ease, color 0.15s ease, border-color 0.15s ease; }
.nodcode-ui-pill:hover { background: #242135; color: #F3F1FA; }
.nodcode-ui-pill.active { background: #7C3AED; border-color: #A78BFA; color: #F3F1FA; }
.nodcode-ui-icon { width: 26px; padding: 0; font-size: 14px; font-weight: 500; }
.nodcode-mini { height: 22px; min-width: 22px; padding: 0 8px; font-size: 10.5px; }
.nodcode-badge { display: none; min-width: 16px; height: 16px; padding: 0 5px; border-radius: 999px; background: #F87171; color: #13121C; font: 700 10px/16px Roboto, system-ui, sans-serif; text-align: center; }
#nodcode-console { position: fixed; left: 50%; bottom: 14px; width: min(760px, calc(100vw - 28px)); max-height: 46vh; display: flex; flex-direction: column; background: #13121C; border: 1px solid #252236; border-radius: 10px; box-shadow: 0 24px 64px rgba(0, 0, 0, 0.55); z-index: 2147483002; transform: translate(-50%, calc(100% + 28px)); opacity: 0; pointer-events: none; transition: transform 0.24s cubic-bezier(0.2, 0.8, 0.2, 1), opacity 0.2s ease; font-family: Roboto, system-ui, -apple-system, sans-serif; color: #F3F1FA; overflow: hidden; }
#nodcode-console.open { transform: translate(-50%, 0); opacity: 1; pointer-events: auto; }
#nodcode-console-head { display: flex; align-items: center; gap: 8px; padding: 10px 14px; }
#nodcode-console-title { font-size: 12px; font-weight: 600; letter-spacing: 0.01em; }
#nodcode-console-head .nodcode-mini { margin-left: 6px; }
#nodcode-console-body { overflow-y: auto; padding: 2px 14px 14px; font: 12px/1.5 "SFMono-Regular", Menlo, Consolas, monospace; }
.nodcode-line { display: flex; gap: 8px; padding: 2px 0; white-space: pre-wrap; word-break: break-word; color: #F3F1FA; }
.nodcode-dot { flex: 0 0 auto; width: 6px; height: 6px; margin-top: 6px; border-radius: 50%; background: currentColor; }
.nodcode-empty { color: #5B5770; font-size: 12px; padding: 4px 0 8px; }
`;
    (document.head || document.documentElement).appendChild(style);
  }

  function updateBadge() {
    var badge = document.getElementById("nodcode-console-badge");
    if (!badge) return;
    badge.textContent = groupNumber(view.errors);
    badge.style.display = view.errors > 0 ? "inline-flex" : "none";
  }

  function appendLine(level, text) {
    if (!view.ready) {
      view.pending.push([level, String(text)]);
      if (document.readyState !== "loading") ensureUi();
      return;
    }

    var body = document.getElementById("nodcode-console-body");
    if (!body) return;
    var empty = body.querySelector(".nodcode-empty");
    if (empty) empty.remove();

    var row = document.createElement("div");
    row.className = "nodcode-line";

    var dot = document.createElement("span");
    dot.className = "nodcode-dot";
    dot.style.color = colorFor(level);

    var message = document.createElement("span");
    message.textContent = String(text);

    row.appendChild(dot);
    row.appendChild(message);
    body.appendChild(row);

    while (body.childElementCount > MAX_LINES) {
      body.removeChild(body.firstElementChild);
    }

    body.scrollTop = body.scrollHeight;

    if (level === "error") {
      view.errors += 1;
      updateBadge();
    }
  }

  function setOpen(open) {
    view.open = open;
    var panel = document.getElementById("nodcode-console");
    if (panel) panel.classList.toggle("open", open);
    var toggle = document.getElementById("nodcode-console-toggle");
    if (toggle) toggle.classList.toggle("active", open);
  }

  function clearConsole() {
    var body = document.getElementById("nodcode-console-body");
    if (body) {
      body.textContent = "";
      var empty = document.createElement("div");
      empty.className = "nodcode-empty";
      empty.textContent = "No output";
      body.appendChild(empty);
    }
    view.errors = 0;
    updateBadge();
  }

  function closePreview(action) {
    postControl(action);
    originalSetTimeout(function () {
      try {
        window.close();
      } catch (error) {
        /* The server also stops the preview on the control request. */
      }
    }, 60);
  }

  function pill(id, label, iconOnly, title) {
    var button = document.createElement("button");
    button.type = "button";
    button.id = id;
    button.className = "nodcode-ui-pill" + (iconOnly ? " nodcode-ui-icon" : "");
    button.textContent = label;
    if (title) button.title = title;
    return button;
  }

  function ensureUi() {
    if (view.ready || !document.body) return;
    installStyles();

    // Full-bleed preview: no static header. Only a pull-tab and a floating
    // top-center control bar live above the page.
    var root = document.createElement("div");
    root.id = "nodcode-drawer";

    var bar = document.createElement("div");
    bar.id = "nodcode-bar";
    drawer.bar = bar;

    var back = pill("nodcode-back", "← Back", false, "Back");    listen(back, "click", function () { closePreview("back"); });

    var reload = pill("nodcode-reload", "Reload", false, "Reload the preview");
    listen(reload, "click", function () {
      flushProfile(true);
      postControl("reload");
      location.reload();
    });

    var profiler = pill("nodcode-profiler", "Profiler", false, "Open the frame profiler");
    listen(profiler, "click", function () {
      drawer.profiler = !drawer.profiler;
      profiler.classList.toggle("active", drawer.profiler);
      postControl("profiler");
      pulse();
    });

    var toggle = pill("nodcode-console-toggle", "Console", false, "Toggle the console");
    var badge = document.createElement("span");
    badge.id = "nodcode-console-badge";
    badge.className = "nodcode-badge";
    toggle.appendChild(badge);

    var ecoButton = pill("nodcode-eco", "Eco Mode", false, "Enable Eco Mode");
    listen(ecoButton, "click", function () {
      eco = !eco;
      applyEco();
      postControl(eco ? "eco_on" : "eco_off");
      pulse();
    });

    var pinButton = pill("nodcode-pin", "Pin", false, "Pin the control bar");
    listen(pinButton, "click", togglePin);

    bar.appendChild(back);
    bar.appendChild(reload);
    bar.appendChild(profiler);
    bar.appendChild(toggle);
    bar.appendChild(ecoButton);
    bar.appendChild(pinButton);

    var handle = document.createElement("div");
    handle.id = "nodcode-handle";
    handle.title = "Preview controls";
    listen(handle, "mouseenter", cancelClose);
    listen(handle, "mouseleave", scheduleClose);
    listen(handle, "click", function (event) {
      event.stopPropagation();
      togglePin();
    });

    listen(bar, "mouseenter", cancelClose);
    listen(bar, "mouseleave", scheduleClose);
    listen(root, "mouseleave", scheduleClose);

    root.appendChild(handle);
    root.appendChild(bar);
    document.body.appendChild(root);

    var panel = document.createElement("section");
    panel.id = "nodcode-console";

    var head = document.createElement("div");
    head.id = "nodcode-console-head";

    var title = document.createElement("span");
    title.id = "nodcode-console-title";
    title.textContent = "Console";

    var spacer = document.createElement("span");
    spacer.style.flex = "1 1 auto";

    var clear = pill("nodcode-console-clear", "Clear", false, "Clear console");
    clear.classList.add("nodcode-mini");
    listen(clear, "click", function () { clearConsole(); });

    var collapse = pill("nodcode-console-close", "X", true, "Hide console");
    collapse.classList.add("nodcode-mini");
    listen(collapse, "click", function () { setOpen(false); });

    head.appendChild(title);
    head.appendChild(spacer);
    head.appendChild(clear);
    head.appendChild(collapse);

    var body = document.createElement("div");
    body.id = "nodcode-console-body";

    var empty = document.createElement("div");
    empty.className = "nodcode-empty";
    empty.textContent = "No output";
    body.appendChild(empty);

    panel.appendChild(head);
    panel.appendChild(body);
    document.body.appendChild(panel);

    listen(toggle, "click", function () {
      setOpen(!view.open);
      pulse();
    });

    view.ready = true;
    applyEco();
    syncPin();
    updateBadge();

    var pending = view.pending.splice(0, view.pending.length);
    for (var index = 0; index < pending.length; index += 1) {
      appendLine(pending[index][0], pending[index][1]);
    }
  }

  function modal(message) {
    var existing = document.getElementById("nodcode-modal-root");
    if (existing) existing.remove();

    var root = document.createElement("div");
    root.id = "nodcode-modal-root";
    root.style.cssText = "position:fixed;inset:0;z-index:2147483647;display:flex;align-items:center;justify-content:center;background:rgba(0,0,0,0.55);opacity:0;transition:opacity .18s ease;font-family:Roboto,system-ui,-apple-system,sans-serif;";

    var card = document.createElement("div");
    card.style.cssText = "min-width:280px;max-width:420px;background:#1E1F20;color:#E3E3E3;border-radius:20px;padding:24px;box-shadow:0 18px 48px rgba(0,0,0,0.45);transform:scale(0.92);opacity:0;transition:transform .18s cubic-bezier(0.2,0.8,0.2,1),opacity .18s ease;";

    var text = document.createElement("div");
    text.textContent = String(message);
    text.style.cssText = "font-size:15px;line-height:1.5;white-space:pre-wrap;word-break:break-word;";

    var actions = document.createElement("div");
    actions.style.cssText = "display:flex;justify-content:flex-end;margin-top:20px;";

    var ok = document.createElement("button");
    ok.type = "button";
    ok.textContent = "OK";
    ok.style.cssText = "background:#004A77;color:#A8C7FA;border:none;border-radius:999px;padding:10px 24px;font-size:14px;font-weight:600;cursor:pointer;font-family:inherit;";

    actions.appendChild(ok);
    card.appendChild(text);
    card.appendChild(actions);
    root.appendChild(card);
    (document.body || document.documentElement).appendChild(root);

    originalRaf(function () {
      root.style.opacity = "1";
      card.style.transform = "scale(1)";
      card.style.opacity = "1";
    });

    function close() {
      root.style.opacity = "0";
      card.style.transform = "scale(0.94)";
      card.style.opacity = "0";
      unlisten(document, "keydown", onKey);
      originalSetTimeout(function () {
        if (root.parentNode) root.parentNode.removeChild(root);
      }, 180);
    }

    function onKey(event) {
      if (event.key === "Escape" || event.key === "Enter") {
        event.preventDefault();
        close();
      }
    }

    listen(ok, "click", function (event) {
      event.stopPropagation();
      close();
    });
    listen(root, "click", function (event) {
      if (event.target === root) close();
    });
    listen(document, "keydown", onKey);
    originalSetTimeout(function () { ok.focus(); }, 20);
  }

  ["log", "info", "warn", "error"].forEach(function (name) {
    var original = console[name];
    console[name] = function () {
      var text = joinArgs(arguments);
      appendLine(name, text);
      report(name, text);
      if (original) original.apply(console, arguments);
    };
  });

  window.alert = function (message) {
    var text = String(message);
    appendLine("log", "alert: " + text);
    report("log", "alert: " + text);
    modal(text);
  };

  window.onerror = function (message, source, line) {
    var text = String(message);
    if (source) text += " (" + source + ":" + line + ")";
    appendLine("error", text);
    report("error", text);
    return false;
  };

  listen(window, "error", function (event) {
    var target = event && event.target;
    if (target && target !== window && (target.src || target.href)) {
      var text = "Failed to load resource: " + (target.src || target.href);
      appendLine("error", text);
      report("error", text);
    }
  }, true);

  listen(window, "unhandledrejection", function (event) {
    var text = "Unhandled promise rejection: " + format(event && event.reason);
    appendLine("error", text);
    report("error", text);
  });

  window.__nodcode = {
    post: post,
    openConsole: function () { setOpen(true); },
    openProfiler: function () {
      drawer.profiler = true;
      postControl("profiler");
    }
  };

  installProfiler();
  installCommitMeter();
  perf.lastFlush = now();
  scheduleFrame();
  originalSetInterval(pullState, 1500);

  ["pointerdown", "keydown", "wheel", "touchstart"].forEach(function (name) {
    listen(window, name, pulse, { passive: true });
  });

  listen(document, "visibilitychange", function () {
    if (document.hidden) {
      // A hidden preview stops the frame loop and flushes the last window so
      // the runner keeps its idle throttle while the page is in the background.
      flushProfile(true);
      perf.pending = null;
      if (perf.raf) {
        originalCancelRaf(perf.raf);
        perf.raf = 0;
      }
      drawer.velocity = 0;
    } else {
      perf.lastFrame = 0;
      perf.lastFlush = now();
      scheduleFrame();
      pulse();
    }
  });

  listen(window, "pagehide", function () {
    flushProfile(true);
    postControl("close");
  });

  if (document.readyState === "loading") {
    listen(document, "DOMContentLoaded", ensureUi);
  } else {
    ensureUi();
  }
})();
"##;

#[cfg(test)]
mod tests {
    use super::{bundle_html, inject_bridge, start_session, Level, PreviewSession, Runner};
    use std::io::{Read, Write};
    use std::time::Duration;

    /// Sends one HTTP/1.1 request over a raw loopback socket.
    fn http_roundtrip(port: u16, method: &str, path: &str, body: Option<&str>) -> String {
        let body = body.unwrap_or("");
        let mut stream =
            std::net::TcpStream::connect(("127.0.0.1", port)).expect("connect to preview server");
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .expect("set read timeout");
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream
            .write_all(request.as_bytes())
            .expect("write preview request");
        let mut response = String::new();
        let _ = stream.read_to_string(&mut response);
        response
    }

    #[test]
    fn preview_server_serves_document_and_queues_bridge_events() {
        let document = inject_bridge(
            "<!doctype html><html><head></head><body><p>Hello</p></body></html>",
        );
        let session = start_session(document).expect("start preview session");
        let port: u16 = session
            .url
            .trim_start_matches("http://127.0.0.1:")
            .trim_end_matches('/')
            .parse()
            .expect("parse preview port");

        let response = http_roundtrip(port, "GET", "/", None);
        assert!(response.contains("200"), "unexpected response: {response}");
        assert!(
            response.contains("window.alert = function"),
            "bridge script was not served"
        );
        assert!(response.contains("Hello"), "document body was not served");
        for marker in [
            "nodcode-controls",
            "nodcode-back",
            "nodcode-console-toggle",
            "nodcode-console",
            "/control",
        ] {
            assert!(
                response.contains(marker),
                "missing preview UI marker: {marker}"
            );
        }

        let response = http_roundtrip(
            port,
            "POST",
            "/event",
            Some(r#"{"level":"error","text":"boom"}"#),
        );
        assert!(response.contains("204"), "unexpected response: {response}");

        let mut received = None;
        for _ in 0..100 {
            if let Ok(queue) = session.events.lock() {
                if let Some(event) = queue.first() {
                    received = Some((event.level, event.text.clone()));
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let (level, text) = received.expect("bridge event should be queued");
        assert_eq!(level, Level::Error);
        assert_eq!(text, "boom");

        let response = http_roundtrip(
            port,
            "POST",
            "/control",
            Some(r#"{"action":"close"}"#),
        );
        assert!(response.contains("204"), "unexpected response: {response}");
        let mut close_requested = false;
        for _ in 0..100 {
            if session
                .close_requested
                .load(std::sync::atomic::Ordering::Relaxed)
            {
                close_requested = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(close_requested, "close control should reach the runner");

        let PreviewSession {
            server,
            stop,
            events,
            close_requested,
            thread,
            url,
            ..
        } = session;
        let mut runner = Runner::default();
        runner.server = Some(server);
        runner.stop_flag = stop;
        runner.events = events;
        runner.close_requested = close_requested;
        runner.thread = Some(thread);
        runner.url = Some(url);
        runner.main = String::from("index.html");

        let mut console = crate::modules::console::ConsoleState::default();
        assert!(runner.running());
        runner.drain(&mut console);
        assert!(!runner.running(), "close control must stop the preview");
        assert!(console
            .lines
            .iter()
            .any(|line| line.text == "Preview closed"));
    }

    #[test]
    fn preview_page_hosts_console_controls_and_alert_modal() {
        let candidates = [
            "chromium",
            "google-chrome",
            "chromium-browser",
            "brave-browser",
        ];
        let Some(binary) = candidates.iter().find(|binary| {
            std::process::Command::new(binary)
                .arg("--version")
                .output()
                .is_ok()
        }) else {
            return;
        };

        let page = "<!doctype html><html><head><meta charset=\"utf-8\"></head>\
                    <body><script>console.log('boot'); alert('hello');</script></body></html>";
        let session = start_session(inject_bridge(page)).expect("start preview session");
        let profile = std::env::temp_dir().join(format!(
            "nodcode-headless-preview-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&profile);

        let run = |headless_flag: &str, profile: &std::path::Path| {
            std::process::Command::new(binary)
                .arg(headless_flag)
                .arg("--disable-gpu")
                .arg("--no-sandbox")
                .arg("--disable-dev-shm-usage")
                .arg(format!("--user-data-dir={}", profile.display()))
                .arg("--virtual-time-budget=2000")
                .arg("--dump-dom")
                .arg(&session.url)
                .output()
                .expect("run headless browser")
        };

        let mut output = run("--headless=new", &profile);
        if !output.status.success() {
            let _ = std::fs::remove_dir_all(&profile);
            output = run("--headless", &profile);
        }

        let dom = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        session
            .stop
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&profile);

        assert!(
            output.status.success(),
            "headless browser failed: {stderr}\n{dom}"
        );
        for marker in [
            "nodcode-controls",
            "nodcode-back",
            "nodcode-console-toggle",
            "nodcode-console",
        ] {
            assert!(dom.contains(marker), "missing DOM marker: {marker}");
        }
        assert!(
            dom.contains("alert: hello"),
            "alert was not captured into the in-page console"
        );
        assert!(
            dom.contains("boot"),
            "console.log was not captured into the in-page console"
        );
        assert!(
            dom.contains("nodcode-modal-root"),
            "alert modal overlay was not created"
        );

        let mut bridged = false;
        for _ in 0..200 {
            if let Ok(queue) = session.events.lock() {
                if queue.iter().any(|event| event.text == "boot") {
                    bridged = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(bridged, "console.log did not reach /event");
    }

    #[test]
    fn bundles_local_css_and_js_and_keeps_remote_urls() {
        let base = std::env::temp_dir().join(format!(
            "nodcode-bundle-test-{}",
            std::process::id()
        ));
        let nested = base.join("nested");
        std::fs::create_dir_all(&nested).expect("create test folders");

        std::fs::write(base.join("style.css"), "body { color: #E3E3E3; }")
            .expect("write css");
        std::fs::write(nested.join("app.js"), "console.log('hello');")
            .expect("write js");
        let html_path = base.join("index.html");
        std::fs::write(
            &html_path,
            "<!DOCTYPE html><html><head>\
             <LINK HREF='style.css' REL='stylesheet'>\
             <link rel=\"stylesheet\" href=\"https://cdn.example.com/remote.css\">\
             <link rel=\"stylesheet\" href=\"missing.css\">\
             <script defer src='./nested/app.js'></script>\
             <script src=\"missing.js\"></script>\
             </head><body>\
             <script src=\"https://cdn.example.com/lib.js\"></script>\
             </body></html>",
        )
        .expect("write html");

        let bundled = bundle_html(&html_path).expect("bundle succeeds");
        assert!(bundled.contains("<style>\nbody { color: #E3E3E3; }\n</style>"));
        assert!(bundled.contains("<style></style>"));
        assert!(bundled.contains("console.log('hello');"));
        assert!(bundled.contains("defer"));
        assert!(!bundled.contains("./nested/app.js"));
        assert!(bundled.contains("https://cdn.example.com/remote.css"));
        assert!(bundled.contains("https://cdn.example.com/lib.js"));
        assert_eq!(bundled.matches("</script>").count(), 3);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn injects_bridge_after_head_before_user_scripts() {
        let html = "<!DOCTYPE html><html><head><script>window.user = 1;</script></head><body></body></html>";
        let result = super::inject_bridge(html);
        let bridge = result.find("nodcode-modal-root").expect("bridge present");
        let user = result.find("window.user = 1;").expect("user script present");
        assert!(bridge < user);
        assert!(result.contains("window.alert = function (message)"));
    }
}

#[cfg(test)]
mod bridge_layout_tests {
    use super::BRIDGE_JS;

    /// Returns the CSS rule text for an element id, if present.
    fn css_rule(selector: &str) -> Option<&'static str> {
        let start = BRIDGE_JS.find(selector)?;
        let rest = &BRIDGE_JS[start..];
        let end = rest.find('}')?;
        Some(&rest[..=end])
    }

    #[test]
    fn top_bar_offers_only_back_and_console() {
        // The bar is built from exactly two controls: Back on the left, Console on the right.
        assert!(BRIDGE_JS.contains("Back"), "missing Back label");
        assert!(BRIDGE_JS.contains("Console"), "missing Console label");
        assert!(BRIDGE_JS.contains("controls.appendChild(back);"));
        assert!(BRIDGE_JS.contains("controls.appendChild(toggle);"));
        // The old close control must be gone from the bar.
        assert!(!BRIDGE_JS.contains("nodcode-close"));
        assert!(!BRIDGE_JS.contains(r#"closePreview("close")"#));
    }

    #[test]
    fn top_bar_is_a_full_width_strip_at_the_top() {
        let rule = css_rule("#nodcode-controls {").expect("top bar css present");
        assert!(rule.contains("position: fixed"), "{rule}");
        assert!(rule.contains("top: 0"), "{rule}");
        assert!(rule.contains("height: 52px"), "{rule}");
        assert!(rule.contains("left: 0") && rule.contains("right: 0"), "{rule}");
    }

    #[test]
    fn console_toggle_lives_in_the_bar_not_floating_bottom_right() {
        let toggle = css_rule("#nodcode-console-toggle {").expect("toggle css present");
        assert!(!toggle.contains("position: fixed"), "{toggle}");
        assert!(!toggle.contains("bottom:"), "{toggle}");
    }
}
