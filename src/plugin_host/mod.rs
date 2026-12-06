// Lightweight extension and plugin host.
//
// Plugins are declarative manifests inside `.nodcode/plugins`. Every `*.json`
// file registers a custom build command, code generator or linter that becomes
// available from the `Ctrl+P` command palette and the Plugins tab in Settings.
// A `*.wasm` module is registered as a WebAssembly plugin and executed through
// the `wasmtime` or `wasmi` CLI when one is installed on `PATH`.
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::modules::fmt_num::fmt_num;
use crate::modules::theme::palette;

/// Folder scanned for plugin manifests, relative to the project root.
const PLUGIN_DIR: &str = ".nodcode/plugins";

/// Kind of work a plugin performs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PluginKind {
    Build,
    Generator,
    Linter,
    Wasm,
}

impl PluginKind {
    /// Badge label shown in the Plugins tab and command palette.
    pub fn label(self) -> &'static str {
        match self {
            PluginKind::Build => "Build",
            PluginKind::Generator => "Generator",
            PluginKind::Linter => "Linter",
            PluginKind::Wasm => "Wasm",
        }
    }

    /// Human description used when a manifest omits it.
    fn default_description(self) -> &'static str {
        match self {
            PluginKind::Build => "Custom build command",
            PluginKind::Generator => "Custom code generator",
            PluginKind::Linter => "Custom linter",
            PluginKind::Wasm => "WebAssembly plugin",
        }
    }

    fn from_manifest(value: &str) -> PluginKind {
        match value.trim().to_ascii_lowercase().as_str() {
            "generator" | "generate" | "codegen" => PluginKind::Generator,
            "linter" | "lint" | "check" => PluginKind::Linter,
            "wasm" | "webassembly" => PluginKind::Wasm,
            _ => PluginKind::Build,
        }
    }
}

/// One discovered plugin.
pub struct Plugin {
    pub name: String,
    pub description: String,
    pub kind: PluginKind,
    pub command: String,
    pub available: bool,
}

/// JSON manifest written by the user inside `.nodcode/plugins`.
#[derive(Deserialize)]
struct Manifest {
    #[serde(default)]
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    command: String,
}

/// Discovered plugins for the active project.
pub struct PluginHost {
    root: PathBuf,
    plugins: Vec<Plugin>,
    error: Option<String>,
    wasmtime: bool,
    wasmi: bool,
}

impl Default for PluginHost {
    fn default() -> Self {
        Self {
            root: PathBuf::new(),
            plugins: Vec::new(),
            error: None,
            wasmtime: false,
            wasmi: false,
        }
    }
}

impl PluginHost {
    /// Discovers plugins for one project root.
    pub fn new(root: &Path) -> Self {
        let mut host = Self::default();
        host.set_root(root);
        host
    }

    /// Points the host at another project and rescans its plugin folder.
    pub fn set_root(&mut self, root: &Path) {
        self.root = root.to_path_buf();
        self.rescan();
    }

    /// Re-reads `.nodcode/plugins` and re-detects the Wasm runtimes.
    pub fn rescan(&mut self) {
        self.wasmtime = executable_in_path("wasmtime");
        self.wasmi = executable_in_path("wasmi");
        self.plugins.clear();
        self.error = None;

        let directory = self.root.join(PLUGIN_DIR);
        let Ok(entries) = std::fs::read_dir(&directory) else {
            return;
        };

        let mut errors = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            match path.extension().and_then(|value| value.to_str()) {
                Some(extension) if extension.eq_ignore_ascii_case("json") => {
                    match load_manifest(&path) {
                        Ok(plugin) => self.plugins.push(plugin),
                        Err(error) => errors.push(error),
                    }
                }
                Some(extension) if extension.eq_ignore_ascii_case("wasm") => {
                    self.plugins.push(self.wasm_plugin(&path));
                }
                _ => {}
            }
        }

        self.plugins
            .sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        if !errors.is_empty() {
            self.error = Some(errors.join(" · "));
        }
    }

    /// Discovered plugins in display order.
    pub fn list(&self) -> &[Plugin] {
        &self.plugins
    }

    /// Shell command for one plugin, or `None` when it cannot execute.
    pub fn command_for(&self, index: usize) -> Option<String> {
        let plugin = self.plugins.get(index)?;
        if plugin.available && !plugin.command.trim().is_empty() {
            Some(plugin.command.clone())
        } else {
            None
        }
    }

    /// Registers one `.wasm` module through the detected runtime.
    fn wasm_plugin(&self, path: &Path) -> Plugin {
        let name = path
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("wasm-plugin")
            .to_owned();
        let quoted = shell_quote(path);
        let (command, available, description) = if self.wasmtime {
            (
                format!("wasmtime run {quoted}"),
                true,
                PluginKind::Wasm.default_description().to_owned(),
            )
        } else if self.wasmi {
            (
                format!("wasmi {quoted}"),
                true,
                PluginKind::Wasm.default_description().to_owned(),
            )
        } else {
            (
                String::new(),
                false,
                "Install wasmtime or wasmi to execute this module".to_owned(),
            )
        };
        Plugin {
            name,
            description,
            kind: PluginKind::Wasm,
            command,
            available,
        }
    }

    /// Renders the Plugins tab and returns a plugin selected for execution.
    pub fn show_settings(&mut self, ui: &mut egui::Ui) -> Option<usize> {
        let mut run = None;
        let mut refresh = false;

        ui.label(
            egui::RichText::new("Extension host")
                .size(12.5)
                .strong()
                .color(palette::text()),
        );
        ui.label(
            egui::RichText::new(
                "Drop JSON manifests or .wasm modules into .nodcode/plugins. \
                 Every plugin is also reachable from Ctrl+P.",
            )
            .size(10.5)
            .color(palette::text_muted()),
        );
        ui.add_space(8.0);

        card(ui, |ui| {
            row(ui, "Plugin folder", PLUGIN_DIR);
            row(ui, "Manifest", "name · description · kind · command");
            row(
                ui,
                "Wasm runtimes",
                &format!(
                    "{} · {}",
                    if self.wasmtime {
                        "wasmtime"
                    } else {
                        "wasmtime missing"
                    },
                    if self.wasmi {
                        "wasmi"
                    } else {
                        "wasmi missing"
                    }
                ),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let button = egui::Button::new(
                    egui::RichText::new("Rescan")
                        .size(11.0)
                        .color(palette::text()),
                )
                .fill(palette::tile())
                .corner_radius(egui::CornerRadius::same(palette::RADIUS_PILL))
                .min_size(egui::Vec2::new(74.0, 24.0));
                if ui.add(button).clicked() {
                    refresh = true;
                }
                ui.label(
                    egui::RichText::new(format!(
                        "{} plugins registered",
                        fmt_num(self.plugins.len() as u64)
                    ))
                    .size(10.0)
                    .color(palette::text_dim()),
                );
            });
        });

        if let Some(error) = &self.error {
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(error.clone())
                    .size(10.0)
                    .color(palette::danger()),
            );
        }

        ui.add_space(8.0);
        if self.plugins.is_empty() {
            card(ui, |ui| {
                ui.label(
                    egui::RichText::new("No plugins registered yet")
                        .size(11.5)
                        .strong()
                        .color(palette::text()),
                );
                ui.label(
                    egui::RichText::new(
                        "Create .nodcode/plugins/example.json with a name, kind and command.",
                    )
                    .size(10.0)
                    .italics()
                    .color(palette::text_dim()),
                );
            });
            return run;
        }

        for (index, plugin) in self.plugins.iter().enumerate() {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(plugin.name.clone())
                            .size(11.5)
                            .strong()
                            .color(palette::text()),
                    );
                    badge(ui, plugin.kind);
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            let button = egui::Button::new(
                                egui::RichText::new("Run")
                                    .size(10.5)
                                    .color(if plugin.available {
                                        egui::Color32::WHITE
                                    } else {
                                        palette::text_dim()
                                    }),
                            )
                            .fill(if plugin.available {
                                palette::run()
                            } else {
                                palette::tile()
                            })
                            .corner_radius(egui::CornerRadius::same(palette::RADIUS_PILL))
                            .min_size(egui::Vec2::new(52.0, 22.0));
                            if ui.add_enabled(plugin.available, button).clicked() {
                                run = Some(index);
                            }
                        },
                    );
                });
                ui.label(
                    egui::RichText::new(plugin.description.clone())
                        .size(10.0)
                        .color(palette::text_muted()),
                );
                if !plugin.command.is_empty() {
                    ui.label(
                        egui::RichText::new(plugin.command.clone())
                            .size(9.5)
                            .monospace()
                            .color(palette::text_dim()),
                    );
                }
            });
            ui.add_space(6.0);
        }

        if refresh {
            self.rescan();
        }
        run
    }
}

/// Reads and validates one JSON manifest.
fn load_manifest(path: &Path) -> Result<Plugin, String> {
    let fallback_name = path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("plugin")
        .to_owned();
    let text = std::fs::read_to_string(path)
        .map_err(|error| format!("{fallback_name}: {error}"))?;
    let manifest = serde_json::from_str::<Manifest>(&text)
        .map_err(|error| format!("{fallback_name}: {error}"))?;
    if manifest.command.trim().is_empty() {
        return Err(format!("{fallback_name}: missing command"));
    }
    let kind = PluginKind::from_manifest(&manifest.kind);
    let name = if manifest.name.trim().is_empty() {
        fallback_name
    } else {
        manifest.name.trim().to_owned()
    };
    let description = if manifest.description.trim().is_empty() {
        kind.default_description().to_owned()
    } else {
        manifest.description.trim().to_owned()
    };
    Ok(Plugin {
        name,
        description,
        kind,
        command: manifest.command.trim().to_owned(),
        available: true,
    })
}

/// True when `name` resolves to a file on `PATH`.
fn executable_in_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|directory| {
                let candidate = directory.join(name);
                candidate.is_file()
            })
        })
        .unwrap_or(false)
}

/// Single-quotes a path for the POSIX shell.
fn shell_quote(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut quoted = String::with_capacity(raw.len() + 2);
    quoted.push('\'');
    for c in raw.chars() {
        if c == '\'' {
            quoted.push_str("'\\''");
        } else {
            quoted.push(c);
        }
    }
    quoted.push('\'');
    quoted
}

/// Rounded tonal card used by the Plugins tab.
fn card(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(palette::tile())
        .stroke(egui::Stroke::new(1.0_f32, palette::border()))
        .corner_radius(egui::CornerRadius::same(palette::RADIUS_TILE))
        .inner_margin(egui::Margin::same(10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui);
        });
}

/// One manifest information row.
fn row(ui: &mut egui::Ui, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(label)
                .size(10.0)
                .color(palette::text_dim()),
        );
        ui.with_layout(
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.label(
                    egui::RichText::new(value)
                        .size(10.0)
                        .monospace()
                        .color(palette::text_muted()),
                );
            },
        );
    });
}

/// Colored plugin kind badge.
fn badge(ui: &mut egui::Ui, kind: PluginKind) {
    let color = match kind {
        PluginKind::Build => palette::accent(),
        PluginKind::Generator => palette::warn(),
        PluginKind::Linter => palette::ok(),
        PluginKind::Wasm => palette::accent(),
    };
    ui.label(
        egui::RichText::new(kind.label())
            .size(8.5)
            .strong()
            .color(color),
    );
}
