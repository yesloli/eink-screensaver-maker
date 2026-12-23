//! `esm-gui` — native egui/eframe GUI for 墨水屏阅读器屏保制作.
//!
//! - N01: empty window skeleton (framework wiring).
//! - N02: Liquid-Glass design system ported from `MangaResizeRust`
//!   ([`theme`], [`fonts`], [`widgets`]) plus the `--gallery` showcase
//!   ([`gallery`]). The full app shell starts in N11.
//! - N09: headless `--selftest` covering render/encode/catalog/icon
//!   ([`selftest`]).
//! - N10: QA headless batch renderer for quality comparison ([`qa`]).
//! - N11: application shell + state model ([`model`] + [`app`]).

pub mod app;
pub mod fonts;
pub mod gallery;
pub mod model;
pub mod qa;
pub mod selftest;
pub mod theme;
pub mod widgets;

pub use app::EsmApp;
pub use fonts::FontInstall;
pub use gallery::GalleryApp;
pub use theme::{ThemeMode, Tokens};

/// Headless context wired the same way as the real app (fonts + theme).
pub fn new_headless_context(
    mode: ThemeMode,
    add_system_provider: bool,
) -> (eframe::egui::Context, FontInstall) {
    let ctx = eframe::egui::Context::default();
    let report = fonts::install(&ctx, add_system_provider);
    theme::apply_theme(&ctx, mode);
    (ctx, report)
}

/// Minimal `RawInput` for a headless frame of the given logical size.
pub fn headless_input(width: f32, height: f32) -> eframe::egui::RawInput {
    eframe::egui::RawInput {
        screen_rect: Some(eframe::egui::Rect::from_min_size(
            eframe::egui::Pos2::ZERO,
            eframe::egui::vec2(width, height),
        )),
        ..Default::default()
    }
}
