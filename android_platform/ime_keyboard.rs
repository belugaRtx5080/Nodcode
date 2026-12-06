// Android soft-keyboard bridge and the touch symbol bar.
//
// egui owns keyboard focus, so the IME state is derived from
// `Context::wants_keyboard_input()`. On Android the transition is forwarded to
// the host activity through a JNI-backed `extern "C"` hook, which shows or
// hides the native soft keyboard. On desktop the hook is a no-op.
use std::sync::atomic::{AtomicBool, Ordering};

use egui::{
    Context, CornerRadius, Id, Pos2, Rect, RichText, Stroke, Vec2,
};

use crate::modules::code_editor::CodeEditor;
use crate::modules::theme::palette;

use super::is_mobile_viewport;

/// Symbols inserted by the touch bar, in display order.
pub const SYMBOLS: [&str; 10] = ["TAB", "{", "}", "(", ")", ";", "=", "<", ">", "\""];

/// Last keyboard state pushed to the Android host.
static KEYBOARD_VISIBLE: AtomicBool = AtomicBool::new(false);

#[cfg(target_os = "android")]
extern "C" {
    /// Implemented by the Android host activity's JNI glue.
    ///
    /// The host resolves the `InputMethodManager`, then calls
    /// `showSoftInput` / `hideSoftInputFromWindow` on the native window.
    fn nodcode_android_set_ime_visible(visible: bool);
}

#[cfg(target_os = "android")]
fn set_ime_visible(visible: bool) {
    // The symbol is provided by the Android host at link time.
    unsafe { nodcode_android_set_ime_visible(visible) }
}

#[cfg(not(target_os = "android"))]
fn set_ime_visible(_visible: bool) {}

/// Mirrors egui's keyboard focus into the Android IME bridge.
///
/// Called once per frame before the workspace is painted, so the native
/// keyboard appears in the same frame that a text field gains focus.
pub fn sync(ctx: &Context) {
    let wants = ctx.wants_keyboard_input();
    let previous = KEYBOARD_VISIBLE.swap(wants, Ordering::Relaxed);
    if wants != previous {
        set_ime_visible(wants);
    }
}

/// Draws the touch symbol bar directly above the soft keyboard area.
///
/// The bar only appears on narrow or touch viewports while a text field owns
/// focus, so it never competes with the desktop chrome. Every button routes its
/// insertion through the rope-backed editor, preserving undo history.
pub fn symbol_bar(ctx: &Context, editor: &mut CodeEditor) {
    if !is_mobile_viewport(ctx) || !ctx.wants_keyboard_input() {
        return;
    }

    let screen = ctx.screen_rect();
    let height = 40.0;
    let rect = Rect::from_min_size(
        Pos2::new(screen.left(), screen.bottom() - height),
        Vec2::new(screen.width(), height),
    );

    egui::Area::new(Id::new("nodcode_mobile_symbol_bar"))
        .order(egui::Order::Foreground)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(palette::card())
                .stroke(Stroke::new(1.0_f32, palette::border()))
                .corner_radius(CornerRadius::same(0))
                .inner_margin(egui::Margin::symmetric(6, 4))
                .show(ui, |ui| {
                    ui.set_width((rect.width() - 12.0).max(1.0));
                    ui.horizontal_centered(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for symbol in SYMBOLS {
                            let response = ui.add(
                                egui::Button::new(
                                    RichText::new(symbol).size(11.0).color(palette::text()),
                                )
                                .fill(palette::tile())
                                .stroke(Stroke::new(1.0_f32, palette::border()))
                                .corner_radius(CornerRadius::same(6))
                                .min_size(Vec2::new(28.0, 26.0)),
                            );
                            if response.clicked() {
                                let inserted = if symbol == "TAB" { "\t" } else { symbol };
                                editor.request_insert(inserted);
                                ctx.request_repaint();
                            }
                        }
                    });
                });
        });
}
