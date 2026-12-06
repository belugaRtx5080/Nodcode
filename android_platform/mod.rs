// Android platform layer for the NodCode 2.0 cross-platform release.
//
// The desktop binary and the Android `cdylib` share the same `nodcode`
// library target. This module is compiled on every target: desktop builds use
// inert fallbacks, while `target_os = "android"` builds call the JNI hooks
// supplied by the Android host activity. Keeping the adapters here means the
// editor, harness and terminal modules never grow platform-specific branches.
pub mod ime_keyboard;
pub mod storage_paths;
pub mod webview_bridge;

use egui::Context;

/// Viewport width at or below which NodCode uses the touch workspace layout.
pub const MOBILE_WIDTH: f32 = 760.0;

/// True when the current viewport is narrow or driven by touch input.
pub fn is_mobile_viewport(ctx: &Context) -> bool {
    ctx.screen_rect().width() <= MOBILE_WIDTH || ctx.input(|input| input.any_touches())
}
