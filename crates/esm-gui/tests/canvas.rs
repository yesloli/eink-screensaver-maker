//! N13 预览画布与构图：比例画布、预览纹理缓存、拖拽平移、滚轮指针缩放、方向键、
//! 缩放滑块、铺满/重置/套用全部、尺寸切换保构图。

use std::path::{Path, PathBuf};

use eframe::egui::{
    self, Event, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Pos2, RawInput, Rect,
    TouchPhase, Vec2,
};
use esm_core::catalog::Catalog;
use esm_core::config::Config;
use esm_core::render::cover_scale;
use esm_gui::app::EsmApp;
use esm_gui::theme::ThemeMode;

const W: f32 = 1280.0;
const H: f32 = 860.0;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/images")
}

fn new_app() -> (EsmApp, egui::Context) {
    let (ctx, report) = esm_gui::new_headless_context(ThemeMode::Light, true);
    assert!(report.cjk_ok, "CJK glyphs missing: {report:?}");
    let path = std::env::temp_dir().join("esm_canvas_test_config.json");
    let app = EsmApp::new_headless(path, Catalog::builtin(), Config::default());
    (app, ctx)
}

fn frame_size(app: &mut EsmApp, ctx: &egui::Context, events: Vec<Event>) -> egui::FullOutput {
    let mut input: RawInput = esm_gui::headless_input(W, H);
    input.events = events;
    let out = app.run_frame(ctx, input);
    assert!(!out.shapes.is_empty(), "frame painted nothing");
    out
}

fn frame(app: &mut EsmApp, ctx: &egui::Context) {
    frame_size(app, ctx, vec![]);
}

fn press_event(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    }
}

fn key_event(key: egui::Key, shift: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers {
            shift,
            ..Default::default()
        },
    }
}

fn wheel_event(dy: f32) -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: Vec2::new(0.0, dy),
        phase: TouchPhase::Move,
        source: MouseWheelSource::Unknown,
        modifiers: Modifiers::default(),
    }
}

fn click_at(app: &mut EsmApp, ctx: &egui::Context, pos: Pos2) {
    frame_size(
        app,
        ctx,
        vec![Event::PointerMoved(pos), press_event(pos, true)],
    );
    frame_size(app, ctx, vec![press_event(pos, false)]);
    frame(app, ctx);
}

fn click_hit(app: &mut EsmApp, ctx: &egui::Context, id: &str) {
    let pos = app
        .hits
        .rect(id)
        .unwrap_or_else(|| panic!("hit region `{id}` is missing"))
        .center();
    click_at(app, ctx, pos);
}

fn with_two_cards(app: &mut EsmApp) {
    let dir = fixtures();
    let out = app.add_paths(&[dir.join("card.png"), dir.join("card.jpg")]);
    assert_eq!(out.added, 2);
}

fn norm_center(it: &esm_gui::model::GalleryItem, ow: u32, oh: u32) -> (f64, f64) {
    let s = cover_scale(it.iw, it.ih, ow, oh) * it.zoom;
    (
        (ow as f64 / 2.0 - it.tx) / (it.iw as f64 * s),
        (oh as f64 / 2.0 - it.ty) / (it.ih as f64 * s),
    )
}

#[test]
fn canvas_aspect_fits_stage_and_preview_texture_is_capped() {
    let (mut app, ctx) = new_app();
    with_two_cards(&mut app);
    frame(&mut app, &ctx);
    let (ow, oh) = app.out_size();
    let canvas = app.canvas_rect;
    assert!(canvas.width() > 100.0 && canvas.height() > 100.0);
    let stage = app
        .compute_layout(Rect::from_min_size(Pos2::ZERO, egui::vec2(W, H)))
        .stage;
    assert!(
        stage.contains_rect(canvas),
        "canvas {canvas:?} inside {stage:?}"
    );
    let r_canvas = canvas.width() / canvas.height();
    let r_out = ow as f32 / oh as f32;
    assert!((r_canvas - r_out).abs() < 0.01, "{r_canvas} vs {r_out}");
    let p = app.preview.as_ref().expect("preview texture");
    assert!(p.w.max(p.h) <= 1200, "preview too large: {}x{}", p.w, p.h);
    let k = (1200.0 / ow.max(oh) as f64).min(1.0);
    assert_eq!(p.w, (ow as f64 * k).round() as u32);
    assert_eq!(p.h, (oh as f64 * k).round() as u32);
    assert!(app.hits.contains("crop.zoom_slider"));
    assert!(app.hits.contains("crop.fit"));
    assert!(app.hits.contains("crop.reset"));
    assert!(app.hits.get("crop.apply_all").unwrap().enabled);
}

#[test]
fn wheel_zooms_around_pointer_and_repaints_preview() {
    let (mut app, ctx) = new_app();
    with_two_cards(&mut app);
    frame(&mut app, &ctx);
    let key0 = app.preview.as_ref().unwrap().key.clone();
    let canvas = app.canvas_rect;
    let pos = Pos2::new(
        canvas.min.x + canvas.width() * 0.3,
        canvas.min.y + canvas.height() * 0.4,
    );
    let (ow, oh) = app.out_size();
    let ax = (pos.x - canvas.min.x) as f64 * ow as f64 / canvas.width() as f64;
    let ay = (pos.y - canvas.min.y) as f64 * oh as f64 / canvas.height() as f64;
    let (tx0, ty0) = {
        let it = app.cur_item().unwrap();
        (it.tx, it.ty)
    };
    frame_size(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(pos), wheel_event(1.0)],
    );
    let it = app.cur_item().unwrap();
    assert!((it.zoom - 1.1).abs() < 1e-6, "zoom {}", it.zoom);
    let exp_tx = ax - (ax - tx0) * 1.1;
    let exp_ty = ay - (ay - ty0) * 1.1;
    assert!((it.tx - exp_tx).abs() < 1e-3, "tx {} vs {}", it.tx, exp_tx);
    assert!((it.ty - exp_ty).abs() < 1e-3, "ty {} vs {}", it.ty, exp_ty);
    let key1 = app.preview.as_ref().unwrap().key.clone();
    assert_ne!(key0, key1, "preview must refresh after zoom");

    // Wheel outside the canvas (over the inspector) leaves the zoom alone.
    let outside = Pos2::new(W - 200.0, 300.0);
    frame_size(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(outside), wheel_event(1.0)],
    );
    assert!((app.cur_item().unwrap().zoom - 1.1).abs() < 1e-6);

    // Wheel down returns towards 100 %.
    frame_size(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(pos), wheel_event(-1.0)],
    );
    assert!((app.cur_item().unwrap().zoom - 1.0).abs() < 1e-6);
}

#[test]
fn drag_pans_in_output_pixels_and_clamps() {
    let (mut app, ctx) = new_app();
    with_two_cards(&mut app);
    frame(&mut app, &ctx);
    let canvas = app.canvas_rect;
    let (ow, _oh) = app.out_size();
    let center = canvas.center();
    let (tx0, ty0) = {
        let it = app.cur_item().unwrap();
        (it.tx, it.ty)
    };
    // Press in the canvas, then move 40 px right on screen.
    frame_size(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(center), press_event(center, true)],
    );
    let moved = Pos2::new(center.x + 40.0, center.y);
    frame_size(&mut app, &ctx, vec![Event::PointerMoved(moved)]);
    let it = app.cur_item().unwrap();
    let exp_dx = 40.0 * ow as f64 / canvas.width() as f64;
    assert!(
        (it.tx - (tx0 + exp_dx)).abs() < 1.0,
        "tx {} expected {}",
        it.tx,
        tx0 + exp_dx
    );
    assert!((it.ty - ty0).abs() < 1e-6);
    // Drag far to the right: clamps at tx = 0 (cannot reveal blank margin).
    let far = Pos2::new(canvas.max.x + 2000.0, center.y);
    frame_size(&mut app, &ctx, vec![Event::PointerMoved(far)]);
    assert!(app.cur_item().unwrap().tx <= 1e-6);
    // Release, then move: nothing changes.
    frame_size(&mut app, &ctx, vec![press_event(far, false)]);
    let tx_after = app.cur_item().unwrap().tx;
    frame_size(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(Pos2::new(center.x - 100.0, center.y))],
    );
    assert!((app.cur_item().unwrap().tx - tx_after).abs() < 1e-6);
}

#[test]
fn arrow_keys_nudge_one_or_ten_output_pixels() {
    let (mut app, ctx) = new_app();
    with_two_cards(&mut app);
    frame(&mut app, &ctx);
    let tx0 = app.cur_item().unwrap().tx;
    frame_size(&mut app, &ctx, vec![key_event(egui::Key::ArrowLeft, false)]);
    assert!((app.cur_item().unwrap().tx - (tx0 - 1.0)).abs() < 1e-6);
    frame_size(&mut app, &ctx, vec![key_event(egui::Key::ArrowRight, true)]);
    assert!((app.cur_item().unwrap().tx - (tx0 + 9.0)).abs() < 1e-6);
}

#[test]
fn zoom_slider_maps_to_zoom_around_output_center() {
    let (mut app, ctx) = new_app();
    with_two_cards(&mut app);
    frame(&mut app, &ctx);
    let rect = app.hits.rect("crop.zoom_slider").unwrap();
    let (ow, oh) = app.out_size();
    let tx0 = app.cur_item().unwrap().tx;
    click_at(
        &mut app,
        &ctx,
        Pos2::new(rect.min.x + rect.width() * 0.25, rect.center().y),
    );
    let it = app.cur_item().unwrap();
    assert!(it.zoom > 1.6 && it.zoom < 2.4, "zoom {}", it.zoom);
    let exp = ow as f64 / 2.0 - (ow as f64 / 2.0 - tx0) * it.zoom;
    assert!((it.tx - exp).abs() < 1e-3, "tx {} expected {exp}", it.tx);
    // Slider thumb reflects the item zoom on the next frame.
    frame(&mut app, &ctx);
    assert!(app.preview.is_some());
    let _ = oh;
}

#[test]
fn fit_reset_and_apply_all_copy_composition() {
    let (mut app, ctx) = new_app();
    with_two_cards(&mut app);
    frame(&mut app, &ctx);
    let (ow, oh) = app.out_size();
    let rect = app.hits.rect("crop.zoom_slider").unwrap();
    click_at(
        &mut app,
        &ctx,
        Pos2::new(rect.min.x + rect.width() * 0.3, rect.center().y),
    );
    let z = app.cur_item().unwrap().zoom;
    assert!(z > 1.0);
    let c0 = norm_center(app.cur_item().unwrap(), ow, oh);
    // Apply current composition to the other image.
    click_hit(&mut app, &ctx, "crop.apply_all");
    let other = &app.items[1];
    assert!((other.zoom - z).abs() < 1e-9, "zoom {} vs {z}", other.zoom);
    let c1 = norm_center(other, ow, oh);
    assert!(
        (c0.0 - c1.0).abs() < 1e-6 && (c0.1 - c1.1).abs() < 1e-6,
        "{c0:?} vs {c1:?}"
    );
    assert!(app.toast.as_ref().unwrap().text.contains("套用到其余 1 张"));

    // 铺满 resets zoom to 1.0 and centres the current item.
    click_hit(&mut app, &ctx, "crop.fit");
    let it = app.cur_item().unwrap();
    assert!((it.zoom - 1.0).abs() < 1e-9);
    let s = cover_scale(it.iw, it.ih, ow, oh);
    let exp_tx = (ow as f64 - it.iw as f64 * s) / 2.0;
    let exp_ty = (oh as f64 - it.ih as f64 * s) / 2.0;
    assert!((it.tx - exp_tx).abs() < 1e-6, "tx {} vs {exp_tx}", it.tx);
    assert!((it.ty - exp_ty).abs() < 1e-6, "ty {} vs {exp_ty}", it.ty);

    // 重置 clears the done flag and returns to fit.
    app.cur_item_mut().unwrap().done = true;
    app.cur_item_mut().unwrap().zoom = 2.0;
    click_hit(&mut app, &ctx, "crop.reset");
    let it = app.cur_item().unwrap();
    assert!(!it.done);
    assert!((it.zoom - 1.0).abs() < 1e-9);
}

#[test]
fn size_change_preserves_relative_centre_and_clamps() {
    let (mut app, ctx) = new_app();
    with_two_cards(&mut app);
    frame(&mut app, &ctx);
    let old = app.out_size();
    {
        let it = app.cur_item_mut().unwrap();
        it.zoom_to(old.0, old.1, 2.0, old.0 as f64 / 2.0, old.1 as f64 / 2.0);
        it.nudge(old.0, old.1, -40.0, 0.0);
    }
    let c_before = norm_center(app.cur_item().unwrap(), old.0, old.1);
    assert!(app.apply_custom_size_text("800x800"));
    assert!(!app.apply_custom_size_text("abc"));
    assert!(app.custom_warn.is_some());
    let new = app.out_size();
    assert_eq!(new, (800, 800));
    assert_eq!(app.custom_text, "800x800");
    let c_after = norm_center(app.cur_item().unwrap(), new.0, new.1);
    assert!(
        (c_before.0 - c_after.0).abs() < 1e-6,
        "{c_before:?} vs {c_after:?}"
    );
    assert!((c_before.1 - c_after.1).abs() < 1e-6);
    // Clamped inside the new frame.
    let it = app.cur_item().unwrap();
    let s = cover_scale(it.iw, it.ih, new.0, new.1) * it.zoom;
    assert!(it.tx <= 1e-6 && it.ty <= 1e-6);
    assert!(it.tx >= new.0 as f64 - it.iw as f64 * s - 1e-6);
    assert!(it.ty >= new.1 as f64 - it.ih as f64 * s - 1e-6);

    // Valid input clears the warning; 自定义 sizes below 600×800 show the hint.
    assert!(app.apply_custom_size_text("500x700"));
    assert_eq!(app.custom_text, "500x700");
    assert!(app.custom_warn.is_none());
    assert!(app.low_res_hint().is_some());
}
