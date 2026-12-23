//! N15 导出流程与进度 UI：单张保存（建议名/落盘/done/自动下一张/失败/取消）、
//! 批量导出（后台线程、busy 拦截、进度到完成弹窗、失败明细、done 计数）。

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, Modifiers, PointerButton, Pos2, RawInput};
use esm_core::catalog::Catalog;
use esm_core::config::Config;
use esm_gui::app::EsmApp;
use esm_gui::theme::ThemeMode;

const W: f32 = 1280.0;
const H: f32 = 860.0;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/images")
}

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("esm_exp_{}_{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn new_app(cfg_name: &str) -> (EsmApp, egui::Context) {
    let (ctx, report) = esm_gui::new_headless_context(ThemeMode::Light, true);
    assert!(report.cjk_ok, "CJK glyphs missing: {report:?}");
    let cfg = std::env::temp_dir().join(format!(
        "esm_exp_cfg_{}_{}.json",
        cfg_name,
        std::process::id()
    ));
    let _ = std::fs::remove_file(&cfg);
    let config = Config {
        custom: Some((640, 480)),
        ..Config::default()
    };
    let app = EsmApp::new_headless(cfg, Catalog::builtin(), config);
    (app, ctx)
}

fn frame_size(app: &mut EsmApp, ctx: &egui::Context, events: Vec<Event>) {
    let mut input: RawInput = esm_gui::headless_input(W, H);
    input.events = events;
    let out = app.run_frame(ctx, input);
    assert!(!out.shapes.is_empty(), "frame painted nothing");
}

fn frame(app: &mut EsmApp, ctx: &egui::Context) {
    frame_size(app, ctx, vec![]);
}

fn click_at(app: &mut EsmApp, ctx: &egui::Context, pos: Pos2) {
    let ev = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    };
    frame_size(app, ctx, vec![Event::PointerMoved(pos), ev(true)]);
    frame_size(app, ctx, vec![ev(false)]);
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

fn pump_until_idle(app: &mut EsmApp, ctx: &egui::Context) {
    let t0 = Instant::now();
    while app.export_blocked() {
        std::thread::sleep(Duration::from_millis(8));
        frame(app, ctx);
        assert!(
            t0.elapsed() < Duration::from_secs(20),
            "export did not finish"
        );
    }
    frame(app, ctx);
}

#[test]
fn save_one_writes_suggested_name_marks_done_and_advances() {
    let (mut app, ctx) = new_app("one");
    let out = unique_dir("one_out");
    app.add_paths(&[fixtures().join("card.png"), fixtures().join("card.jpg")]);
    frame(&mut app, &ctx);
    let suggested = Rc::new(RefCell::new(Vec::<String>::new()));
    let s2 = suggested.clone();
    let out_dir = out.clone();
    app.set_pick_save(move |name| {
        s2.borrow_mut().push(name.to_owned());
        Some(out_dir.join(name))
    });
    click_hit(&mut app, &ctx, "topbar.save_one");
    assert_eq!(suggested.borrow().as_slice(), ["card_640x480.png"]);
    let p = out.join("card_640x480.png");
    assert!(p.is_file(), "saved file missing: {p:?}");
    let img = esm_core::decode::decode_rgb8(&p).unwrap();
    assert_eq!(img.dimensions(), (640, 480));
    assert!(app.items[0].done);
    assert!(!app.items[1].done);
    assert_eq!(app.cur, Some(1), "auto-advance to next image");
    assert_eq!(app.out_done(), 1);
    let toast = app.toast.as_ref().expect("toast");
    assert!(toast.text.contains("已保存 640×480"), "{}", toast.text);
    assert!(app.modal.is_none());
    // Next save uses the second image's stem.
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn save_one_cancel_is_noop_and_failure_reports_notice() {
    let (mut app, ctx) = new_app("one_err");
    let out = unique_dir("err_out");
    app.add_paths(&[fixtures().join("card.png"), fixtures().join("card.webp")]);
    frame(&mut app, &ctx);
    // Cancel dialog.
    app.set_pick_save(|_| None);
    click_hit(&mut app, &ctx, "topbar.save_one");
    assert_eq!(app.cur, Some(0));
    assert!(!app.items[0].done);
    assert!(app.modal.is_none());
    // Failure: target path is an existing directory.
    let blocked = out.join("blocked.png");
    std::fs::create_dir_all(&blocked).unwrap();
    let target = blocked.clone();
    app.set_pick_save(move |_| Some(target.clone()));
    click_hit(&mut app, &ctx, "topbar.save_one");
    assert_eq!(app.cur, Some(0), "cur stays on failure");
    assert!(!app.items[0].done);
    let notice = app.modal.as_ref().expect("failure notice");
    assert_eq!(notice.title, "保存失败");
    assert!(notice.lines[0].contains("card.png"), "{:?}", notice.lines);
    frame(&mut app, &ctx);
    click_hit(&mut app, &ctx, "modal.ok");
    assert!(app.modal.is_none());
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn jpg_single_save_uses_jpg_extension_and_encoder() {
    let (mut app, ctx) = new_app("jpg");
    let out = unique_dir("jpg_out");
    app.config.fmt = "jpg".to_owned();
    app.add_paths(&[fixtures().join("card.jpg")]);
    frame(&mut app, &ctx);
    let out_dir = out.clone();
    app.set_pick_save(move |name| {
        assert!(name.ends_with(".jpg"), "suggested {name}");
        Some(out_dir.join(name))
    });
    click_hit(&mut app, &ctx, "topbar.save_one");
    let p = out.join("card_640x480.jpg");
    assert!(p.is_file());
    let img = esm_core::decode::decode_rgb8(&p).unwrap();
    assert_eq!(img.dimensions(), (640, 480));
    assert!(app.items[0].done);
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn batch_export_runs_in_background_blocks_reentry_and_reports_success() {
    let (mut app, ctx) = new_app("batch");
    let out = unique_dir("batch_out");
    app.add_paths(&[fixtures().join("card.png"), fixtures().join("card.jpg")]);
    frame(&mut app, &ctx);
    let out_pick = out.clone();
    app.set_pick_folder(move || Some(out_pick.clone()));
    // Click 导出全部: starts the worker; while it runs, controls are disabled.
    let pos = app.hits.rect("topbar.export_all").unwrap().center();
    let ev = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::default(),
    };
    frame_size(&mut app, &ctx, vec![Event::PointerMoved(pos), ev(true)]);
    frame_size(&mut app, &ctx, vec![ev(false)]);
    frame(&mut app, &ctx);
    // Even if the worker already finished, the modal is not consumed until poll;
    // re-entry and mutations must be blocked while export is active.
    if app.export_blocked() {
        assert!(!app.hits.get("topbar.export_all").unwrap().enabled);
        assert!(!app.hits.get("topbar.save_one").unwrap().enabled);
        assert!(!app.hits.get("toolbar.add_files").unwrap().enabled);
        assert!(!app.hits.get("toolbar.remove").unwrap().enabled);
        // Re-entry through the API is ignored.
        app.start_batch_export(out.clone());
        assert!(app.last_export.is_none());
        // Shortcuts are ignored.
        frame_size(&mut app, &ctx, vec![key_event(egui::Key::A)]);
        frame_size(&mut app, &ctx, vec![key_event(egui::Key::Delete)]);
        assert_eq!(app.items.len(), 2);
        assert_eq!(app.cur, Some(0));
    }
    pump_until_idle(&mut app, &ctx);
    let summary = app.last_export.clone().expect("summary");
    assert_eq!((summary.total, summary.ok, summary.failed), (2, 2, 0));
    assert_eq!(summary.out_dir, out);
    assert!(summary.errors.is_empty());
    let notice = app.modal.as_ref().expect("completion modal");
    assert_eq!(notice.title, "导出完成");
    assert!(
        notice.lines[0].contains("成功 2 张，失败 0 张"),
        "{:?}",
        notice.lines
    );
    assert!(notice
        .lines
        .iter()
        .any(|l| l.contains(&out.display().to_string())));
    // Batch naming: same stem deduped with _2; both files saved.
    let f1 = out.join("card_640x480.png");
    let f2 = out.join("card_640x480_2.png");
    assert!(
        f1.is_file() && f2.is_file(),
        "missing batch outputs in {out:?}"
    );
    assert_eq!(app.out_done(), 2);
    assert_eq!(app.config.out_dir, out.display().to_string());
    // Dismiss the completion modal.
    frame(&mut app, &ctx);
    click_hit(&mut app, &ctx, "modal.ok");
    assert!(app.modal.is_none());
    assert!(!app.export_blocked());
    let _ = std::fs::remove_dir_all(&out);
}

#[test]
fn batch_export_isolates_failures_and_lists_them() {
    let (mut app, ctx) = new_app("batch_fail");
    let out = unique_dir("fail_out");
    let tmp = unique_dir("fail_src");
    let broken = tmp.join("broken.jpg");
    std::fs::copy(fixtures().join("card.jpg"), &broken).unwrap();
    app.add_paths(&[fixtures().join("card.png"), broken.clone()]);
    frame(&mut app, &ctx);
    // Break the second source after it was loaded into the gallery.
    std::fs::remove_file(&broken).unwrap();
    let out_pick = out.clone();
    app.set_pick_folder(move || Some(out_pick.clone()));
    click_hit(&mut app, &ctx, "topbar.export_all");
    pump_until_idle(&mut app, &ctx);
    let summary = app.last_export.clone().expect("summary");
    assert_eq!((summary.ok, summary.failed), (1, 1));
    assert_eq!(summary.errors.len(), 1);
    assert!(
        summary.errors[0].contains("broken.jpg"),
        "{:?}",
        summary.errors
    );
    let notice = app.modal.as_ref().expect("completion modal");
    assert!(notice.lines[0].contains("成功 1 张，失败 1 张"));
    assert!(notice.lines.iter().any(|l| l.contains("失败明细")));
    assert!(notice.lines.iter().any(|l| l.contains("broken.jpg")));
    assert!(app.items[0].done);
    assert!(!app.items[1].done);
    assert_eq!(app.out_done(), 1);
    assert!(out.join("card_640x480.png").is_file());
    let _ = std::fs::remove_dir_all(&out);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[test]
fn batch_export_cancel_dialog_leaves_state_untouched() {
    let (mut app, ctx) = new_app("batch_cancel");
    app.add_paths(&[fixtures().join("card.png")]);
    frame(&mut app, &ctx);
    app.set_pick_folder(|| None);
    click_hit(&mut app, &ctx, "topbar.export_all");
    assert!(!app.export_blocked());
    assert!(app.last_export.is_none());
    assert!(app.modal.is_none());
    assert!(!app.items[0].done);
}

/// Flatten every painted text galley (including nested `Shape::Vec` children).
fn painted_texts(out: &egui::FullOutput) -> Vec<String> {
    fn push(shape: &egui::Shape, acc: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => acc.push(t.galley.text().to_owned()),
            egui::Shape::Vec(v) => {
                for s in v {
                    push(s, acc);
                }
            }
            _ => {}
        }
    }
    let mut acc = Vec::new();
    for cs in &out.shapes {
        push(&cs.shape, &mut acc);
    }
    acc
}

#[test]
fn modal_paints_every_body_line() {
    let (mut app, ctx) = new_app("modal_lines");
    // 3-line notice (multi-line body used to be silently clipped away).
    let lines: Vec<String> = vec![
        "第一行：成功 2 张，失败 0 张。".to_owned(),
        "第二行：输出目录 C:/tmp/out".to_owned(),
        "第三行：失败明细".to_owned(),
    ];
    app.set_notice("导出完成", lines.clone());
    let out = app.run_frame(&ctx, esm_gui::headless_input(W, H));
    let texts = painted_texts(&out);
    assert!(
        texts.iter().any(|t| t == "导出完成"),
        "title missing: {texts:?}"
    );
    for l in &lines {
        assert!(
            texts.iter().any(|t| t == l),
            "modal body line not painted: {l:?} in {texts:?}"
        );
    }
    assert!(
        texts.iter().any(|t| t == "知道了"),
        "OK label missing: {texts:?}"
    );
    // The single-line error notice is the case that previously painted no body.
    app.set_notice("保存失败", vec!["card.png：磁盘已满".to_owned()]);
    let out = app.run_frame(&ctx, esm_gui::headless_input(W, H));
    let texts = painted_texts(&out);
    assert!(
        texts.iter().any(|t| t.contains("card.png：磁盘已满")),
        "error line not painted: {texts:?}"
    );
}
