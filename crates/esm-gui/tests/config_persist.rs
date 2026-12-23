//! N16 配置持久化整合：全字段往返、窗口 geometry 保存/恢复与防抖、输出目录默认、
//! 首次运行旧版配置迁移闭环。

use std::path::{Path, PathBuf};

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput};
use esm_core::catalog::Catalog;
use esm_core::config::{self, Config, ORIENT_LANDSCAPE};
use esm_core::config_store;
use esm_gui::app::EsmApp;
use esm_gui::theme::ThemeMode;

const W: f32 = 1280.0;
const H: f32 = 860.0;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/images")
}

fn temp_path(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("esm_cfg_{}_{}", name, std::process::id()));
    let _ = std::fs::remove_file(&p);
    p
}

fn new_ctx() -> egui::Context {
    let (ctx, report) = esm_gui::new_headless_context(ThemeMode::Light, true);
    assert!(report.cjk_ok, "CJK glyphs missing: {report:?}");
    ctx
}

fn frame_at(app: &mut EsmApp, ctx: &egui::Context, w: f32, h: f32, events: Vec<Event>) {
    let mut input: RawInput = esm_gui::headless_input(w, h);
    input.events = events;
    let out = app.run_frame(ctx, input);
    assert!(!out.shapes.is_empty(), "frame painted nothing");
}

fn frame(app: &mut EsmApp, ctx: &egui::Context) {
    frame_at(app, ctx, W, H, vec![]);
}

fn click_hit(app: &mut EsmApp, ctx: &egui::Context, id: &str) {
    let pos = app
        .hits
        .rect(id)
        .unwrap_or_else(|| panic!("no hit {id}"))
        .center();
    let ev = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    };
    frame_at(app, ctx, W, H, vec![Event::PointerMoved(pos), ev(true)]);
    frame_at(app, ctx, W, H, vec![ev(false)]);
    frame(app, ctx);
    let _ = Pos2::ZERO;
}

#[test]
fn startup_geometry_defaults_and_clamps() {
    let mut cfg = Config::default();
    assert_eq!(EsmApp::startup_geometry(&cfg), (1280.0, 860.0));
    cfg.geometry = "1100x760".to_owned();
    assert_eq!(EsmApp::startup_geometry(&cfg), (1100.0, 760.0));
    cfg.geometry = "500x300".to_owned();
    assert_eq!(EsmApp::startup_geometry(&cfg), (1040.0, 720.0));
    cfg.geometry = "garbage".to_owned();
    assert_eq!(EsmApp::startup_geometry(&cfg), (1280.0, 860.0));
}

#[test]
fn legacy_config_migrates_on_first_run_and_loads_into_app() {
    let current = temp_path("legacy_current");
    let legacy = temp_path("legacy_old");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/config/legacy-screen-maker.json");
    std::fs::copy(&fixture, &legacy).unwrap();
    let (path, cfg) = EsmApp::load_startup(&current, std::slice::from_ref(&legacy));
    assert_eq!(path, current);
    assert!(
        current.is_file(),
        "migrated config must be written to the current path"
    );
    let text = std::fs::read_to_string(&current).unwrap();
    assert!(text.contains("\"brand\""), "written in new schema");
    assert!(!text.contains("\"filter\""), "old-only key dropped");
    assert_eq!(cfg.brand, "掌阅 iReader");
    assert_eq!(cfg.model, "Ocean 3 Plus / Ocean 4 Plus 典藏版");
    assert_eq!(cfg.geometry, "1320x890");
    assert!(!cfg.out_dir.is_empty());

    // A fresh app built from the migrated config renders its first frame.
    let mut app = EsmApp::new_headless(current.clone(), Catalog::builtin(), cfg.clone());
    let ctx = new_ctx();
    frame(&mut app, &ctx);
    // The headless frame is 1280x860, so geometry capture updates only that field.
    assert_eq!(app.config.geometry, "1280x860");
    let mut cfg_after = cfg.clone();
    cfg_after.geometry = "1280x860".to_owned();
    assert_eq!(app.config, cfg_after);
    assert_eq!(app.out_size(), cfg.target_size(&Catalog::builtin()));
    let _ = std::fs::remove_file(&current);
    let _ = std::fs::remove_file(&legacy);
}

#[test]
fn full_field_roundtrip_geometry_persist_and_reopen() {
    let cfg_path = temp_path("roundtrip");
    let out_dir = std::env::temp_dir().join(format!("esm_cfg_out_{}", std::process::id()));
    std::fs::create_dir_all(&out_dir).unwrap();
    let ctx = new_ctx();
    let mut app = EsmApp::new_headless(cfg_path.clone(), Catalog::builtin(), Config::default());
    app.add_paths(&[fixtures().join("card.png")]);
    frame(&mut app, &ctx);
    assert_eq!(app.config.geometry, "1280x860");

    // Change every field through the UI methods / controls.
    assert!(app.apply_custom_size_text("1000x1200"));
    click_hit(&mut app, &ctx, "out.gray");
    click_hit(&mut app, &ctx, "out.tone");
    click_hit(&mut app, &ctx, "fmt.jpg");
    let rect = app.hits.rect("out.expand_slider").unwrap();
    let pos = Pos2::new(rect.min.x + rect.width() * 0.7, rect.center().y);
    let ev = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    };
    frame_at(
        &mut app,
        &ctx,
        W,
        H,
        vec![Event::PointerMoved(pos), ev(true)],
    );
    frame_at(&mut app, &ctx, W, H, vec![ev(false)]);
    frame(&mut app, &ctx);
    let pick_dir = out_dir.clone();
    app.set_pick_folder(move || Some(pick_dir.clone()));
    click_hit(&mut app, &ctx, "out.pick_dir");
    assert!(!app.config.gray && !app.config.tone);
    assert_eq!(app.config.fmt, "jpg");
    assert!(app.config.expand > 50);
    assert_eq!(app.config.out_dir, out_dir.to_string_lossy());

    // Resize the window: geometry is captured, then flushed after debounce.
    frame_at(&mut app, &ctx, 1100.0, 760.0, vec![]);
    assert_eq!(app.config.geometry, "1100x760");
    assert!(app.geom_dirty_since.is_some());
    std::thread::sleep(std::time::Duration::from_millis(420));
    frame_at(&mut app, &ctx, 1100.0, 760.0, vec![]);
    assert!(
        app.geom_dirty_since.is_none(),
        "debounced geometry write flushed"
    );
    app.flush_pending_config();

    let saved = config_store::load_config(&cfg_path);
    assert_eq!(saved, app.config, "file matches live config on all fields");
    // Reopen: everything restored, including custom size + geometry.
    let reopened = EsmApp::new_headless(cfg_path.clone(), Catalog::builtin(), saved.clone());
    assert_eq!(reopened.config, saved);
    assert_eq!(reopened.out_size(), (1000, 1200));
    assert_eq!(EsmApp::startup_geometry(&saved), (1100.0, 760.0));

    // Orientation + device round-trip too (custom cleared first).
    let mut app2 = EsmApp::new_headless(cfg_path.clone(), Catalog::builtin(), saved);
    app2.config.custom = None;
    app2.set_orient(ORIENT_LANDSCAPE);
    app2.select_device("掌阅 iReader", "Ocean 3 Plus");
    let saved2 = config_store::load_config(&cfg_path);
    assert_eq!(saved2.orient, ORIENT_LANDSCAPE);
    assert_eq!(saved2.brand, "掌阅 iReader");
    assert_eq!(saved2.model, "Ocean 3 Plus / Ocean 4 Plus 典藏版");
    assert_eq!(saved2.custom, None);
    let _ = std::fs::remove_file(&cfg_path);
    let _ = std::fs::remove_dir_all(&out_dir);
    let _ = config::DEFAULT_GEOMETRY;
}

#[test]
fn default_save_dir_prefers_out_dir_then_source_parent() {
    let (mut app, ctx) = (
        EsmApp::new_headless(temp_path("savedir"), Catalog::builtin(), Config::default()),
        new_ctx(),
    );
    app.add_paths(&[fixtures().join("card.png")]);
    frame(&mut app, &ctx);
    let src_parent = fixtures();
    assert_eq!(app.default_save_dir(), src_parent);
    let out_dir = std::env::temp_dir().join(format!("esm_cfg_savedir_{}", std::process::id()));
    std::fs::create_dir_all(&out_dir).unwrap();
    app.config.out_dir = out_dir.to_string_lossy().into_owned();
    assert_eq!(app.default_save_dir(), out_dir);
    // Non-existent out_dir falls back to the source folder.
    app.config.out_dir = out_dir
        .join("does-not-exist")
        .to_string_lossy()
        .into_owned();
    assert_eq!(app.default_save_dir(), src_parent);
    let _ = std::fs::remove_dir_all(&out_dir);
}
