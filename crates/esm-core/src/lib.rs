//! `esm-core` — pure-logic core for 墨水屏阅读器屏保制作 (Rust rewrite v2).
//!
//! - N01: skeleton + identity constants.
//! - N03: device catalogue ([`catalog`] + generated [`catalog_data`]).
//! - N04: configuration model and persistence ([`config`] + [`config_store`]).
//! - N05: decode + EXIF orientation + alpha-on-white ([`decode`]).
//! - N06: cover crop / Lanczos3 / gray / level points / LUT / preview base
//!   ([`render`]).
//! - N07: PNG/JPEG encoding, naming, batch dedupe and atomic writes ([`encode`]).
//! - N08: fixed 2-thread batch export scheduling ([`export`]).
//!
//! Selftest wiring lands in N09.

pub mod catalog;
pub mod catalog_data;
pub mod config;
pub mod config_store;
pub mod decode;
pub mod encode;
pub mod export;
pub mod render;

/// Display name shared by the window title, selftest and CLI output.
pub const APP_NAME: &str = "墨水屏阅读器屏保制作";

/// Product version (`Cargo.toml` workspace version).
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_identity_is_set() {
        assert_eq!(APP_NAME, "墨水屏阅读器屏保制作");
        assert_eq!(APP_VERSION, "2.0.0");
    }
}
