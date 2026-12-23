//! N14 设备与输出检查器：设备下拉（搜索/备注/推算标记/滚动/点外关闭）、横竖屏分段、
//! 自定义尺寸输入与校验、expand 滑块与说明抽屉、开关、格式、输出目录、配置落盘。

use std::path::{Path, PathBuf};

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Vec2};
use esm_core::catalog::{Catalog, Device};
use esm_core::config::{Config, ORIENT_LANDSCAPE, ORIENT_PORTRAIT};
use esm_gui::app::{DrawerKind, EditTarget, EsmApp};
use esm_gui::theme::ThemeMode;

const W: f32 = 1280.0;
const H: f32 = 860.0;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/images")
}

fn temp_cfg(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("esm_insp_{}_{}.json", std::process::id(), name));
    let _ = std::fs::remove_file(&p);
    p
}

fn new_app(cfg_path: PathBuf) -> (EsmApp, egui::Context) {
    let (ctx, report) = esm_gui::new_headless_context(ThemeMode::Light, true);
    assert!(report.cjk_ok, "CJK glyphs missing: {report:?}");
    let app = EsmApp::new_headless(cfg_path, Catalog::builtin(), Config::default());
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

fn type_text(app: &mut EsmApp, ctx: &egui::Context, text: &str) {
    frame_size(app, ctx, vec![Event::Text(text.to_owned())]);
}

fn press_key(app: &mut EsmApp, ctx: &egui::Context, key: egui::Key) {
    frame_size(
        app,
        ctx,
        vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::default(),
        }],
    );
    frame(app, ctx);
}

fn all_devices(cat: &Catalog) -> Vec<(&'static str, &'static Device)> {
    let mut out = Vec::new();
    for b in cat.brand_names() {
        for d in cat.devices(b).unwrap() {
            out.push((b, d));
        }
    }
    out
}

#[test]
fn inspector_records_all_controls() {
    let (mut app, ctx) = new_app(temp_cfg("controls"));
    frame(&mut app, &ctx);
    for id in [
        "dd.device",
        "orient.portrait",
        "orient.landscape",
        "custom.input",
        "custom.apply",
        "out.expand_slider",
        "out.gray",
        "out.tone",
        "fmt.png",
        "fmt.jpg",
        "out.pick_dir",
        "out.help",
        "out.keys",
    ] {
        assert!(app.hits.contains(id), "missing hit region {id}");
    }
    // Default: orientation segment enabled while custom is None.
    assert!(app.hits.get("orient.portrait").unwrap().enabled);
    // Every hit inside the window.
    let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(W, H));
    for (_id, e) in app.hits.iter() {
        assert!(
            screen.contains_rect(e.rect),
            "{} escapes: {:?}",
            e.label,
            e.rect
        );
    }
}

#[test]
fn device_dropdown_search_select_and_orientation_swap() {
    let (mut app, ctx) = new_app(temp_cfg("device"));
    app.add_paths(&[fixtures().join("card.png")]);
    frame(&mut app, &ctx);
    let start_size = app.out_size();

    click_hit(&mut app, &ctx, "dd.device");
    assert!(app.dd_open);
    assert!(matches!(
        app.edit,
        Some(esm_gui::app::TextEditState {
            target: EditTarget::DeviceSearch,
            ..
        })
    ));
    frame(&mut app, &ctx);
    assert!(app.hits.contains("dd.search"));
    assert!(app.hits.contains("dd.row.0"));

    // Filter by brand and pick the first Kobo device.
    type_text(&mut app, &ctx, "kobo");
    frame(&mut app, &ctx);
    let kobo = app.catalog.devices("Kobo").unwrap();
    let first = &kobo[0];
    let tip = app.hits.get("dd.row.0").unwrap().label.clone();
    assert!(tip.contains("Kobo"), "{tip}");
    click_hit(&mut app, &ctx, "dd.row.0");
    assert!(!app.dd_open);
    assert!(app.edit.is_none());
    assert_eq!(app.config.brand, "Kobo");
    assert_eq!(app.config.model, first.model);
    assert_eq!(app.out_size(), (first.w, first.h));
    assert_ne!(app.out_size(), start_size);

    // Landscape swaps width/height; portrait restores.
    click_hit(&mut app, &ctx, "orient.landscape");
    assert_eq!(app.config.orient, ORIENT_LANDSCAPE);
    assert_eq!(app.out_size(), (first.h, first.w));
    click_hit(&mut app, &ctx, "orient.portrait");
    assert_eq!(app.config.orient, ORIENT_PORTRAIT);
    assert_eq!(app.out_size(), (first.w, first.h));
}

#[test]
fn device_popup_shows_notes_and_uncertain_marks_and_scrolls() {
    let (mut app, ctx) = new_app(temp_cfg("popup"));
    frame(&mut app, &ctx);
    let all = all_devices(&app.catalog);
    let unc = all
        .iter()
        .find(|(_, d)| !d.certain)
        .expect("catalog has uncertain devices");
    let kw = unc.1.model.to_lowercase();
    click_hit(&mut app, &ctx, "dd.device");
    type_text(&mut app, &ctx, &kw);
    frame(&mut app, &ctx);
    // Reproduce the filter to know which device lands in row 0.
    let expect = all
        .iter()
        .find(|(b, d)| {
            let hay = format!(
                "{} {} {} {} {}x{} {} {}",
                b, d.model, d.w, d.h, d.w, d.h, d.note, d.ppi
            )
            .to_lowercase();
            kw.split_whitespace().all(|w| hay.contains(w))
        })
        .unwrap();
    let entry = app.hits.get("dd.row.0").expect("row 0 visible");
    assert!(entry.label.contains(expect.1.model), "{}", entry.label);
    let expected_tip = if expect.1.note.is_empty() {
        format!("{}×{}", expect.1.w, expect.1.h)
    } else {
        expect.1.note.to_owned()
    };
    assert_eq!(entry.tooltip.as_deref(), Some(expected_tip.as_str()));

    // No matches -> empty state, no rows.
    for _ in 0..kw.chars().count() {
        press_key(&mut app, &ctx, egui::Key::Backspace);
    }
    type_text(&mut app, &ctx, "zzzzzz");
    frame(&mut app, &ctx);
    assert!(!app.hits.contains("dd.row.0"));
    // Escape cancels the search edit and closes the popup.
    press_key(&mut app, &ctx, egui::Key::Escape);
    assert!(!app.dd_open);
    assert!(app.edit.is_none());

    // Reopen, clear the typed filter, scroll the list with the wheel.
    click_hit(&mut app, &ctx, "dd.device");
    frame(&mut app, &ctx);
    let popup_rect = app.hits.rect("dd.search").unwrap();
    let hover = Pos2::new(popup_rect.center().x, popup_rect.max.y + 60.0);
    let wheel_down = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: Vec2::new(0.0, -2.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: Modifiers::default(),
    };
    frame_size(&mut app, &ctx, vec![Event::PointerMoved(hover), wheel_down]);
    assert!(app.dd_scroll > 0.0, "scroll {}", app.dd_scroll);
    frame(&mut app, &ctx);
    assert!(
        !app.hits.contains("dd.row.0"),
        "first row scrolled out should not be clickable"
    );

    // Click outside closes the popup.
    let stage_center = app
        .compute_layout(Rect::from_min_size(Pos2::ZERO, egui::vec2(W, H)))
        .stage
        .center();
    click_at(&mut app, &ctx, stage_center);
    assert!(!app.dd_open);
    assert!(app.edit.is_none());
}

#[test]
fn custom_size_input_apply_validate_and_blur_behaviour() {
    let (mut app, ctx) = new_app(temp_cfg("custom"));
    app.add_paths(&[fixtures().join("card.png")]);
    frame(&mut app, &ctx);
    let default_size = app.out_size();

    click_hit(&mut app, &ctx, "custom.input");
    assert!(matches!(
        app.edit,
        Some(esm_gui::app::TextEditState {
            target: EditTarget::CustomSize,
            ..
        })
    ));
    type_text(&mut app, &ctx, "800x600");
    frame(&mut app, &ctx);
    assert_eq!(app.custom_text, "800x600");
    press_key(&mut app, &ctx, egui::Key::Enter);
    assert_eq!(app.config.custom, Some((800, 600)));
    assert_eq!(app.out_size(), (800, 600));
    assert!(app.edit.is_none());
    assert!(app.custom_warn.is_none());
    assert!(app.low_res_hint().is_none());
    // Orientation is disabled while a custom size is active.
    assert!(!app.hits.get("orient.portrait").unwrap().enabled);
    click_hit(&mut app, &ctx, "orient.landscape");
    assert_eq!(app.out_size(), (800, 600));

    // Invalid input stays in edit mode with a warning.
    click_hit(&mut app, &ctx, "custom.input");
    press_key(&mut app, &ctx, egui::Key::Backspace);
    press_key(&mut app, &ctx, egui::Key::Backspace);
    press_key(&mut app, &ctx, egui::Key::Enter);
    assert!(app.custom_warn.is_some());
    assert!(app.edit.is_some(), "invalid Enter keeps editing");
    assert_eq!(app.config.custom, Some((800, 600)));
    // Escape cancels and restores the display text.
    press_key(&mut app, &ctx, egui::Key::Escape);
    assert!(app.edit.is_none());
    assert_eq!(app.custom_text, "800x600");

    // Apply button commits a valid value; low resolutions show the hint.
    click_hit(&mut app, &ctx, "custom.input");
    press_key(&mut app, &ctx, egui::Key::Backspace);
    press_key(&mut app, &ctx, egui::Key::Backspace);
    press_key(&mut app, &ctx, egui::Key::Backspace);
    press_key(&mut app, &ctx, egui::Key::Backspace);
    press_key(&mut app, &ctx, egui::Key::Backspace);
    press_key(&mut app, &ctx, egui::Key::Backspace);
    press_key(&mut app, &ctx, egui::Key::Backspace);
    type_text(&mut app, &ctx, "500x700");
    frame(&mut app, &ctx);
    click_hit(&mut app, &ctx, "custom.apply");
    assert_eq!(app.config.custom, Some((500, 700)));
    assert!(app.low_res_hint().is_some());
    assert!(app.edit.is_none());

    // Blur with invalid text reverts the text and keeps the old custom size.
    click_hit(&mut app, &ctx, "custom.input");
    press_key(&mut app, &ctx, egui::Key::Backspace);
    press_key(&mut app, &ctx, egui::Key::Backspace);
    let stage_center = app
        .compute_layout(Rect::from_min_size(Pos2::ZERO, egui::vec2(W, H)))
        .stage
        .center();
    click_at(&mut app, &ctx, stage_center);
    assert!(app.edit.is_none());
    assert_eq!(app.config.custom, Some((500, 700)));
    assert_eq!(app.custom_text, "500x700");
    assert!(app.custom_warn.is_some());

    // Choosing a device clears the custom size and re-enables orientation.
    frame(&mut app, &ctx);
    click_hit(&mut app, &ctx, "dd.device");
    frame(&mut app, &ctx);
    click_hit(&mut app, &ctx, "dd.row.0");
    assert!(app.config.custom.is_none());
    let first_dev = all_devices(&app.catalog)[0].1;
    assert_eq!(app.out_size(), (first_dev.w, first_dev.h));
    assert_ne!(app.out_size(), default_size);
    assert!(app.custom_text.is_empty());
    assert!(app.hits.get("orient.portrait").unwrap().enabled);
}

#[test]
fn toggles_format_expand_outdir_and_drawer_links() {
    let cfg_path = temp_cfg("outputs");
    let (mut app, ctx) = new_app(cfg_path.clone());
    app.add_paths(&[fixtures().join("card.png")]);
    frame(&mut app, &ctx);
    let key0 = app.preview.as_ref().unwrap().key.clone();

    assert!(app.config.gray && app.config.tone);
    click_hit(&mut app, &ctx, "out.gray");
    assert!(!app.config.gray);
    click_hit(&mut app, &ctx, "out.tone");
    assert!(!app.config.tone);
    let key1 = app.preview.as_ref().unwrap().key.clone();
    assert_ne!(key0, key1, "toggles must refresh the preview");
    click_hit(&mut app, &ctx, "out.gray");
    click_hit(&mut app, &ctx, "out.tone");
    assert!(app.config.gray && app.config.tone);

    click_hit(&mut app, &ctx, "fmt.jpg");
    assert_eq!(app.config.fmt, "jpg");
    click_hit(&mut app, &ctx, "fmt.png");
    assert_eq!(app.config.fmt, "png");

    let rect = app.hits.rect("out.expand_slider").unwrap();
    click_at(
        &mut app,
        &ctx,
        Pos2::new(rect.min.x + rect.width() * 0.9, rect.center().y),
    );
    let high = app.config.expand;
    assert!(high > 75 && high <= 100, "expand {high}");
    click_at(&mut app, &ctx, Pos2::new(rect.min.x + 8.0, rect.center().y));
    assert!(app.config.expand < 10, "expand {}", app.config.expand);

    // Output directory via injected folder picker + persisted config.
    let dir = std::env::temp_dir().join(format!("esm_insp_out_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pick_dir = dir.clone();
    app.set_pick_folder(move || Some(pick_dir.clone()));
    click_hit(&mut app, &ctx, "out.pick_dir");
    assert_eq!(app.config.out_dir, dir.to_string_lossy());
    let saved = esm_core::config_store::load_config(&cfg_path);
    assert_eq!(saved.out_dir, app.config.out_dir);
    assert_eq!(saved.brand, app.config.brand);
    assert_eq!(saved.model, app.config.model);
    assert_eq!(saved.expand, app.config.expand);
    assert!(saved.gray && saved.tone);
    assert_eq!(saved.fmt, "png");

    // Drawer links.
    click_hit(&mut app, &ctx, "out.help");
    assert_eq!(app.drawer, Some(DrawerKind::ExpandHelp));
    frame(&mut app, &ctx);
    assert!(app.hits.contains("drawer.close"));
    click_hit(&mut app, &ctx, "drawer.close");
    assert!(app.drawer.is_none());
    frame(&mut app, &ctx);
    click_hit(&mut app, &ctx, "out.keys");
    assert_eq!(app.drawer, Some(DrawerKind::Keys));

    let _ = std::fs::remove_file(&cfg_path);
    let _ = std::fs::remove_dir(&dir);
}
