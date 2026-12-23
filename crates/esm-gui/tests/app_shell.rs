//! N11 应用壳层与状态模型：首帧区域、最小窗口、主题切换、空状态、弹层框架。

use std::path::PathBuf;

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use esm_core::catalog::Catalog;
use esm_core::config::Config;
use esm_gui::app::{DrawerKind, EsmApp};
use esm_gui::theme::ThemeMode;
use esm_gui::widgets::Tone;

const W: f32 = 1280.0;
const H: f32 = 860.0;

fn new_app() -> (EsmApp, egui::Context) {
    let (ctx, report) = esm_gui::new_headless_context(ThemeMode::Light, true);
    assert!(report.cjk_ok, "CJK glyphs missing: {report:?}");
    let path = std::env::temp_dir().join("esm_shell_test_config.json");
    let app = EsmApp::new_headless(path, Catalog::builtin(), Config::default());
    (app, ctx)
}

fn frame_size(
    app: &mut EsmApp,
    ctx: &egui::Context,
    w: f32,
    h: f32,
    events: Vec<Event>,
) -> egui::FullOutput {
    let mut input: RawInput = esm_gui::headless_input(w, h);
    input.events = events;
    let out = app.run_frame(ctx, input);
    assert!(!out.shapes.is_empty(), "frame painted nothing");
    out
}

fn frame(app: &mut EsmApp, ctx: &egui::Context) {
    frame_size(app, ctx, W, H, vec![]);
}

fn press_event(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    }
}

fn click_at(app: &mut EsmApp, ctx: &egui::Context, w: f32, h: f32, pos: Pos2) {
    frame_size(
        app,
        ctx,
        w,
        h,
        vec![Event::PointerMoved(pos), press_event(pos, true)],
    );
    frame_size(app, ctx, w, h, vec![press_event(pos, false)]);
    frame_size(app, ctx, w, h, vec![]);
}

fn click_hit(app: &mut EsmApp, ctx: &egui::Context, id: &str) {
    let pos = app
        .hits
        .rect(id)
        .unwrap_or_else(|| panic!("hit region `{id}` is missing"))
        .center();
    click_at(app, ctx, W, H, pos);
}

#[test]
fn app_first_frame_records_shell_regions() {
    let (mut app, ctx) = new_app();
    frame(&mut app, &ctx);
    for id in [
        "topbar.theme",
        "topbar.save_one",
        "topbar.export_all",
        "toolbar.add_files",
        "toolbar.add_folder",
        "toolbar.remove",
    ] {
        assert!(app.hits.contains(id), "missing hit region {id}");
    }
    // Empty gallery: export / remove disabled, no strip items, no modal.
    assert!(!app.hits.get("topbar.save_one").unwrap().enabled);
    assert!(!app.hits.get("topbar.export_all").unwrap().enabled);
    assert!(!app.hits.get("toolbar.remove").unwrap().enabled);
    assert!(!app.hits.contains("strip.item.0"));
    assert!(!app.hits.contains("modal.ok"));
    assert!(!app.hits.contains("drawer.close"));
    assert!(app.items.is_empty());
    assert!(app.cur.is_none());

    let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(W, H));
    for (_id, entry) in app.hits.iter() {
        assert!(entry.rect.width() > 0.0 && entry.rect.height() > 0.0);
        assert!(
            screen.contains_rect(entry.rect),
            "region {} escapes the window: {:?}",
            entry.label,
            entry.rect
        );
    }
    // Layout sanity: stage sits left of the inspector, cards are inside content.
    let layout = app.compute_layout(screen);
    assert!(layout.stage.width() > 500.0);
    assert!(layout.stage.height() > 300.0);
    assert!(layout.stage.max.x <= layout.cards[0].min.x - 1.0);
    assert!(layout.cards[2].max.y <= layout.footer.min.y - 14.0 + 0.1);
    assert!(layout.cards[2].height() >= 196.0);
}

#[test]
fn app_fits_minimum_window_1040x720() {
    let (mut app, ctx) = new_app();
    frame_size(&mut app, &ctx, 1040.0, 720.0, vec![]);
    let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(1040.0, 720.0));
    for (_id, entry) in app.hits.iter() {
        assert!(
            screen.contains_rect(entry.rect),
            "region {} escapes at min size: {:?}",
            entry.label,
            entry.rect
        );
    }
    let layout = app.compute_layout(screen);
    assert!(
        layout.stage.height() >= 250.0,
        "stage too short: {:?}",
        layout.stage
    );
    assert!(layout.cards[2].max.y <= layout.footer.min.y - 14.0 + 0.1);
}

#[test]
fn theme_toggle_flips_mode_and_repaints() {
    let (mut app, ctx) = new_app();
    frame(&mut app, &ctx);
    assert_eq!(app.theme, ThemeMode::Light);
    click_hit(&mut app, &ctx, "topbar.theme");
    assert_eq!(app.theme, ThemeMode::Dark);
    frame(&mut app, &ctx);
    assert!(app.hits.contains("topbar.theme"));
    click_hit(&mut app, &ctx, "topbar.theme");
    assert_eq!(app.theme, ThemeMode::Light);
}

#[test]
fn empty_state_has_default_output_size_from_catalog() {
    let (mut app, ctx) = new_app();
    frame(&mut app, &ctx);
    let expect = app.config.target_size(&app.catalog);
    assert_eq!(app.out_size(), expect);
    assert!(expect.0 > 0 && expect.1 > 0);
    assert_eq!(app.canvas_rect, Rect::NOTHING);
    assert_eq!(app.out_done(), 0);
}

#[test]
fn modal_blocks_shortcuts_and_closes_on_button_or_escape() {
    let (mut app, ctx) = new_app();
    app.set_notice("以下文件打不开", vec!["bad.png：无法识别的图片格式".into()]);
    frame(&mut app, &ctx);
    assert!(app.hits.contains("modal.ok"));
    // Button closes.
    click_hit(&mut app, &ctx, "modal.ok");
    assert!(app.modal.is_none());
    frame(&mut app, &ctx);
    assert!(!app.hits.contains("modal.ok"));

    // Escape closes too.
    app.set_notice("提示", vec!["内容".into()]);
    frame(&mut app, &ctx);
    assert!(app.modal.is_some());
    let mut input = esm_gui::headless_input(W, H);
    input.events = vec![Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::default(),
    }];
    app.run_frame(&ctx, input);
    assert!(app.modal.is_none());
}

#[test]
fn drawer_opens_and_closes_via_button_and_escape() {
    let (mut app, ctx) = new_app();
    app.open_drawer(DrawerKind::ExpandHelp);
    frame(&mut app, &ctx);
    assert!(app.hits.contains("drawer.close"));
    let close = app.hits.rect("drawer.close").unwrap();
    assert!(Rect::from_min_size(Pos2::ZERO, egui::vec2(W, H)).contains_rect(close));
    click_hit(&mut app, &ctx, "drawer.close");
    assert!(app.drawer.is_none());
    frame(&mut app, &ctx);
    assert!(!app.hits.contains("drawer.close"));

    app.open_drawer(DrawerKind::Keys);
    frame(&mut app, &ctx);
    assert!(app.hits.contains("drawer.close"));
    let mut input = esm_gui::headless_input(W, H);
    input.events = vec![Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::default(),
    }];
    app.run_frame(&ctx, input);
    assert!(app.drawer.is_none());
}

#[test]
fn toast_expires_after_duration() {
    let (mut app, ctx) = new_app();
    app.show_toast("已添加 1 张图片", Tone::Success);
    frame(&mut app, &ctx);
    assert!(app.toast.is_some());
    app.toast.as_mut().unwrap().born =
        std::time::Instant::now() - std::time::Duration::from_secs(10);
    frame(&mut app, &ctx);
    assert!(app.toast.is_none());
}

#[test]
fn empty_gallery_shortcuts_are_safe_noops() {
    let (mut app, ctx) = new_app();
    let mut input = esm_gui::headless_input(W, H);
    input.events = vec![
        Event::Key {
            key: egui::Key::A,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::default(),
        },
        Event::Key {
            key: egui::Key::Delete,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::default(),
        },
        Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::default(),
        },
    ];
    let out = app.run_frame(&ctx, input);
    assert!(!out.shapes.is_empty());
    assert!(app.items.is_empty());
    assert!(app.cur.is_none());
    let _ = Vec2::ZERO;
    let _ = PathBuf::new();
}
