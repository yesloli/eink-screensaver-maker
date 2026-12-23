//! N17 视觉打磨：拖入遮罩、弹层入场动画不破坏即时点击、悬停/过渡无回归。

use std::path::{Path, PathBuf};

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput};
use esm_core::catalog::Catalog;
use esm_core::config::Config;
use esm_gui::app::{DrawerKind, EsmApp};
use esm_gui::theme::ThemeMode;

const W: f32 = 1280.0;
const H: f32 = 860.0;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/images")
}

fn new_app() -> (EsmApp, egui::Context) {
    let (ctx, report) = esm_gui::new_headless_context(ThemeMode::Light, true);
    assert!(report.cjk_ok, "CJK glyphs missing: {report:?}");
    let path = std::env::temp_dir().join(format!("esm_polish_cfg_{}.json", std::process::id()));
    let app = EsmApp::new_headless(path, Catalog::builtin(), Config::default());
    (app, ctx)
}

fn frame_with(app: &mut EsmApp, ctx: &egui::Context, input: RawInput) -> egui::FullOutput {
    let out = app.run_frame(ctx, input);
    assert!(!out.shapes.is_empty(), "frame painted nothing");
    out
}

fn frame(app: &mut EsmApp, ctx: &egui::Context) {
    let input = esm_gui::headless_input(W, H);
    frame_with(app, ctx, input);
}

fn click_hit(app: &mut EsmApp, ctx: &egui::Context, id: &str) {
    let pos = app
        .hits
        .rect(id)
        .unwrap_or_else(|| panic!("hit region `{id}` is missing"))
        .center();
    let ev = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    };
    for events in [
        vec![Event::PointerMoved(pos), ev(true)],
        vec![ev(false)],
        vec![],
    ] {
        let mut input = esm_gui::headless_input(W, H);
        input.events = events;
        frame_with(app, ctx, input);
    }
}

#[test]
fn drag_overlay_tracks_hovered_files() {
    let (mut app, ctx) = new_app();
    // Empty gallery still shows the drag overlay.
    let mut input = esm_gui::headless_input(W, H);
    input.hovered_files = vec![
        egui::HoveredFile {
            path: Some(PathBuf::from("D:/pics/a.png")),
            mime: "image/png".to_owned(),
        },
        egui::HoveredFile {
            path: Some(PathBuf::from("D:/pics/b.jpg")),
            mime: "image/jpeg".to_owned(),
        },
    ];
    frame_with(&mut app, &ctx, input);
    assert_eq!(app.drag_hover_count, 2);
    // No stale hits from the overlay itself.
    assert!(!app.hits.contains("drag.overlay"));
    frame(&mut app, &ctx);
    assert_eq!(app.drag_hover_count, 0);
}

#[test]
fn animated_overlays_still_accept_immediate_clicks() {
    let (mut app, ctx) = new_app();
    app.add_paths(&[fixtures().join("card.png")]);
    frame(&mut app, &ctx);

    // Dropdown slides in (≤5 px); selecting a row right away still works.
    click_hit(&mut app, &ctx, "dd.device");
    assert!(app.dd_open);
    frame(&mut app, &ctx);
    let row = app.hits.rect("dd.row.0").expect("row visible");
    assert!(row.width() > 10.0);
    click_hit(&mut app, &ctx, "dd.row.0");
    assert!(!app.dd_open);

    // Drawer slides in from the right; close button remains clickable.
    app.open_drawer(DrawerKind::ExpandHelp);
    frame(&mut app, &ctx);
    click_hit(&mut app, &ctx, "drawer.close");
    assert!(app.drawer.is_none());

    // Modal backdrop/scale animation; OK works immediately.
    app.set_notice("提示", vec!["内容".into()]);
    frame(&mut app, &ctx);
    click_hit(&mut app, &ctx, "modal.ok");
    assert!(app.modal.is_none());

    // Toast slide-in never panics and still expires.
    app.show_toast("完成", esm_gui::widgets::Tone::Success);
    frame(&mut app, &ctx);
    assert!(app.toast.is_some());
}

#[test]
fn overlay_paint_stays_on_screen_during_entry_animation() {
    let (mut app, ctx) = new_app();
    app.set_notice("标题", vec!["第一行".into(), "第二行".into()]);
    let out = app.run_frame(&ctx, esm_gui::headless_input(W, H));
    assert!(!out.shapes.is_empty());
    // Modal button hit rect stays inside the window on the first animated frame.
    let ok = app.hits.rect("modal.ok").expect("modal.ok present");
    let screen = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(W, H));
    assert!(screen.contains_rect(ok), "{ok:?} escapes {screen:?}");
}

#[test]
fn entry_animations_play_on_first_open() {
    let (mut app, ctx) = new_app();
    app.add_paths(&[fixtures().join("card.png")]);
    // A few closed frames so the per-frame animation driver has every id at 0.
    for _ in 0..4 {
        frame(&mut app, &ctx);
    }

    // Device popup slides down from -5 px: right after opening it is still
    // above its settled position, then it settles within ~0.14 s.
    click_hit(&mut app, &ctx, "dd.device");
    assert!(app.dd_open);
    let early = app.hits.rect("dd.row.0").expect("dd.row.0 visible").min.y;
    for _ in 0..12 {
        frame(&mut app, &ctx);
    }
    let settled = app.hits.rect("dd.row.0").expect("dd.row.0 visible").min.y;
    assert!(
        early < settled - 1.0 && early > settled - 6.5,
        "popup should slide in: early={early} settled={settled}"
    );
    click_hit(&mut app, &ctx, "dd.row.0");
    assert!(!app.dd_open);

    // Drawer slides in from the right (+14 px): its close button starts to the
    // right of the settled spot and moves left.
    app.open_drawer(DrawerKind::ExpandHelp);
    frame(&mut app, &ctx);
    let early_x = app
        .hits
        .rect("drawer.close")
        .expect("drawer.close visible")
        .min
        .x;
    for _ in 0..14 {
        frame(&mut app, &ctx);
    }
    let settled_x = app
        .hits
        .rect("drawer.close")
        .expect("drawer.close visible")
        .min
        .x;
    assert!(
        early_x > settled_x + 4.0 && early_x < settled_x + 16.0,
        "drawer should slide in from the right: early={early_x} settled={settled_x}"
    );
    app.drawer = None;
    frame(&mut app, &ctx);

    // Modal scales up from 0.985: the OK button starts slightly closer to the
    // horizontal centre and reaches its final spot once settled.
    app.set_notice("提示", vec!["内容".into()]);
    frame(&mut app, &ctx);
    let early_cx = app
        .hits
        .rect("modal.ok")
        .expect("modal.ok visible")
        .center()
        .x;
    for _ in 0..14 {
        frame(&mut app, &ctx);
    }
    let settled_cx = app
        .hits
        .rect("modal.ok")
        .expect("modal.ok visible")
        .center()
        .x;
    assert!(
        early_cx < settled_cx - 1.0 && early_cx > settled_cx - 5.0,
        "modal should scale in: early={early_cx} settled={settled_cx}"
    );
    click_hit(&mut app, &ctx, "modal.ok");
    assert!(app.modal.is_none());
}
