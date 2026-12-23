//! N12 图库载入与管理：对话框注入、去重、坏文件提示、文件夹、拖放、命令行、移除与快捷键。

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput, Rect};
use esm_core::catalog::Catalog;
use esm_core::config::Config;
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
    let path = std::env::temp_dir().join("esm_ops_test_config.json");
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

fn key_event(key: egui::Key) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::default(),
    }
}

#[derive(Debug)]
struct TestDrop(PathBuf);

impl egui::DroppedFile for TestDrop {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[test]
fn add_files_via_dialog_loads_thumbnails_and_enables_actions() {
    let (mut app, ctx) = new_app();
    frame(&mut app, &ctx);
    let dir = fixtures();
    let files = vec![
        dir.join("card.png"),
        dir.join("card.jpg"),
        dir.join("card.webp"),
    ];
    let pick = files.clone();
    app.set_pick_files(move || pick.clone());
    click_hit(&mut app, &ctx, "toolbar.add_files");
    assert_eq!(app.items.len(), 3);
    assert_eq!(app.cur, Some(0));
    assert_eq!(app.items[0].name, "card.png");
    assert_eq!((app.items[0].iw, app.items[0].ih), (320, 240));
    assert_eq!(app.items[0].thumb.as_ref().unwrap().dimensions(), (62, 62));
    assert!(app.items[0].base.is_some(), "current base loaded");
    assert!(app.items[1].base.is_none(), "non-current base dropped");
    let toast = app.toast.as_ref().expect("toast after add");
    assert!(toast.text.contains("已添加 3 张"), "{}", toast.text);
    // Export buttons become enabled, strip tiles get hit regions, thumbnails uploaded.
    assert!(app.hits.get("topbar.save_one").unwrap().enabled);
    assert!(app.hits.get("topbar.export_all").unwrap().enabled);
    for i in 0..3 {
        assert!(app.hits.contains(&format!("strip.item.{i}")));
    }
    assert_eq!(app.thumb_tex.len(), 3);
    assert!(app.strip_scroll >= 0.0);
    // Layout: all hit rects inside the window.
    let screen = Rect::from_min_size(Pos2::ZERO, egui::vec2(W, H));
    for (_id, entry) in app.hits.iter() {
        assert!(screen.contains_rect(entry.rect), "{} escapes", entry.label);
    }
}

#[test]
fn dedupe_case_insensitive_and_canonical_and_within_batch() {
    let (mut app, ctx) = new_app();
    let dir = fixtures();
    let png = dir.join("card.png");
    let jpg = dir.join("card.jpg");
    let out = app.add_paths(&[png.clone(), jpg.clone()]);
    assert_eq!(out.added, 2);
    // Same file twice in one batch: only one added, second counted as dupe.
    let out2 = app.add_paths(&[dir.join("card.bmp"), dir.join("card.bmp")]);
    assert_eq!(out2.added, 1);
    assert_eq!(out2.skipped_dupes, 1);
    // `.` segment / different spelling resolves to the same canonical key.
    let weird = dir.join(".").join("card.png");
    let out3 = app.add_paths(&[weird]);
    assert_eq!(out3.added, 0);
    assert_eq!(out3.skipped_dupes, 1);
    assert_eq!(app.items.len(), 3);
    frame(&mut app, &ctx);
    assert!(app.toast.as_ref().unwrap().text.contains("跳过重复"));
}

#[test]
fn bad_file_opens_notice_modal_and_keeps_good_items() {
    let (mut app, ctx) = new_app();
    let dir = fixtures();
    let out = app.add_paths(&[dir.join("bad.jpg"), dir.join("card.tif")]);
    assert_eq!(out.added, 1);
    assert_eq!(out.failed.len(), 1);
    assert_eq!(out.failed[0].0, "bad.jpg");
    assert_eq!(app.items.len(), 1);
    assert_eq!(app.items[0].name, "card.tif");
    let notice = app.modal.as_ref().expect("bad-file modal");
    assert_eq!(notice.title, "以下文件打不开");
    assert!(notice.lines[0].contains("bad.jpg"), "{:?}", notice.lines);
    frame(&mut app, &ctx);
    assert!(app.hits.contains("modal.ok"));
    click_hit(&mut app, &ctx, "modal.ok");
    assert!(app.modal.is_none());
}

#[test]
fn folder_picker_adds_only_immediate_files_sorted() {
    let (mut app, ctx) = new_app();
    let dir = fixtures();
    let tmp = std::env::temp_dir().join(format!("esm_ops_folder_{}", std::process::id()));
    let sub = tmp.join("nested");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::copy(dir.join("card.png"), tmp.join("b.png")).unwrap();
    std::fs::copy(dir.join("card.jpg"), tmp.join("a.jpg")).unwrap();
    std::fs::copy(dir.join("card.webp"), tmp.join("note.txt")).unwrap(); // not an image
    std::fs::copy(dir.join("card.bmp"), sub.join("deep.png")).unwrap();
    let tmp_pick = tmp.clone();
    app.set_pick_folder(move || Some(tmp_pick.clone()));
    frame(&mut app, &ctx);
    click_hit(&mut app, &ctx, "toolbar.add_folder");
    let names: Vec<&str> = app.items.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(names, vec!["a.jpg", "b.png"]);
    assert_eq!(app.cur, Some(0));
    // Cleanup the temp files created for this test.
    let _ = std::fs::remove_file(tmp.join("a.jpg"));
    let _ = std::fs::remove_file(tmp.join("b.png"));
    let _ = std::fs::remove_file(tmp.join("note.txt"));
    let _ = std::fs::remove_file(sub.join("deep.png"));
    let _ = std::fs::remove_dir(&sub);
    let _ = std::fs::remove_dir(&tmp);
}

#[test]
fn drag_and_drop_accepts_files_and_folders() {
    let (mut app, ctx) = new_app();
    let dir = fixtures();
    let tmp = std::env::temp_dir().join(format!("esm_ops_drop_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::copy(dir.join("card.png"), tmp.join("x.png")).unwrap();
    let mut input = esm_gui::headless_input(W, H);
    input.dropped_files = vec![
        Arc::new(TestDrop(dir.join("card.gif"))),
        Arc::new(TestDrop(tmp.clone())),
    ];
    app.run_frame(&ctx, input);
    let names: Vec<&str> = app.items.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(names, vec!["card.gif", "x.png"]);
    let _ = std::fs::remove_file(tmp.join("x.png"));
    let _ = std::fs::remove_dir(&tmp);
}

#[test]
fn startup_paths_load_files_and_folders() {
    let (mut app, _ctx) = new_app();
    let dir = fixtures();
    let tmp = std::env::temp_dir().join(format!("esm_ops_start_{}", std::process::id()));
    std::fs::create_dir_all(&tmp).unwrap();
    std::fs::copy(dir.join("card.jpg"), tmp.join("one.jpg")).unwrap();
    let out = app.open_startup_paths(&[tmp.clone(), dir.join("card.png")]);
    assert_eq!(out.added, 2);
    assert_eq!(app.cur, Some(0));
    let names: Vec<&str> = app.items.iter().map(|it| it.name.as_str()).collect();
    assert_eq!(names, vec!["one.jpg", "card.png"]);
    let _ = std::fs::remove_file(tmp.join("one.jpg"));
    let _ = std::fs::remove_dir(&tmp);
}

#[test]
fn strip_click_select_delete_and_a_d_cycling() {
    let (mut app, ctx) = new_app();
    let dir = fixtures();
    app.add_paths(&[
        dir.join("card.png"),
        dir.join("card.jpg"),
        dir.join("card.webp"),
    ]);
    frame(&mut app, &ctx);
    // Select the third tile.
    click_hit(&mut app, &ctx, "strip.item.2");
    assert_eq!(app.cur, Some(2));
    assert!(app.items[2].base.is_some(), "base loaded on selection");

    // Delete removes the current (last) item and clamps cur to the new last.
    frame_size(&mut app, &ctx, vec![key_event(egui::Key::Delete)]);
    frame(&mut app, &ctx);
    assert_eq!(app.items.len(), 2);
    assert_eq!(app.cur, Some(1));
    assert_eq!(app.items[0].name, "card.png");
    assert_eq!(app.items[1].name, "card.jpg");

    // D / A cycle with wrap-around.
    frame_size(&mut app, &ctx, vec![key_event(egui::Key::D)]);
    frame(&mut app, &ctx);
    assert_eq!(app.cur, Some(0));
    frame_size(&mut app, &ctx, vec![key_event(egui::Key::A)]);
    frame(&mut app, &ctx);
    assert_eq!(app.cur, Some(1));

    // Remove via the toolbar button, then via removing the last item.
    click_hit(&mut app, &ctx, "toolbar.remove");
    assert_eq!(app.items.len(), 1);
    assert_eq!(app.cur, Some(0));
    click_hit(&mut app, &ctx, "toolbar.remove");
    assert!(app.items.is_empty());
    assert!(app.cur.is_none());
    frame(&mut app, &ctx);
    assert!(!app.hits.get("toolbar.remove").unwrap().enabled);
    assert!(!app.hits.contains("strip.item.0"));
}
