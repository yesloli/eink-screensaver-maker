// Release builds are packaged as a windowed application (no console window);
// debug builds keep the console for `cargo run` and diagnostics.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! `esm-gui` binary: native window entry (N01 skeleton), `--gallery` design
//! showcase (N02), `--selftest [报告文件]` / `--version` (N09).

use std::io::Write;
use std::process::ExitCode;

use esm_gui::{EsmApp, GalleryApp};

const WINDOW_W: f32 = 1280.0;
const WINDOW_H: f32 = 860.0;
const MIN_W: f32 = 1040.0;
const MIN_H: f32 = 720.0;
/// `--selftest` 未给路径时的默认报告文件（旧版同名 `selftest.txt`）。
const DEFAULT_SELFTEST_REPORT: &str = "selftest.txt";

const HELP: &str = "\
墨水屏阅读器屏保制作 · esm-gui（原生界面）

USAGE:
    esm-gui [图片或文件夹…]        打开主窗口；带路径则启动后直接载入
    esm-gui --gallery              打开 N02 设计画廊（主题 / 字体 / 控件陈列）
    esm-gui --selftest [报告文件]  无窗口自检（渲染链 / 编码回读 / 机型库 / 图标资源），
                                   报告默认写 selftest.txt，退出码 0 通过 / 1 失败
    esm-gui --render-cases <spec.json>
                                   无窗口批量渲染（QA，供 tools/quality_compare.py）
    esm-gui --version              打印名称与版本
    esm-gui -h | --help            打印本帮助
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => run_app(Vec::new()),
        Some("--version") if args.len() == 1 => {
            write_stdout(&format!(
                "esm-gui {}（{}）",
                esm_core::APP_VERSION,
                esm_core::APP_NAME
            ));
            ExitCode::SUCCESS
        }
        Some("-h" | "--help") if args.len() == 1 => {
            write_stdout(HELP);
            ExitCode::SUCCESS
        }
        Some("--gallery") if args.len() == 1 => run_gallery(),
        Some("--selftest") => {
            // Old Python CLI: optional next arg is the report path unless it
            // starts with '-'; anything else falls back to selftest.txt.
            let out = args
                .get(1)
                .filter(|a| !a.starts_with('-'))
                .cloned()
                .unwrap_or_else(|| DEFAULT_SELFTEST_REPORT.to_owned());
            run_selftest(&out)
        }
        Some("--render-cases") if args.len() == 2 => esm_gui::qa::run_render_cases(&args[1]),
        Some("-h" | "--help") => {
            write_stdout(HELP);
            ExitCode::SUCCESS
        }
        Some(other) if !other.starts_with('-') => {
            // Positional paths: `esm-gui a.png b.jpg folder` (also drag onto exe).
            let paths: Vec<std::path::PathBuf> = args
                .iter()
                .filter(|a| !a.starts_with('-'))
                .map(std::path::PathBuf::from)
                .collect();
            run_app(paths)
        }
        Some(other) => {
            let _ = other;
            eprintln!("未知参数：{other}");
            eprint!("{HELP}");
            ExitCode::from(2)
        }
    }
}

/// Write to stdout ignoring errors (release builds have no console window).
fn write_stdout(text: &str) {
    let mut out = std::io::stdout();
    let _ = out.write_all(text.as_bytes());
    if !text.ends_with('\n') {
        let _ = out.write_all(b"\n");
    }
    let _ = out.flush();
}

fn run_selftest(report_path: &str) -> ExitCode {
    let outcome = esm_gui::selftest::run();
    // Report file first (UTF-8, trailing newline), then echo to stdout.
    if let Err(err) = std::fs::write(report_path, format!("{}\n", outcome.text).as_bytes()) {
        eprintln!("报告写入失败（{report_path}）：{err}");
    }
    write_stdout(&outcome.text);
    if outcome.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

fn base_viewport(title: &str) -> eframe::egui::ViewportBuilder {
    eframe::egui::ViewportBuilder::default()
        .with_title(title)
        .with_inner_size([WINDOW_W, WINDOW_H])
        .with_min_inner_size([MIN_W, MIN_H])
        .with_app_id("esm-gui")
}

fn run_app(paths: Vec<std::path::PathBuf>) -> ExitCode {
    // Restore the saved window geometry before opening the viewport (N16).
    let cfg_path = esm_core::config_store::config_path();
    let (_path, cfg) =
        EsmApp::load_startup(&cfg_path, &esm_core::config_store::legacy_candidates());
    let (w, h) = EsmApp::startup_geometry(&cfg);
    let options = eframe::NativeOptions {
        viewport: base_viewport(esm_core::APP_NAME).with_inner_size([w, h]),
        ..Default::default()
    };
    finish(eframe::run_native(
        "esm-gui",
        options,
        Box::new(move |cc| {
            let mut app = EsmApp::new(cc);
            if !paths.is_empty() {
                app.open_startup_paths(&paths);
            }
            Ok(Box::new(app))
        }),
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
