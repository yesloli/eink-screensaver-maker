// Release builds are packaged as a windowed application (no console window);
// debug builds keep the console for `cargo run` and diagnostics.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! `esm-gui` binary: native window entry (N01 skeleton).

use std::process::ExitCode;

use esm_gui::EsmApp;

fn main() -> ExitCode {
    let viewport = eframe::egui::ViewportBuilder::default()
        .with_title(esm_core::APP_NAME)
        .with_inner_size([1280.0, 860.0])
        .with_min_inner_size([1040.0, 720.0])
        .with_app_id("esm-gui");
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let result = eframe::run_native(
        "esm-gui",
        options,
        Box::new(|cc| Ok(Box::new(EsmApp::new(cc)))),
    );
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("无法启动界面：{err}");
            ExitCode::from(1)
        }
    }
}
