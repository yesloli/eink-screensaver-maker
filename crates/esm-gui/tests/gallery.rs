//! N02 设计系统与控件库：字体探测、主题切换、设计画廊无头交互与布局。

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput, Rect};
use esm_gui::gallery::GalleryApp;
use esm_gui::theme::{self, ThemeMode};
use esm_gui::widgets::{HitMap, PillKind, Tone};

const W: f32 = 1280.0;
const H: f32 = 860.0;

fn frame_size(
    app: &mut GalleryApp,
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

fn frame(app: &mut GalleryApp, ctx: &egui::Context) {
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

fn click_at(app: &mut GalleryApp, ctx: &egui::Context, pos: Pos2) {
    frame_size(
        app,
        ctx,
        W,
        H,
        vec![Event::PointerMoved(pos), press_event(pos, true)],
    );
    frame_size(app, ctx, W, H, vec![press_event(pos, false)]);
    frame(app, ctx);
}

fn click_hit(app: &mut GalleryApp, ctx: &egui::Context, id: &str) {
    let pos = center_of(app, id);
    click_at(app, ctx, pos);
}

fn center_of(app: &GalleryApp, id: &str) -> Pos2 {
    app.hits
        .rect(id)
        .unwrap_or_else(|| panic!("hit region `{id}` is missing"))
        .center()
}

fn new_gallery() -> (GalleryApp, egui::Context) {
    let (ctx, report) = esm_gui::new_headless_context(ThemeMode::Light, true);
    assert!(report.cjk_ok, "CJK glyphs missing: {report:?}");
    assert!(
        report.sample_width > 100.0,
        "CJK sample too narrow: {report:?}"
    );
    (GalleryApp::new(), ctx)
}

#[test]
fn gallery_first_frame_records_every_region() {
    let (mut app, ctx) = new_gallery();
    frame(&mut app, &ctx);
    for id in [
        "gallery.theme",
        "gallery.btn.primary",
        "gallery.btn.ghost",
        "gallery.btn.quiet",
        "gallery.btn.danger",
        "gallery.btn.primary.off",
        "gallery.seg.portrait",
        "gallery.seg.landscape",
        "gallery.switch",
        "gallery.slider",
        "gallery.dd",
        "gallery.icon.0",
        "gallery.icon.13",
    ] {
        assert!(app.hits.contains(id), "missing hit region {id}");
    }
    // Closed dropdown has no option rows.
    assert!(!app.hits.contains("gallery.dd.opt0"));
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
}

#[test]
fn gallery_fits_minimum_window() {
    let (mut app, ctx) = new_gallery();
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
    assert!(app.hits.contains("gallery.btn.primary"));
    assert!(app.hits.contains("gallery.icon.13"));
}

#[test]
fn theme_toggle_switches_both_palettes() {
    let (mut app, ctx) = new_gallery();
    frame(&mut app, &ctx);
    assert_eq!(app.theme, ThemeMode::Light);
    assert_eq!(ctx.theme(), egui::Theme::Light);

    let pos = center_of(&app, "gallery.theme");
    click_at(&mut app, &ctx, pos);
    assert_eq!(app.theme, ThemeMode::Dark);
    assert_eq!(ctx.theme(), egui::Theme::Dark);

    // Next frame paints with the dark tokens.
    frame(&mut app, &ctx);
    assert_eq!(
        ctx.style_of(egui::Theme::Dark).visuals.window_fill,
        theme::Tokens::dark().popup_fill
    );

    click_hit(&mut app, &ctx, "gallery.theme");
    assert_eq!(app.theme, ThemeMode::Light);
    assert_eq!(ctx.theme(), egui::Theme::Light);
}

#[test]
fn pill_buttons_click_and_ignore_disabled() {
    let (mut app, ctx) = new_gallery();
    frame(&mut app, &ctx);
    for id in [
        "gallery.btn.primary",
        "gallery.btn.ghost",
        "gallery.btn.quiet",
        "gallery.btn.danger",
    ] {
        let pos = center_of(&app, id);
        click_at(&mut app, &ctx, pos);
    }
    assert_eq!(app.clicks, 4);
    let before = app.clicks;
    for id in [
        "gallery.btn.primary.off",
        "gallery.btn.ghost.off",
        "gallery.btn.quiet.off",
        "gallery.btn.danger.off",
    ] {
        let pos = center_of(&app, id);
        click_at(&mut app, &ctx, pos);
        assert_eq!(app.clicks, before, "disabled {id} must not fire");
    }
}

#[test]
fn segmented_and_switch_update_state() {
    let (mut app, ctx) = new_gallery();
    frame(&mut app, &ctx);
    assert_eq!(app.seg, 0);
    click_hit(&mut app, &ctx, "gallery.seg.landscape");
    assert_eq!(app.seg, 1);
    click_hit(&mut app, &ctx, "gallery.seg.portrait");
    assert_eq!(app.seg, 0);

    assert!(app.switch_on);
    click_hit(&mut app, &ctx, "gallery.switch");
    assert!(!app.switch_on);
    click_hit(&mut app, &ctx, "gallery.switch");
    assert!(app.switch_on);
}

#[test]
fn slider_maps_pointer_position_to_value() {
    let (mut app, ctx) = new_gallery();
    frame(&mut app, &ctx);
    let rect = app.hits.rect("gallery.slider").unwrap();
    let y = rect.center().y;

    // Click right of center -> high value.
    click_at(
        &mut app,
        &ctx,
        Pos2::new(rect.min.x + rect.width() * 0.8, y),
    );
    let high = app.slider;
    assert!(high > 60, "expected > 60, got {high}");
    assert!(high <= 100);

    // Click near the left end -> low value.
    click_at(
        &mut app,
        &ctx,
        Pos2::new(rect.min.x + rect.width() * 0.1, y),
    );
    let low = app.slider;
    assert!(low < 20, "expected < 20, got {low}");
    assert!(low >= 0);
}

#[test]
fn dropdown_opens_and_selects_option() {
    let (mut app, ctx) = new_gallery();
    frame(&mut app, &ctx);
    assert!(!app.dropdown_open);
    click_hit(&mut app, &ctx, "gallery.dd");
    assert!(app.dropdown_open);

    frame(&mut app, &ctx);
    for i in 0..3 {
        assert!(app.hits.contains(&format!("gallery.dd.opt{i}")));
    }
    click_hit(&mut app, &ctx, "gallery.dd.opt1");
    assert_eq!(app.device, 1);
    assert!(!app.dropdown_open);

    frame(&mut app, &ctx);
    assert!(!app.hits.contains("gallery.dd.opt0"));
}

#[test]
fn widgets_primitives_behave() {
    // HitMap basics.
    let mut hits = HitMap::default();
    let r = Rect::from_min_size(Pos2::new(1.0, 2.0), egui::vec2(40.0, 20.0));
    hits.record("x", r, "标签", Some("提示"), true);
    assert_eq!(hits.rect("x"), Some(r));
    assert_eq!(hits.get("x").unwrap().tooltip.as_deref(), Some("提示"));
    hits.clear();
    assert!(hits.is_empty());

    // Tone mapping stays theme-driven.
    let t = theme::Tokens::light();
    assert_eq!(esm_gui::widgets::tone_fg(&t, Tone::Accent), t.accent);
    assert_eq!(esm_gui::widgets::tone_bg(&t, Tone::Success), t.success_soft);
    let mixed = esm_gui::widgets::mix_color(egui::Color32::BLACK, egui::Color32::WHITE, 0.5);
    assert!(mixed.r() > 100 && mixed.r() < 160);
    let faded =
        esm_gui::widgets::fade_color(egui::Color32::from_rgba_unmultiplied(1, 2, 3, 200), 0.5);
    assert_eq!(faded.a(), 100);

    // Pill kinds are distinct (sanity for the gallery/UI mapping).
    assert_ne!(PillKind::Primary, PillKind::Ghost);
}
