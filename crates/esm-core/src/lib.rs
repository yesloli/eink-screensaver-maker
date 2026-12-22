//! `esm-core` — pure-logic core for 墨水屏阅读器屏保制作 (Rust rewrite v2).
//!
//! N01 only defines the crate skeleton and identity constants; format,
//! catalog, config, rendering, encoding and export modules land in N03–N09.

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
