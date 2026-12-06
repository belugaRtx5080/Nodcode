# NodCode

**Version:** v2.5.0

NodCode is a local-first, native Rust GPU IDE built on `eframe` and `egui`. It renders every panel, animation, and editor surface through the native GPU pipeline instead of a web wrapper. The workspace combines a fast code editor, local agent tooling, compiler inspection, benchmarking, and a portable companion browser engine.

## Architecture

- **`src/` — Native Rust GPU IDE:** The desktop binary boots the shared library target from a 3-line `src/main.rs`. The IDE is organized as one-responsibility modules registered in `src/modules.rs`, with workspace UI in `src/app/`, settings in `src/settings/`, theming in `src/theme/`, and local tooling across editor, terminal, LSP, telemetry, and agent modules.
- **`tinynod/` — Portable TinyNod C++20 browser engine:** A standalone browser/runtime with raw POSIX networking, HTML/CSS parsing, layout, rasterization, a TypeScript/JavaScript bytecode VM, a WebAssembly stack VM, and a TinyBrowser inspector. NodCode launches it through `src/tinynod_bridge/` without embedding engine code into the Rust app.
- **`android_platform/` — ARM64 Android support:** Mobile host adapters (`AndroidManifest.xml`, IME/storage/WebView bridge helpers, and APK build script) link the same library target used by the desktop binary.

## Features & Keyboard Shortcuts

### Workspace Modes

| Mode | Description |
| --- | --- |
| **Classic** | Distraction-free editor-first workspace. |
| **Full** | Complete multi-panel workspace with side rails, terminal, console, preview, and tooling panes. |

### Core Features

- **NodBar:** Top-center morphing capsule and agent composer with animated status surfaces.
- **NodHarness:** Docked agent workspace with local GGUF/Ollama runtime discovery, tool execution, and chat/stats surfaces.
- **Compiler X-Ray:** Native inspection views for assembly, LLVM IR, and binary sections.
- **LSP Client:** Native language-server transport and diagnostics integration.
- **Bench Runner:** Native release-mode micro-benchmark execution.
- **TinyNod Engine:** Portable C++20 browser/runtime with DOM/CSS layout, JS/TS VM, Wasm VM, profiler dashboard, persisted `tinynod.cfg` settings, native OpenSSL HTTPS, localhost IPv4/IPv6 fallback and auto-detected Hi-DPI UI scaling.
- **TinyNod Bridge:** Persisted `WebKit | TinyNod` engine and `Full Browser | Bare Minimal` profile pills, automatic stale-binary CMake rebuilds, detached `--file`/`--port`/`--bare` launches, and a one-click `Run NodBench Pro` action.
- **Release & Patch Tracker:** Built-in version history, patch logging, and `CHANGELOG.md` export in Settings.

### Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `Ctrl+S` | Save the active file. |
| `Ctrl+F` | Open find in the editor. |
| `Ctrl+H` | Open find and replace in the editor. |
| `Ctrl+Z` | Undo the last editor change. |
| `Ctrl+Y` / `Ctrl+Shift+Z` | Redo the last editor change. |
| `Ctrl+Enter` | Send the current NodBar/NodHarness prompt. |

## Build & Run Commands

### NodCode (Rust desktop IDE)

```bash
# Run in development mode
cargo run

# Build an optimized release binary
cargo build --release

# Verify the project compiles cleanly
cargo check
```

### TinyNod (portable C++20 engine)

```bash
# Configure the TinyNod build
cmake -B tinynod/build -S tinynod

# Build the TinyNod binary
cmake --build tinynod/build

# Run TinyNod directly
./tinynod/build/tinynod
```

### Android APK (ARM64)

```bash
# Build the Android package (requires the Android SDK/NDK environment)
./android_platform/build_apk.sh
```

## Release Lineup & Version History

| Version | Date | Type | Summary |
| --- | --- | --- | --- |
| v2.5.0 | 2026-12-06 | MINOR | NodBench Pro 2.0: heavy uncapped data-dependent stress suite (250k×6 sieve, 60k-record sort, 40k string hashes, 800k object lookups, 600k FP64 matrix iterations) with 32-bit accumulators, fractional stage timing, verified cross-engine checksums and an uncapped throughput score. TinyNod gains bitwise/shift bytecode operators and a page-level `data-step-limit` VM budget. |
| v2.4.0 | 2026-12-06 | MINOR | TinyNod Hi-DPI UI scaling (auto-detected 125%–150%, Settings pills, `Ctrl+`/`Ctrl-`) plus real OpenSSL HTTPS, localhost IPv4/IPv6 normalization, redirects and chunked transfer support. |
| v2.3.0 | 2026-12-06 | MINOR | TinyNod bridge integration: persisted engine/profile selectors, automatic stale-binary CMake rebuilds, `--bare` launches and a one-click NodBench JS benchmark runner. |
| v2.2.0 | 2026-12-06 | MINOR | TinyNod runtime upgrade: template literals, timers, DOM creation/canvas 2D, Wasm globals, flex/overflow rendering, Bare Minimal mode and the NodBench JS suite with standalone HTML export. |
| v2.1.0 | 2026-12-06 | MINOR | Added the automatic Semantic Versioning/README release protocol and initialized the project README. |
| v2.0.0 | 2026-12-06 | MAJOR | Initial native Rust GPU IDE release with TinyNod engine, NodHarness, compiler tooling, telemetry, and Android platform adapters. |
