// NodCode library target shared by the desktop binary and the Android cdylib.
//
// Every application module lives behind the pure `modules` registry, while the
// mobile-only host adapters live in the repository-level `android_platform/`
// directory. Desktop builds link the same modules through the native binary in
// `src/main.rs`, so no editor or harness code is duplicated per platform.
pub mod modules;

#[path = "../android_platform/mod.rs"]
pub mod android_platform;
