// Release builds are packaged as a windowed application (no console window);
// debug builds keep the console for `cargo run` and diagnostics.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! `esm-gui` binary: native window entry (N01 skeleton) and the `--gallery`
//! design showcase (N02).

use std::process::ExitCode;

use esm_gui::{EsmApp, GalleryApp};

const WINDOW_W: f32 = 1280.0;
const WINDOW_H: f32 = 860.0;
const MIN_W: f32 = 1040.0;
const MIN_H: f32 = 720.0;

const HELP: &str = "\
墨水屏阅读器屏保制作 · esm-gui（原生界面）

USAGE:
    esm-gui              打开主窗口（N01 空窗口骨架；界面在 N11 起补齐）
    esm-gui --gallery    打开 N02 设计画廊（主题 / 字体 / 控件陈列）
    esm-gui --version    打印版本
    esm-gui -h | --help  打印本帮助
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") => {
            println!("esm-gui {}", esm_core::APP_VERSION);
            ExitCode::SUCCESS
        }
        Some("-h" | "--help") => {
            print!("{HELP}");
            ExitCode::SUCCESS
        }
        Some("--gallery") if args.len() == 1 => run_gallery(),
        Some(other) => {
            eprintln!("未知参数：{other}");
            eprint!("{HELP}");
            ExitCode::from(2)
        }
        None => run_empty(),
    }
}

fn base_viewport(title: &str) -> eframe::egui::ViewportBuilder {
    eframe::egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size([WINDOW_W, WINDOW_H])
        .with_min_inner_size([MIN_W, MIN_H])
        .with_app_id("esm-gui")
}

fn run_empty() -> ExitCode {
    let options = eframe::NativeOptions {
        viewport: base_viewport(esm_core::APP_NAME),
        ..Default::default()
    };
    finish(eframe::run_native(
        "esm-gui",
        options,
        Box::new(|cc| Ok(Box::new(EsmApp::new(cc)))),
    ))
}

fn run_gallery() -> ExitCode {
    let title = format!("{} · 设计画廊", esm_core::APP_NAME);
    let options = eframe::NativeOptions {
        viewport: base_viewport(&title),
        ..Default::default()
    };
    finish(eframe::run_native(
        "esm-gui-gallery",
        options,
        Box::new(|cc| {
            let mut app = GalleryApp::new();
            esm_gui::fonts::install(&cc.egui_ctx, false);
            app.set_theme(&cc.egui_ctx, app.theme);
            Ok(Box::new(GalleryFrame(app)))
        }),
    ))
}

/// eframe adapter around [`GalleryApp`].
struct GalleryFrame(GalleryApp);

impl eframe::App for GalleryFrame {
    fn ui(&mut self, ui: &mut eframe::egui::Ui, _frame: &mut eframe::Frame) {
        self.0.show(ui);
    }
}

fn finish(result: Result<(), eframe::Error>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("无法启动界面：{err}");
            ExitCode::from(1)
        }
    }
}
