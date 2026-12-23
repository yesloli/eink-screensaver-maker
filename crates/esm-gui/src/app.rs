//! Main application shell + state model (N11), extended by N12–N15.
//!
//! Layout mirrors the design language of `MangaResizeRust`: floating pill
//! topbar, aurora backdrop, glass stage / inspector cards / thumbnail strip,
//! capsule footer. Every interactive region is recorded in [`HitMap`] so
//! headless tests can drive clicks and assert bounds without a window.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, Pos2, Rect, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, Vec2,
};

use esm_core::catalog::{Catalog, Device};
use esm_core::config::{self, Config, ORIENT_LANDSCAPE, ORIENT_PORTRAIT};
use esm_core::config_store;
use esm_core::encode::{save_rendered, suggested_output_name, OutputFormat};
use esm_core::export::{export_batch, render_job, ExportJob, ExportOutcome, ExportProgress};
use esm_core::render::{build_lut, render_from_rgb, RenderParams, RenderedImage};

use crate::model::{self, GalleryItem, InsertOutcome};
use crate::theme::{self, ThemeMode, Tokens};
use crate::widgets::{self, HitMap, Icon, PillKind, PillSpec, SegTone, Tone};

// ---------- layout constants (logical px) ----------

pub const PAD_X: f32 = 22.0;
pub const TOP_Y: f32 = 14.0;
pub const TOP_H: f32 = 56.0;
pub const GAP: f32 = 14.0;
pub const FOOT_H: f32 = 46.0;
pub const INSPECTOR_W: f32 = 336.0;
pub const COL_GAP: f32 = 14.0;
pub const TOOLBAR_H: f32 = 38.0;
pub const STRIP_H: f32 = 82.0;
pub const INFO_H: f32 = 22.0;
pub const CARD_GAP: f32 = 12.0;
pub const CARD1_H: f32 = 212.0;
pub const CARD2_H: f32 = 120.0;

/// Thumbnail edge in the strip (= model::THUMB), plus gap between tiles.
const THUMB_F: f32 = 62.0;
const THUMB_GAP: f32 = 10.0;

/// Longest side of the rasterised preview texture (fast drag updates).
#[allow(dead_code)] // wired in N13
const PREVIEW_MAX_SIDE: f64 = 1200.0;

// ---------- state types ----------

/// Small transient toast shown above the footer.
#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub tone: Tone,
    pub born: Instant,
    pub dur_s: f32,
}

/// Simple modal notice (errors / confirmations).
#[derive(Debug, Clone)]
pub struct Notice {
    pub title: String,
    pub lines: Vec<String>,
}

/// Right-side explanation drawer kinds (`灰度与输出` card links).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawerKind {
    ExpandHelp,
    Keys,
}

/// Inline text-edit targets (custom painted fields, no egui TextEdit).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditTarget {
    DeviceSearch,
    CustomSize,
}

#[derive(Debug, Clone)]
pub struct TextEditState {
    pub target: EditTarget,
    pub buf: String,
}

/// Cached preview texture + signature of the state it was rendered from.
pub struct PreviewTex {
    pub key: String,
    pub tex: TextureHandle,
    pub w: u32,
    pub h: u32,
}

/// Callback for the single-file save dialog: suggested name → chosen path.
pub type PickSaveFn = Box<dyn FnMut(&str) -> Option<PathBuf>>;

/// Events sent from the export worker thread to the UI.
pub enum ExportEvent {
    Progress(ExportProgress),
    Done(Vec<ExportOutcome>),
}

/// In-flight batch export state (snapshot of jobs; UI stays interactive).
pub struct ExportState {
    pub total: usize,
    pub done: usize,
    pub current: String,
    pub started: Instant,
    pub out_dir: PathBuf,
    pub indices: Vec<usize>,
    rx: Receiver<ExportEvent>,
}

/// Summary of the last finished batch export.
#[derive(Debug, Clone)]
pub struct ExportSummary {
    pub total: usize,
    pub ok: usize,
    pub failed: usize,
    pub out_dir: PathBuf,
    pub errors: Vec<String>,
    pub elapsed_ms: u128,
}

/// Callback types for injected file/folder pickers (tests replace `rfd`).
pub type PickFilesFn = Box<dyn FnMut() -> Vec<PathBuf>>;
pub type PickFolderFn = Box<dyn FnMut() -> Option<PathBuf>>;

/// Computed layout rects for one frame.
#[derive(Debug, Clone, Copy)]
pub struct Layout {
    pub screen: Rect,
    pub topbar: Rect,
    pub footer: Rect,
    pub stage: Rect,
    pub toolbar: Rect,
    pub strip: Rect,
    pub info: Rect,
    pub cards: [Rect; 3],
    pub left_x: f32,
    pub left_w: f32,
}

// ---------- app ----------

pub struct EsmApp {
    pub theme: ThemeMode,
    pub config: Config,
    pub config_path: PathBuf,
    pub catalog: Catalog,
    pub items: Vec<GalleryItem>,
    pub cur: Option<usize>,
    pub hits: HitMap,
    /// Toast message (auto-expires).
    pub toast: Option<Toast>,
    /// Modal notice (blocks shortcuts while open).
    pub modal: Option<Notice>,
    /// Explanation drawer.
    pub drawer: Option<DrawerKind>,
    pub drawer_scroll: f32,
    /// Device dropdown popup state.
    pub dd_open: bool,
    pub dd_scroll: f32,
    /// Current device search filter text (kept while the popup is open).
    pub dd_search: String,
    /// Previous-frame union rect of trigger + popup (click-outside detection).
    #[allow(dead_code)] // wired in N14
    dd_rect_prev: Rect,
    /// Active inline text edit.
    pub edit: Option<TextEditState>,
    /// Custom-size field text (non-edit display + last attempt).
    pub custom_text: String,
    /// Inline validation hint under the custom-size row.
    pub custom_warn: Option<String>,
    /// Canvas drag anchor (pointer position in output-space units).
    pub drag_last_out: Option<(f64, f64)>,
    /// Horizontal scroll offset of the thumbnail strip.
    pub strip_scroll: f32,
    /// Preview canvas rect recorded for interactions/tests.
    pub canvas_rect: Rect,
    /// Cached preview texture.
    pub preview: Option<PreviewTex>,
    /// Thumbnail textures keyed by item key.
    pub thumb_tex: BTreeMap<String, TextureHandle>,
    /// Injected callbacks (None → use `rfd`).
    pub pick_files: Option<PickFilesFn>,
    pub pick_folder: Option<PickFolderFn>,
    pub pick_save: Option<PickSaveFn>,
    /// Active batch export (None = idle).
    pub export: Option<ExportState>,
    /// Summary of the last finished export.
    pub last_export: Option<ExportSummary>,
    /// Pending geometry write (debounced window size persistence, N16).
    pub geom_dirty_since: Option<Instant>,
    /// Last frame's screen size (physical/logical points) for geometry capture.
    pub last_screen: (f32, f32),
    /// Number of files hovering over the window in the last frame (drag overlay).
    pub drag_hover_count: usize,
}

impl Default for EsmApp {
    fn default() -> Self {
        let catalog = Catalog::builtin();
        let config = Config::default();
        Self::new_headless(PathBuf::new(), catalog, config)
    }
}

impl EsmApp {
    /// Real app entry: loads / migrates config, installs fonts + theme.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let catalog = Catalog::builtin();
        let path = config_store::config_path();
        let (path, config) = Self::load_startup(&path, &config_store::legacy_candidates());
        let _ = crate::fonts::install(&cc.egui_ctx, false);
        let app = Self::new_headless(path, catalog, config);
        theme::apply_theme(&cc.egui_ctx, app.theme);
        app
    }

    /// Load config from `current`, migrating an old-format / legacy-location
    /// file on first run (N16 closure of the N04 migration loop).
    pub fn load_startup(current: &Path, legacy: &[PathBuf]) -> (PathBuf, Config) {
        let config = config_store::load_or_migrate(current, legacy)
            .map(|r| r.config)
            .unwrap_or_default();
        (current.to_path_buf(), config)
    }

    /// Initial window size from saved `geometry` (clamped to the minimum).
    pub fn startup_geometry(cfg: &Config) -> (f32, f32) {
        let (w, h) = esm_core::config::parse_geometry(&cfg.geometry).unwrap_or((1280, 860));
        let w = w.max(esm_core::config::MIN_WIN_W);
        let h = h.max(esm_core::config::MIN_WIN_H);
        (w as f32, h as f32)
    }

    /// Headless/test constructor: explicit config path + config, no disk I/O.
    pub fn new_headless(config_path: PathBuf, catalog: Catalog, config: Config) -> Self {
        let custom_text = config
            .custom
            .map(|(w, h)| format!("{w}x{h}"))
            .unwrap_or_default();
        Self {
            theme: ThemeMode::Light,
            config,
            config_path,
            catalog,
            items: Vec::new(),
            cur: None,
            hits: HitMap::default(),
            toast: None,
            modal: None,
            drawer: None,
            drawer_scroll: 0.0,
            dd_open: false,
            dd_scroll: 0.0,
            dd_search: String::new(),
            dd_rect_prev: Rect::NOTHING,
            edit: None,
            custom_text,
            custom_warn: None,
            drag_last_out: None,
            strip_scroll: 0.0,
            canvas_rect: Rect::NOTHING,
            preview: None,
            thumb_tex: BTreeMap::new(),
            pick_files: None,
            pick_folder: None,
            pick_save: None,
            export: None,
            last_export: None,
            geom_dirty_since: None,
            last_screen: (0.0, 0.0),
            drag_hover_count: 0,
        }
    }

    // ---------- theme / frame driving ----------

    pub fn set_theme(&mut self, ctx: &egui::Context, mode: ThemeMode) {
        self.theme = mode;
        theme::apply_theme(ctx, mode);
    }

    pub fn toggle_theme(&mut self, ctx: &egui::Context) {
        self.set_theme(ctx, self.theme.toggled());
    }

    /// One headless frame (mirrors `GalleryApp::run_frame`).
    pub fn run_frame(&mut self, ctx: &egui::Context, input: egui::RawInput) -> egui::FullOutput {
        let mut out = ctx.run_ui(input, |ui| self.show(ui));
        out.textures_delta.clear();
        out
    }

    pub fn set_notice(&mut self, title: impl Into<String>, lines: Vec<String>) {
        self.modal = Some(Notice {
            title: title.into(),
            lines,
        });
    }

    pub fn show_toast(&mut self, text: impl Into<String>, tone: Tone) {
        self.toast = Some(Toast {
            text: text.into(),
            tone,
            born: Instant::now(),
            dur_s: 2.8,
        });
    }

    pub fn open_drawer(&mut self, kind: DrawerKind) {
        self.drawer = Some(kind);
        self.drawer_scroll = 0.0;
        self.dd_open = false;
        self.edit = None;
    }

    // ---------- derived state ----------

    pub fn out_size(&self) -> (u32, u32) {
        self.config.target_size(&self.catalog)
    }

    pub fn cur_item(&self) -> Option<&GalleryItem> {
        self.cur.and_then(|i| self.items.get(i))
    }

    pub fn cur_item_mut(&mut self) -> Option<&mut GalleryItem> {
        let i = self.cur?;
        self.items.get_mut(i)
    }

    pub fn selected_device(&self) -> Option<&'static Device> {
        self.catalog.device(&self.config.brand, &self.config.model)
    }

    pub fn out_done(&self) -> usize {
        self.items.iter().filter(|it| it.done).count()
    }

    /// Drop bases outside `cur-1..=cur+1` (plan §2.2 memory bound).
    pub fn keep_base_window(&mut self) {
        let Some(cur) = self.cur else { return };
        for (i, it) in self.items.iter_mut().enumerate() {
            let keep = i + 1 >= cur && i <= cur + 1;
            if !keep {
                it.drop_base();
            }
        }
    }

    // ---------- input processing (before painting) ----------

    fn begin_frame(&mut self, ctx: &egui::Context) {
        self.poll_export();
        if self.export.is_some() {
            ctx.request_repaint();
        }
        if let Some(t) = &self.toast {
            if t.born.elapsed().as_secs_f32() > t.dur_s {
                self.toast = None;
            }
        }
        self.handle_dropped_files(ctx);
        self.handle_dropdown_outside(ctx);
        self.handle_edit_events(ctx);
        self.handle_shortcuts(ctx);
        self.handle_canvas_drag(ctx);
        self.handle_canvas_wheel(ctx);
    }

    fn handle_dropdown_outside(&mut self, ctx: &egui::Context) {
        if self.export_blocked() || !self.dd_open || !ctx.input(|i| i.pointer.any_pressed()) {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.interact_pos()) else {
            return;
        };
        if self.dd_rect_prev.width() > 0.0 && !self.dd_rect_prev.contains(pos) {
            self.dd_open = false;
            self.dd_scroll = 0.0;
            self.dd_search.clear();
            if matches!(
                &self.edit,
                Some(TextEditState {
                    target: EditTarget::DeviceSearch,
                    ..
                })
            ) {
                self.edit = None;
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        if self.export_blocked() {
            return;
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        let paths: Vec<PathBuf> = dropped.iter().map(|f| f.path().to_path_buf()).collect();
        let files = Self::expand_dirs(&paths);
        if !files.is_empty() {
            self.add_paths(&files);
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.modal.is_some() {
            let close =
                ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Enter));
            if close {
                self.modal = None;
            }
            return;
        }
        if self.drawer.is_some() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.drawer = None;
            }
            return;
        }
        if self.edit.is_some() {
            return;
        }
        if self.dd_open {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.dd_open = false;
            }
            return;
        }
        let events = ctx.input(|i| i.events.clone());
        let mut open_files = false;
        for ev in &events {
            let egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } = ev
            else {
                continue;
            };
            match key {
                egui::Key::ArrowLeft => self.nudge_cur(-1.0, 0.0, modifiers.shift),
                egui::Key::ArrowRight => self.nudge_cur(1.0, 0.0, modifiers.shift),
                egui::Key::ArrowUp => self.nudge_cur(0.0, -1.0, modifiers.shift),
                egui::Key::ArrowDown => self.nudge_cur(0.0, 1.0, modifiers.shift),
                egui::Key::A if !self.dd_open => self.step_cur(-1),
                egui::Key::D if !self.dd_open => self.step_cur(1),
                egui::Key::Delete => self.remove_cur(),
                egui::Key::O if modifiers.command => open_files = true,
                _ => {}
            }
        }
        if open_files {
            self.on_add_files();
        }
    }

    fn nudge_cur(&mut self, dx: f64, dy: f64, shift: bool) {
        if self.modal.is_some() || self.drawer.is_some() || self.edit.is_some() {
            return;
        }
        let (ow, oh) = self.out_size();
        let step = if shift { 10.0 } else { 1.0 };
        if let Some(it) = self.cur_item_mut() {
            it.nudge(ow, oh, dx * step, dy * step);
        }
    }

    pub fn step_cur(&mut self, d: i64) {
        if self.items.is_empty() || self.export_blocked() {
            return;
        }
        let n = self.items.len() as i64;
        let cur = self.cur.unwrap_or(0) as i64;
        let next = ((cur + d) % n + n) % n;
        self.cur = Some(next as usize);
        self.keep_base_window();
        if let Err(err) = self.ensure_cur_base() {
            self.show_toast(err, Tone::Danger);
        }
        self.ensure_strip_visible();
    }

    fn ensure_strip_visible(&mut self) {
        let Some(i) = self.cur else { return };
        let x = i as f32 * (THUMB_F + THUMB_GAP);
        let view_w = 400.0;
        if x < self.strip_scroll {
            self.strip_scroll = x;
        } else if x + THUMB_F > self.strip_scroll + view_w {
            self.strip_scroll = x + THUMB_F - view_w;
        }
        if self.strip_scroll < 0.0 {
            self.strip_scroll = 0.0;
        }
    }

    // ---------- canvas drag ----------

    fn handle_canvas_drag(&mut self, ctx: &egui::Context) {
        let pointer_pos = ctx.input(|i| i.pointer.interact_pos());
        let down = ctx.input(|i| i.pointer.primary_down());
        let pressed = ctx.input(|i| i.pointer.primary_pressed());
        if !down {
            self.drag_last_out = None;
            return;
        }
        if self.cur.is_none() {
            self.drag_last_out = None;
            return;
        }
        if self.modal.is_some()
            || self.drawer.is_some()
            || self.dd_open
            || self.edit.is_some()
            || self.export_blocked()
        {
            self.drag_last_out = None;
            return;
        }
        let canvas = self.canvas_rect;
        if canvas.width() <= 1.0 || canvas.height() <= 1.0 {
            return;
        }
        let Some(pos) = pointer_pos else {
            return;
        };
        let (ow, oh) = self.out_size();
        let out_pos = (
            (pos.x - canvas.min.x) as f64 * ow as f64 / canvas.width() as f64,
            (pos.y - canvas.min.y) as f64 * oh as f64 / canvas.height() as f64,
        );
        if pressed {
            if canvas.contains(pos) {
                self.drag_last_out = Some(out_pos);
                ctx.set_cursor_icon(CursorIcon::Grabbing);
            }
            return;
        }
        if let Some((lx, ly)) = self.drag_last_out {
            let dx = out_pos.0 - lx;
            let dy = out_pos.1 - ly;
            if dx != 0.0 || dy != 0.0 {
                if let Some(it) = self.cur_item_mut() {
                    it.nudge(ow, oh, dx, dy);
                }
                ctx.set_cursor_icon(CursorIcon::Grabbing);
            }
            self.drag_last_out = Some(out_pos);
        }
    }

    // ---------- export flow (N15) ----------

    pub fn export_blocked(&self) -> bool {
        self.export.is_some()
    }

    pub fn set_pick_save<F: FnMut(&str) -> Option<PathBuf> + 'static>(&mut self, f: F) {
        self.pick_save = Some(Box::new(f));
    }

    /// Default directory for save / batch dialogs (old `_default_dir`).
    pub fn default_save_dir(&self) -> PathBuf {
        let od = self.config.out_dir.trim();
        if !od.is_empty() {
            let p = PathBuf::from(od);
            if p.is_dir() {
                return p;
            }
        }
        if let Some(it) = self.cur_item() {
            if let Some(parent) = it.path.parent() {
                if parent.is_dir() {
                    return parent.to_path_buf();
                }
            }
        }
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }

    /// Build an `ExportJob` for item `idx` (uses the live config).
    pub fn make_job(&self, idx: usize, out_dir: &std::path::Path) -> ExportJob {
        let (ow, oh) = self.out_size();
        let it = &self.items[idx];
        ExportJob {
            source: it.path.clone(),
            name: it.name.clone(),
            out_dir: out_dir.to_path_buf(),
            ow,
            oh,
            zoom: it.zoom,
            tx: it.tx,
            ty: it.ty,
            expand: self.config.expand,
            tone: self.config.tone,
            gray: self.config.gray,
        }
    }

    /// Drain progress / completion events from the export thread.
    pub fn poll_export(&mut self) {
        let Some(mut st) = self.export.take() else {
            return;
        };
        let mut finished: Option<Vec<ExportOutcome>> = None;
        loop {
            match st.rx.try_recv() {
                Ok(ExportEvent::Progress(p)) => {
                    st.done = p.done.min(st.total);
                    if let Some(&item_idx) = st.indices.get(p.index) {
                        if let Some(it) = self.items.get(item_idx) {
                            st.current = it.name.clone();
                        }
                    }
                }
                Ok(ExportEvent::Done(outcomes)) => {
                    finished = Some(outcomes);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = Some(Vec::new());
                    break;
                }
            }
        }
        let Some(outcomes) = finished else {
            self.export = Some(st);
            return;
        };
        let mut ok = 0usize;
        let mut errors: Vec<String> = Vec::new();
        for o in &outcomes {
            if let Some(&item_idx) = st.indices.get(o.index) {
                match &o.result {
                    Ok(()) => {
                        if let Some(it) = self.items.get_mut(item_idx) {
                            it.done = true;
                        }
                        ok += 1;
                    }
                    Err(_) => {
                        if let Some(line) = o.error_line() {
                            errors.push(line);
                        }
                    }
                }
            }
        }
        let total = st.total.max(outcomes.len());
        let failed = total.saturating_sub(ok);
        let summary = ExportSummary {
            total,
            ok,
            failed,
            out_dir: st.out_dir.clone(),
            errors: errors.clone(),
            elapsed_ms: st.started.elapsed().as_millis(),
        };
        let mut lines = vec![
            format!("成功 {ok} 张，失败 {failed} 张。"),
            format!("输出目录：{}", summary.out_dir.display()),
        ];
        if !errors.is_empty() {
            lines.push(String::new());
            lines.push("失败明细：".to_owned());
            for l in errors.iter().take(6) {
                lines.push(l.clone());
            }
            if errors.len() > 6 {
                lines.push(format!("……共 {} 项失败", errors.len()));
            }
        }
        self.last_export = Some(summary);
        self.export = None;
        self.set_notice("导出完成", lines);
    }

    /// Start a batch export of every item into `out_dir` (worker thread).
    pub fn start_batch_export(&mut self, out_dir: PathBuf) {
        if self.export.is_some() || self.items.is_empty() {
            return;
        }
        let fmt = OutputFormat::from_config(&self.config.fmt);
        let indices: Vec<usize> = (0..self.items.len()).collect();
        let jobs: Vec<ExportJob> = indices
            .iter()
            .map(|&i| self.make_job(i, &out_dir))
            .collect();
        let total = jobs.len();
        let (tx, rx) = std::sync::mpsc::channel::<ExportEvent>();
        let tx_worker = tx.clone();
        let jobs_worker = jobs.clone();
        let started = Instant::now();
        let spawned = std::thread::Builder::new()
            .name("esm-export-ui".to_owned())
            .spawn(move || {
                let outcomes = export_batch(&jobs_worker, fmt, move |p| {
                    let _ = tx_worker.send(ExportEvent::Progress(p));
                });
                let _ = tx.send(ExportEvent::Done(outcomes));
            });
        if spawned.is_err() {
            // Extremely unlikely: fall back to a synchronous batch and deliver
            // the outcomes through a pre-filled channel on the next poll.
            let outcomes = export_batch(&jobs, fmt, |_| {});
            let (tx2, rx2) = std::sync::mpsc::channel();
            let _ = tx2.send(ExportEvent::Done(outcomes));
            self.export = Some(ExportState {
                total,
                done: 0,
                current: String::new(),
                started,
                out_dir,
                indices,
                rx: rx2,
            });
            return;
        }
        self.export = Some(ExportState {
            total,
            done: 0,
            current: String::new(),
            started,
            out_dir,
            indices,
            rx,
        });
        self.dd_open = false;
        if matches!(
            &self.edit,
            Some(TextEditState {
                target: EditTarget::DeviceSearch,
                ..
            })
        ) {
            self.edit = None;
        }
    }

    // ---------- geometry persistence (N16) ----------

    fn tick_geometry(&mut self, size: Vec2) {
        if size.x < 100.0 || size.y < 100.0 {
            return;
        }
        let w = size.x.round().max(1.0) as u32;
        let h = size.y.round().max(1.0) as u32;
        self.last_screen = (size.x, size.y);
        let geo = esm_core::config::normalize_geometry(&format!("{w}x{h}"));
        if geo != self.config.geometry {
            self.config.geometry = geo;
            self.geom_dirty_since = Some(Instant::now());
        } else if let Some(t) = self.geom_dirty_since {
            if t.elapsed().as_millis() >= 350 {
                self.geom_dirty_since = None;
                self.persist_config();
            }
        }
    }

    /// Flush pending geometry (called on exit / tests).
    pub fn flush_pending_config(&mut self) {
        if self.geom_dirty_since.take().is_some() {
            self.persist_config();
        }
    }

    // ---------- canvas wheel zoom (N13) ----------

    fn handle_canvas_wheel(&mut self, ctx: &egui::Context) {
        if self.modal.is_some()
            || self.drawer.is_some()
            || self.dd_open
            || self.edit.is_some()
            || self.export_blocked()
        {
            return;
        }
        let dy = Self::wheel_dy(ctx);
        if dy == 0.0 || self.cur.is_none() {
            return;
        }
        let canvas = self.canvas_rect;
        if canvas.width() <= 1.0 || canvas.height() <= 1.0 {
            return;
        }
        let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) else {
            return;
        };
        if !canvas.contains(pos) {
            return;
        }
        let (ow, oh) = self.out_size();
        let ax = (pos.x - canvas.min.x) as f64 * ow as f64 / canvas.width() as f64;
        let ay = (pos.y - canvas.min.y) as f64 * oh as f64 / canvas.height() as f64;
        let steps = if dy.abs() >= 1.0 { dy.signum() } else { dy };
        if let Some(it) = self.cur_item_mut() {
            let nxt = it.zoom * 1.1_f64.powf(steps as f64);
            it.zoom_to(ow, oh, nxt, ax, ay);
        }
    }

    // ---------- size changes / composition helpers (N13/N14) ----------

    /// Reframe every item after the output size changed (`_after_size_change`).
    pub fn after_size_change(&mut self, old: (u32, u32)) {
        let new = self.out_size();
        if old != new {
            for it in self.items.iter_mut() {
                it.reframe(old, new);
            }
        }
    }

    /// Apply a custom size (validated 100–8000). Returns false and sets the
    /// inline warning when the text is invalid.
    pub fn apply_custom_size_text(&mut self, text: &str) -> bool {
        if self.export_blocked() {
            return false;
        }
        match esm_core::catalog::parse_custom_size(text) {
            Some((w, h)) => {
                let old = self.out_size();
                self.config.custom = Some((w, h));
                self.custom_text = format!("{w}x{h}");
                self.custom_warn = None;
                self.after_size_change(old);
                self.persist_config();
                true
            }
            None => {
                self.custom_warn =
                    Some("尺寸请写成「宽x高」，例如 1264x1680（100–8000）".to_owned());
                false
            }
        }
    }

    /// Low-resolution hint shown under the custom row (old `_refresh_size_label`).
    pub fn low_res_hint(&self) -> Option<String> {
        if let Some(warn) = &self.custom_warn {
            return Some(warn.clone());
        }
        if self.config.custom.is_some() {
            let (ow, oh) = self.out_size();
            if (ow as u64) * (oh as u64) < 600 * 800 {
                return Some("该分辨率偏小，屏保会被放大，建议先确认设备实际像素".to_owned());
            }
        }
        None
    }

    // ---------- preview texture (N13) ----------

    /// Render (or reuse) the preview texture for the current item.
    pub fn ensure_preview(&mut self, ctx: &egui::Context) -> bool {
        let Some(cur) = self.cur else { return false };
        if cur >= self.items.len() {
            return false;
        }
        let (ow, oh) = self.out_size();
        let key = {
            let it = &self.items[cur];
            format!(
                "{}|{}x{}|{:.6}|{:.6}|{:.6}|{}|{}|{}|{}",
                it.key,
                ow,
                oh,
                it.zoom,
                it.tx,
                it.ty,
                self.config.expand,
                self.config.tone,
                self.config.gray,
                it.iw
            )
        };
        if let Some(p) = &self.preview {
            if p.key == key {
                return true;
            }
        }
        if self.items[cur].base.is_none() {
            if let Err(err) = model::reload_base(&mut self.items[cur]) {
                self.show_toast(format!("预览失败：{err}"), Tone::Danger);
                return false;
            }
        }
        let (base_rgb, lo, hi) = {
            let base = self.items[cur].base.as_ref().expect("base loaded above");
            (&base.rgb, base.lo, base.hi)
        };
        let lut = build_lut(lo, hi, self.config.expand, self.config.tone);
        let k = (PREVIEW_MAX_SIDE / f64::from(ow.max(oh))).min(1.0);
        let pw = ((f64::from(ow) * k).round() as u32).max(1);
        let ph = ((f64::from(oh) * k).round() as u32).max(1);
        let (zoom, tx, ty) = {
            let it = &self.items[cur];
            (it.zoom, it.tx * k, it.ty * k)
        };
        let params = RenderParams {
            ow: pw,
            oh: ph,
            zoom,
            tx,
            ty,
            gray: self.config.gray,
            lut,
        };
        let rendered = render_from_rgb(base_rgb, &params);
        let color = match rendered {
            RenderedImage::Gray(g) => {
                egui::ColorImage::from_gray([g.width() as usize, g.height() as usize], g.as_raw())
            }
            RenderedImage::Rgb(r) => {
                egui::ColorImage::from_rgb([r.width() as usize, r.height() as usize], r.as_raw())
            }
        };
        let tex = ctx.load_texture("esm-preview", color, TextureOptions::LINEAR);
        self.preview = Some(PreviewTex {
            key,
            tex,
            w: pw,
            h: ph,
        });
        true
    }

    // ---------- gallery operations (N12) ----------

    pub fn set_pick_files<F: FnMut() -> Vec<PathBuf> + 'static>(&mut self, f: F) {
        self.pick_files = Some(Box::new(f));
    }

    pub fn set_pick_folder<F: FnMut() -> Option<PathBuf> + 'static>(&mut self, f: F) {
        self.pick_folder = Some(Box::new(f));
    }

    /// Add paths (files; directories are expanded one level like old `_on_drop`).
    pub fn add_paths(&mut self, paths: &[PathBuf]) -> InsertOutcome {
        let (ow, oh) = self.out_size();
        let existing: std::collections::BTreeSet<String> =
            self.items.iter().map(|it| it.key.clone()).collect();
        let (mut new_items, outcome) = model::build_items(paths, &existing, ow, oh);
        let was_empty = self.items.is_empty();
        if !new_items.is_empty() {
            for it in new_items.iter_mut().skip(1) {
                it.drop_base();
            }
            self.items.append(&mut new_items);
            if was_empty {
                self.cur = Some(0);
            }
            self.keep_base_window();
            if let Err(err) = self.ensure_cur_base() {
                self.show_toast(err, Tone::Danger);
            }
            self.ensure_strip_visible();
        }
        if !outcome.failed.is_empty() {
            let lines: Vec<String> = outcome
                .failed
                .iter()
                .map(|(name, err)| format!("{name}：{err}"))
                .collect();
            self.set_notice("以下文件打不开", lines);
        } else if outcome.added > 0 {
            let msg = if outcome.skipped_dupes > 0 {
                format!(
                    "已添加 {} 张（跳过重复 {} 张）",
                    outcome.added, outcome.skipped_dupes
                )
            } else {
                format!("已添加 {} 张图片", outcome.added)
            };
            self.show_toast(msg, Tone::Success);
        }
        outcome
    }

    /// Expand CLI / dropped inputs: directories contribute their immediate
    /// image files (one level, sorted), files pass through unchanged.
    pub fn expand_dirs(paths: &[PathBuf]) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for p in paths {
            if p.is_dir() {
                if let Ok(entries) = std::fs::read_dir(p) {
                    let mut files: Vec<PathBuf> = entries
                        .filter_map(|e| e.ok().map(|e| e.path()))
                        .filter(|q| q.is_file())
                        .collect();
                    files.sort();
                    out.extend(files);
                }
            } else {
                out.push(p.clone());
            }
        }
        out
    }

    /// Startup positional arguments (files and/or folders).
    pub fn open_startup_paths(&mut self, paths: &[PathBuf]) -> InsertOutcome {
        let expanded = Self::expand_dirs(paths);
        if expanded.is_empty() {
            return InsertOutcome::default();
        }
        self.add_paths(&expanded)
    }

    pub fn on_add_files(&mut self) {
        if self.export_blocked() {
            return;
        }
        let paths = match &mut self.pick_files {
            Some(f) => f(),
            None => rfd::FileDialog::new()
                .add_filter(
                    "图片",
                    &[
                        "png", "jpg", "jpeg", "jfif", "webp", "bmp", "tif", "tiff", "gif",
                    ],
                )
                .add_filter("所有文件", &["*"])
                .pick_files()
                .unwrap_or_default(),
        };
        if !paths.is_empty() {
            self.add_paths(&paths);
        }
    }

    pub fn on_add_folder(&mut self) {
        if self.export_blocked() {
            return;
        }
        let dir = match &mut self.pick_folder {
            Some(f) => f(),
            None => rfd::FileDialog::new().pick_folder(),
        };
        let Some(dir) = dir else { return };
        match std::fs::read_dir(&dir) {
            Ok(entries) => {
                let mut files: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.is_file())
                    .collect();
                files.sort();
                if files.is_empty() {
                    self.show_toast("该文件夹里没有图片", Tone::Warning);
                } else {
                    self.add_paths(&files);
                }
            }
            Err(err) => self.set_notice("读取目录失败", vec![format!("{dir:?}：{err}")]),
        }
    }

    pub fn remove_cur(&mut self) {
        if self.edit.is_some() || self.modal.is_some() || self.export_blocked() {
            return;
        }
        let Some(cur) = self.cur else { return };
        if cur >= self.items.len() {
            return;
        }
        self.items.remove(cur);
        if self.items.is_empty() {
            self.cur = None;
        } else if cur >= self.items.len() {
            self.cur = Some(self.items.len() - 1);
        }
        self.keep_base_window();
        if self.cur.is_some() {
            if let Err(err) = self.ensure_cur_base() {
                self.show_toast(err, Tone::Danger);
            }
        }
        self.ensure_strip_visible();
    }

    fn handle_edit_events(&mut self, ctx: &egui::Context) {
        if self.export_blocked() {
            return;
        }
        let Some(mut edit) = self.edit.clone() else {
            return;
        };
        let mut commit = false;
        let mut cancel = false;
        for ev in ctx.input(|i| i.events.clone()) {
            match ev {
                egui::Event::Text(t) => {
                    for ch in t.chars() {
                        match edit.target {
                            EditTarget::CustomSize => {
                                if (ch.is_ascii_digit()
                                    || matches!(ch, 'x' | 'X' | '×' | '*' | ' '))
                                    && edit.buf.len() < 16
                                {
                                    edit.buf.push(ch);
                                }
                            }
                            EditTarget::DeviceSearch => {
                                if !ch.is_control() && edit.buf.chars().count() < 40 {
                                    edit.buf.push(ch);
                                }
                            }
                        }
                    }
                }
                egui::Event::Key {
                    key: egui::Key::Backspace,
                    pressed: true,
                    ..
                } => {
                    edit.buf.pop();
                }
                egui::Event::Key {
                    key: egui::Key::Enter,
                    pressed: true,
                    ..
                } => commit = true,
                egui::Event::Key {
                    key: egui::Key::Escape,
                    pressed: true,
                    ..
                } => cancel = true,
                _ => {}
            }
        }
        if cancel {
            match edit.target {
                EditTarget::DeviceSearch => {
                    self.dd_open = false;
                    self.dd_scroll = 0.0;
                    self.dd_search.clear();
                }
                EditTarget::CustomSize => {
                    let cur = self
                        .config
                        .custom
                        .map(|(w, h)| format!("{w}x{h}"))
                        .unwrap_or_default();
                    self.custom_text = cur;
                }
            }
            self.edit = None;
            return;
        }
        if edit.target == EditTarget::CustomSize {
            self.custom_text = edit.buf.clone();
        } else {
            self.dd_search = edit.buf.clone();
        }
        if !commit {
            let pressed = ctx.input(|i| i.pointer.any_pressed());
            if pressed {
                let pos = ctx.input(|i| i.pointer.interact_pos());
                let id = match edit.target {
                    EditTarget::DeviceSearch => "dd.search",
                    EditTarget::CustomSize => "custom.input",
                };
                let inside = pos
                    .zip(self.hits.rect(id))
                    .map(|(p, r)| r.expand(3.0).contains(p))
                    .unwrap_or(false);
                let apply_clicked = edit.target == EditTarget::CustomSize
                    && pos
                        .zip(self.hits.rect("custom.apply"))
                        .map(|(p, r)| r.expand(3.0).contains(p))
                        .unwrap_or(false);
                if !inside && !apply_clicked {
                    commit = true;
                }
            }
        }
        if commit {
            match edit.target {
                EditTarget::DeviceSearch => {
                    self.dd_search = edit.buf.clone();
                    self.edit = None;
                }
                EditTarget::CustomSize => {
                    let txt = edit.buf.clone();
                    let pressed = ctx.input(|i| i.pointer.any_pressed());
                    if self.apply_custom_size_text(&txt) {
                        self.edit = None;
                    } else if pressed {
                        // Blur with invalid text: keep the warning, revert display.
                        let cur = self
                            .config
                            .custom
                            .map(|(w, h)| format!("{w}x{h}"))
                            .unwrap_or_default();
                        self.custom_text = cur;
                        self.edit = None;
                    } else {
                        // Enter on invalid input: stay editing so it can be fixed.
                        self.edit = Some(edit);
                    }
                }
            }
            return;
        }
        self.edit = Some(edit);
    }

    // ---------- config mutation + persistence (N14) ----------

    pub fn persist_config(&self) {
        if self.config_path.as_os_str().is_empty() {
            return;
        }
        let _ = config_store::save_config(&self.config_path, &self.config);
    }

    pub fn select_device(&mut self, brand: &str, model: &str) {
        if self.export_blocked() {
            return;
        }
        let old = self.out_size();
        self.config.brand = brand.to_owned();
        self.config.model = self.catalog.canonical_model(brand, model);
        self.config.custom = None;
        self.custom_text.clear();
        self.custom_warn = None;
        if matches!(
            &self.edit,
            Some(TextEditState {
                target: EditTarget::CustomSize,
                ..
            })
        ) {
            self.edit = None;
        }
        self.after_size_change(old);
        self.dd_open = false;
        self.dd_scroll = 0.0;
        self.dd_search.clear();
        if matches!(
            &self.edit,
            Some(TextEditState {
                target: EditTarget::DeviceSearch,
                ..
            })
        ) {
            self.edit = None;
        }
        self.persist_config();
    }

    pub fn set_orient(&mut self, orient: &str) {
        if self.export_blocked() || self.config.custom.is_some() {
            return;
        }
        if orient != ORIENT_PORTRAIT && orient != ORIENT_LANDSCAPE {
            return;
        }
        if self.config.orient == orient {
            return;
        }
        let old = self.out_size();
        self.config.orient = orient.to_owned();
        self.after_size_change(old);
        self.persist_config();
    }

    pub fn on_pick_out_dir(&mut self) {
        if self.export_blocked() {
            return;
        }
        let dir = match &mut self.pick_folder {
            Some(f) => f(),
            None => rfd::FileDialog::new().pick_folder(),
        };
        if let Some(d) = dir {
            self.config.out_dir = d.to_string_lossy().into_owned();
            self.persist_config();
        }
    }

    pub fn set_format(&mut self, fmt: &str) {
        if self.export_blocked() {
            return;
        }
        let next = if fmt == config::FORMAT_JPG {
            config::FORMAT_JPG
        } else {
            config::FORMAT_PNG
        };
        if self.config.fmt != next {
            self.config.fmt = next.to_owned();
            self.persist_config();
        }
    }
    pub fn ensure_cur_base(&mut self) -> Result<(), String> {
        let Some(i) = self.cur else { return Ok(()) };
        let mut loaded = false;
        if let Some(it) = self.items.get_mut(i) {
            if it.base.is_none() {
                model::reload_base(it)?;
                loaded = true;
            }
        }
        if loaded {
            let (ow, oh) = self.out_size();
            if let Some(it) = self.items.get_mut(i) {
                it.clamp(ow, oh);
            }
        }
        Ok(())
    }

    /// Sum of mouse-wheel deltas (positive = wheel up) in this frame's events.
    pub fn wheel_dy(ctx: &egui::Context) -> f32 {
        let mut dy = 0.0f32;
        ctx.input(|i| {
            for ev in &i.events {
                if let egui::Event::MouseWheel { delta, .. } = ev {
                    dy += delta.y;
                }
            }
        });
        dy
    }

    // ---------- layout ----------

    pub fn compute_layout(&self, screen: Rect) -> Layout {
        let topbar = Rect::from_min_size(
            Pos2::new(screen.min.x + PAD_X, screen.min.y + TOP_Y),
            Vec2::new((screen.width() - PAD_X * 2.0).max(10.0), TOP_H),
        );
        let footer = Rect::from_min_size(
            Pos2::new(screen.min.x + PAD_X, screen.max.y - TOP_Y - FOOT_H),
            Vec2::new((screen.width() - PAD_X * 2.0).max(10.0), FOOT_H),
        );
        let content_top = topbar.max.y + GAP;
        let content_bottom = footer.min.y - GAP;
        let inspector_x = screen.max.x - PAD_X - INSPECTOR_W;
        let left_x = screen.min.x + PAD_X;
        let left_w = (inspector_x - COL_GAP - left_x).max(80.0);

        let info = Rect::from_min_size(
            Pos2::new(left_x, content_bottom - INFO_H),
            Vec2::new(left_w, INFO_H),
        );
        let strip = Rect::from_min_size(
            Pos2::new(left_x, info.min.y - 8.0 - STRIP_H),
            Vec2::new(left_w, STRIP_H),
        );
        let toolbar = Rect::from_min_size(
            Pos2::new(left_x, strip.min.y - 8.0 - TOOLBAR_H),
            Vec2::new(left_w, TOOLBAR_H),
        );
        let stage = Rect::from_min_max(
            Pos2::new(left_x, content_top),
            Pos2::new(
                left_x + left_w,
                (toolbar.min.y - 12.0).max(content_top + 60.0),
            ),
        );

        let card1 = Rect::from_min_size(
            Pos2::new(inspector_x, content_top),
            Vec2::new(INSPECTOR_W, CARD1_H),
        );
        let card2 = Rect::from_min_size(
            Pos2::new(inspector_x, card1.max.y + CARD_GAP),
            Vec2::new(INSPECTOR_W, CARD2_H),
        );
        let card3 = Rect::from_min_max(
            Pos2::new(inspector_x, card2.max.y + CARD_GAP),
            Pos2::new(
                inspector_x + INSPECTOR_W,
                content_bottom.max(card2.max.y + CARD_GAP + 196.0),
            ),
        );
        Layout {
            screen,
            topbar,
            footer,
            stage,
            toolbar,
            strip,
            info,
            cards: [card1, card2, card3],
            left_x,
            left_w,
        }
    }

    // ---------- show ----------

    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let screen = ui.max_rect();
        let painter = ui.painter().clone();
        self.begin_frame(&ctx);
        self.tick_geometry(screen.size());
        self.drive_entry_animations(&ctx);
        self.hits.clear();
        let hovered_files = ctx.input(|i| i.raw.hovered_files.clone());
        self.drag_hover_count = hovered_files.len();

        let layout = self.compute_layout(screen);
        let mut t = theme::tokens(self.theme);
        theme::paint_backdrop(&painter, screen, &t);

        if self.draw_topbar(ui, &painter, &t, layout.topbar) {
            t = theme::tokens(self.theme);
            ctx.request_repaint();
        }
        self.draw_stage(ui, &painter, &t, layout.stage);
        self.draw_toolbar(ui, &painter, &t, layout.toolbar);
        self.draw_strip(ui, &painter, &t, layout.strip);
        self.draw_info(&painter, &t, layout.info);
        self.draw_card_device(ui, &painter, &t, layout.cards[0]);
        self.draw_card_crop(ui, &painter, &t, layout.cards[1]);
        self.draw_card_output(ui, &painter, &t, layout.cards[2]);
        self.draw_footer(&painter, &t, layout.footer);

        if self.dd_open {
            self.draw_device_popup(ui, &painter, &t, layout);
        }
        if self.drawer.is_some() {
            self.draw_drawer(ui, &painter, &t, layout);
        }
        if self.modal.is_some() {
            self.draw_modal(ui, &painter, &t, screen);
        }
        if self.export.is_some() {
            self.draw_export_overlay(ui, &painter, &t, screen);
        }
        self.draw_toast(&painter, &t, layout);
        if !hovered_files.is_empty() && self.export.is_none() {
            self.draw_drag_overlay(&ctx, &painter, &t, screen, &hovered_files);
        }
    }

    /// Feed every overlay entry animation on *every* frame, open or closed.
    ///
    /// `Context::animate_bool_with_time` snaps to the target the first time an
    /// id is seen and only advances while it is called: if the overlay only
    /// calls it while visible, the first open is instant and closing (which
    /// stops the call) leaves the value at 1.0, so re-opening never animates.
    /// Driving the ids here from the state flags keeps the stored values
    /// tracking open/closed so the slide/fade actually plays.
    fn drive_entry_animations(&self, ctx: &egui::Context) {
        ctx.animate_bool_with_time(egui::Id::unique("esm.dd.pop"), self.dd_open, 0.14);
        ctx.animate_bool_with_time(egui::Id::unique("esm.drawer"), self.drawer.is_some(), 0.16);
        ctx.animate_bool_with_time(egui::Id::unique("esm.modal"), self.modal.is_some(), 0.16);
        ctx.animate_bool_with_time(egui::Id::unique("esm.toast"), self.toast.is_some(), 0.16);
    }

    /// Full-window hint shown while files are being dragged over the window.
    fn draw_drag_overlay(
        &self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        t: &Tokens,
        screen: Rect,
        files: &[egui::HoveredFile],
    ) {
        painter.rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(96));
        let rect = Rect::from_center_size(
            screen.center(),
            Vec2::new(460.0_f32.min(screen.width() - 80.0), 214.0),
        );
        painter.add(t.shadow.as_shape(rect, CornerRadius::same(22)));
        painter.rect_filled(rect, CornerRadius::same(22), t.glass_strong);
        painter.rect_stroke(
            rect,
            CornerRadius::same(22),
            Stroke::new(2.0, t.accent),
            StrokeKind::Inside,
        );
        let c = rect.center();
        painter.circle_filled(Pos2::new(c.x, rect.min.y + 66.0), 32.0, t.accent_soft);
        widgets::draw_icon(
            painter,
            Icon::Plus,
            Pos2::new(c.x, rect.min.y + 66.0),
            30.0,
            t.accent,
        );
        painter.text(
            Pos2::new(c.x, rect.min.y + 122.0),
            Align2::CENTER_CENTER,
            "松开鼠标，把图片加入图库",
            widgets::bold(18.0),
            t.text_primary,
        );
        let names: Vec<String> = files
            .iter()
            .filter_map(|f| f.path.as_ref())
            .filter_map(|p| p.file_name().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        let sub = if names.is_empty() {
            format!(
                "{} 个文件 · 支持 PNG / JPG / WebP / BMP / GIF / TIFF",
                files.len()
            )
        } else {
            let first = &names[0];
            if names.len() > 1 {
                format!(
                    "{first} 等 {} 个文件 · 支持拖入文件夹（取一层）",
                    names.len()
                )
            } else {
                format!("{first} · 支持 PNG / JPG / WebP / BMP / GIF / TIFF")
            }
        };
        painter.text(
            Pos2::new(c.x, rect.min.y + 152.0),
            Align2::CENTER_CENTER,
            widgets::fit_text(ctx, &sub, 12.5, rect.width() - 44.0),
            widgets::font(12.5),
            t.text_secondary,
        );
    }

    // ---------- topbar ----------

    fn draw_topbar(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect) -> bool {
        let ctx = ui.ctx().clone();
        let pill = CornerRadius::same(28);
        painter.add(t.shadow.as_shape(rect, pill));
        painter.rect_filled(rect, pill, t.glass_strong);
        painter.rect_stroke(
            rect,
            pill,
            Stroke::new(1.0, t.glass_stroke),
            StrokeKind::Inside,
        );
        let cy = rect.center().y;

        let mut toggled = false;
        let theme_rect =
            Rect::from_center_size(Pos2::new(rect.max.x - 28.0, cy), Vec2::new(36.0, 36.0));
        let (icon, tip) = match self.theme {
            ThemeMode::Light => (Icon::Moon, "切换到深色"),
            ThemeMode::Dark => (Icon::Sun, "切换到浅色"),
        };
        if widgets::circle_icon_button(
            ui,
            painter,
            t,
            &mut self.hits,
            "topbar.theme",
            theme_rect,
            icon,
            Some(tip),
            true,
        ) {
            self.toggle_theme(&ctx);
            toggled = true;
        }

        let mark = Rect::from_min_size(
            Pos2::new(rect.min.x + 12.0, cy - 18.0),
            Vec2::new(36.0, 36.0),
        );
        painter.add(t.shadow.as_shape(mark, CornerRadius::same(12)));
        painter.rect_filled(mark, CornerRadius::same(12), t.accent);
        widgets::draw_icon(painter, Icon::Book, mark.center(), 20.0, Color32::WHITE);

        let title = esm_core::APP_NAME;
        let title_x = mark.max.x + 10.0;
        painter.text(
            Pos2::new(title_x, cy),
            Align2::LEFT_CENTER,
            title,
            widgets::bold(20.0),
            t.text_primary,
        );
        let title_w = widgets::text_width(&ctx, title, 20.0);
        let ver_text = format!("v{}", esm_core::APP_VERSION);
        let ver_w = widgets::text_width(&ctx, &ver_text, 10.0) + 14.0;
        let ver_rect = Rect::from_min_size(
            Pos2::new(title_x + title_w + 8.0, cy - 9.0),
            Vec2::new(ver_w, 18.0),
        );
        painter.rect_filled(ver_rect, CornerRadius::same(255), t.accent_soft);
        painter.text(
            ver_rect.center(),
            Align2::CENTER_CENTER,
            &ver_text,
            widgets::font(10.0),
            t.accent,
        );

        let has_items = !self.items.is_empty();
        let busy = self.export_blocked();
        let export_rect = Rect::from_center_size(
            Pos2::new(theme_rect.min.x - 14.0 - 52.0, cy),
            Vec2::new(104.0, 34.0),
        );
        let save_rect = Rect::from_center_size(
            Pos2::new(export_rect.min.x - 10.0 - 44.0, cy),
            Vec2::new(88.0, 34.0),
        );
        let save_tip = if has_items {
            "把当前这张导出到输出目录"
        } else {
            "先添加图片"
        };
        let export_tip = if has_items {
            "按当前设置导出全部图片"
        } else {
            "先添加图片"
        };
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            save_rect,
            PillSpec {
                id: "topbar.save_one",
                label: "保存这张",
                kind: PillKind::Ghost,
                enabled: has_items && !busy,
                tooltip: Some(save_tip),
            },
        ) {
            self.on_save_one();
        }
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            export_rect,
            PillSpec {
                id: "topbar.export_all",
                label: "导出全部",
                kind: PillKind::Primary,
                enabled: has_items && !busy,
                tooltip: Some(export_tip),
            },
        ) {
            self.on_export_all();
        }
        toggled
    }

    // ---------- stage ----------

    fn draw_stage(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect) {
        widgets::glass_card(painter, rect, t, false);
        if self.items.is_empty() {
            self.canvas_rect = Rect::NOTHING;
            self.draw_empty_stage(ui.ctx(), painter, t, rect);
            return;
        }
        let ctx = ui.ctx().clone();
        let (ow, oh) = self.out_size();
        let pad_x = 26.0_f32.min(rect.width() * 0.06);
        let pad_y = 22.0_f32.min(rect.height() * 0.06);
        let avail = Rect::from_min_max(
            Pos2::new(rect.min.x + pad_x, rect.min.y + pad_y),
            Pos2::new(rect.max.x - pad_x, rect.max.y - pad_y),
        );
        let (cw, ch) = model::fit_canvas(ow, oh, avail.width(), avail.height());
        let canvas = Rect::from_center_size(avail.center(), Vec2::new(cw.max(40.0), ch.max(40.0)));
        self.canvas_rect = canvas;
        // Soft drop shadow + rounded frame behind the preview.
        let radius = CornerRadius::same(10);
        painter.add(
            egui::Shadow {
                offset: [0, 8],
                blur: 22,
                spread: 0,
                color: Color32::from_black_alpha(if t.mode == ThemeMode::Dark { 90 } else { 46 }),
            }
            .as_shape(canvas, radius),
        );
        painter.rect_filled(canvas, radius, t.neutral_soft);
        if self.ensure_preview(&ctx) {
            if let Some(p) = &self.preview {
                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                painter.image(p.tex.id(), canvas, uv, Color32::WHITE);
            }
        }
        painter.rect_stroke(
            canvas,
            radius,
            Stroke::new(1.0, t.glass_stroke),
            StrokeKind::Inside,
        );
        // Grab cursor hint while hovering the canvas.
        if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
            if canvas.contains(pos) {
                ctx.set_cursor_icon(if ctx.input(|i| i.pointer.primary_down()) {
                    CursorIcon::Grabbing
                } else {
                    CursorIcon::Grab
                });
            }
        }
    }
    fn draw_empty_stage(
        &self,
        ctx: &egui::Context,
        painter: &egui::Painter,
        t: &Tokens,
        rect: Rect,
    ) {
        let c = rect.center();
        let ring = Rect::from_center_size(Pos2::new(c.x, c.y - 34.0), Vec2::new(76.0, 76.0));
        painter.circle_filled(ring.center(), 38.0, t.accent_soft);
        widgets::draw_icon(painter, Icon::Book, ring.center(), 34.0, t.accent);
        let head = "把图片拖进窗口，或点「添加图片」";
        painter.text(
            Pos2::new(c.x, c.y + 36.0),
            Align2::CENTER_CENTER,
            widgets::fit_text(ctx, head, 17.0, rect.width() - 40.0),
            widgets::bold(17.0),
            t.text_primary,
        );
        let sub = "支持 PNG / JPG / WebP / BMP / GIF / TIFF · 全程本地处理，不上传";
        painter.text(
            Pos2::new(c.x, c.y + 64.0),
            Align2::CENTER_CENTER,
            widgets::fit_text(ctx, sub, 12.5, rect.width() - 40.0),
            widgets::font(12.5),
            t.text_secondary,
        );
        let hint = "拖入后可拖动平移 · 滚轮缩放 · 方向键微调 1px（Shift 10px）· A/D 切换";
        painter.text(
            Pos2::new(c.x, c.y + 88.0),
            Align2::CENTER_CENTER,
            widgets::fit_text(ctx, hint, 11.5, rect.width() - 40.0),
            widgets::font(11.5),
            t.text_muted,
        );
    }

    // ---------- toolbar (add files / folder / remove + count) ----------

    fn draw_toolbar(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect) {
        let has_items = !self.items.is_empty();
        let interactive = !self.export_blocked();
        let add_rect = Rect::from_min_size(rect.min, Vec2::new(104.0, 34.0));
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            add_rect,
            PillSpec {
                id: "toolbar.add_files",
                label: "＋ 添加图片",
                kind: PillKind::Primary,
                enabled: interactive,
                tooltip: Some("选择图片（Ctrl+O；也可以直接把图片拖进窗口）"),
            },
        ) {
            self.on_add_files();
        }
        let folder_rect = Rect::from_min_size(
            Pos2::new(add_rect.max.x + 8.0, rect.min.y),
            Vec2::new(96.0, 34.0),
        );
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            folder_rect,
            PillSpec {
                id: "toolbar.add_folder",
                label: "添加文件夹",
                kind: PillKind::Ghost,
                enabled: interactive,
                tooltip: Some("把文件夹这一层的图片全部加入"),
            },
        ) {
            self.on_add_folder();
        }
        let remove_rect = Rect::from_min_size(
            Pos2::new(folder_rect.max.x + 8.0, rect.min.y),
            Vec2::new(88.0, 34.0),
        );
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            remove_rect,
            PillSpec {
                id: "toolbar.remove",
                label: "移除这张",
                kind: PillKind::Quiet,
                enabled: has_items && interactive,
                tooltip: Some("从列表移除当前图片（Delete）"),
            },
        ) {
            self.remove_cur();
        }
        let count = format!("共 {} 张 · 已导出 {} 张", self.items.len(), self.out_done());
        painter.text(
            Pos2::new(rect.max.x - 4.0, rect.center().y),
            Align2::RIGHT_CENTER,
            widgets::fit_text(ui.ctx(), &count, 11.5, rect.width() * 0.4),
            widgets::font(11.5),
            t.text_muted,
        );
    }

    // ---------- thumbnail strip ----------

    fn draw_strip(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect) {
        widgets::glass_card(painter, rect, t, false);
        let ctx = ui.ctx().clone();
        if self.items.is_empty() {
            painter.text(
                Pos2::new(rect.min.x + 16.0, rect.center().y),
                Align2::LEFT_CENTER,
                "还没有图片 · 把图片拖进窗口，或点左上「添加图片」",
                widgets::font(12.0),
                t.text_muted,
            );
            return;
        }
        let interactive = !self.export_blocked();
        let inner_l = rect.min.x + 10.0;
        let inner_r = rect.max.x - 10.0;
        let view_w = (inner_r - inner_l).max(1.0);
        let total_w = self.items.len() as f32 * (THUMB_F + THUMB_GAP) - THUMB_GAP;
        let max_scroll = (total_w - view_w).max(0.0);
        self.strip_scroll = self.strip_scroll.clamp(0.0, max_scroll);
        if let Some(cur) = self.cur {
            let x = cur as f32 * (THUMB_F + THUMB_GAP);
            if x < self.strip_scroll {
                self.strip_scroll = x;
            } else if x + THUMB_F > self.strip_scroll + view_w {
                self.strip_scroll = x + THUMB_F - view_w;
            }
        }
        let thumb_y = rect.min.y + (rect.height() - THUMB_F) * 0.5;
        let clip = painter.with_clip_rect(rect.shrink(2.0));
        let mut clicked_idx: Option<usize> = None;
        for i in 0..self.items.len() {
            let x = inner_l + i as f32 * (THUMB_F + THUMB_GAP) - self.strip_scroll;
            let r = Rect::from_min_size(Pos2::new(x, thumb_y), Vec2::splat(THUMB_F));
            if r.max.x < inner_l - 1.0 || r.min.x > inner_r + 1.0 {
                continue;
            }
            let selected = self.cur == Some(i);
            let key = self.items[i].key.clone();
            let name = self.items[i].name.clone();
            let hit_rect = Rect::from_min_max(
                Pos2::new(r.min.x.max(rect.min.x + 2.0), r.min.y),
                Pos2::new(r.max.x.min(rect.max.x - 2.0), r.max.y),
            );
            let resp = if hit_rect.width() > 4.0 {
                Some(widgets::hit(
                    ui,
                    &format!("strip.item.{i}"),
                    hit_rect,
                    &mut self.hits,
                    &name,
                    Some(&name),
                    interactive,
                ))
            } else {
                None
            };
            let hovered = resp
                .as_ref()
                .map(|r| r.hovered() && interactive)
                .unwrap_or(false);
            if let Some(r) = &resp {
                if r.clicked() && interactive && self.cur != Some(i) {
                    clicked_idx = Some(i);
                }
            }
            let ring = r.expand(if hovered && !selected { 3.0 } else { 2.0 });
            clip.rect_filled(
                ring,
                CornerRadius::same(9),
                if selected {
                    t.accent_soft
                } else if hovered {
                    t.neutral_soft
                } else {
                    t.glass_strong
                },
            );
            if let Some(tex) = self.thumbnail_texture(&ctx, &key) {
                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                clip.image(tex.id(), r, uv, Color32::WHITE);
            } else {
                clip.rect_filled(r, CornerRadius::same(7), t.neutral_soft);
            }
            let border = if selected {
                Stroke::new(2.0, t.accent)
            } else if hovered {
                Stroke::new(1.6, widgets::mix_color(t.accent, t.glass_strong, 0.35))
            } else {
                Stroke::new(1.0, t.input_stroke)
            };
            clip.rect_stroke(ring, CornerRadius::same(9), border, StrokeKind::Inside);
            if self.items[i].done {
                let c = Pos2::new(r.max.x - 9.0, r.max.y - 9.0);
                clip.circle_filled(c, 7.0, t.success);
                clip.circle_stroke(c, 7.0, Stroke::new(1.5, Color32::WHITE));
            }
        }
        if let Some(i) = clicked_idx {
            self.cur = Some(i);
            self.keep_base_window();
            if let Err(err) = self.ensure_cur_base() {
                self.show_toast(err, Tone::Danger);
            }
        }
        if interactive {
            if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
                if rect.contains(pos) {
                    let dy = Self::wheel_dy(&ctx);
                    if dy != 0.0 {
                        self.strip_scroll = (self.strip_scroll + dy * 24.0).clamp(0.0, max_scroll);
                    }
                }
            }
        }
    }
    fn thumbnail_texture(&mut self, ctx: &egui::Context, key: &str) -> Option<TextureHandle> {
        if let Some(t) = self.thumb_tex.get(key) {
            return Some(t.clone());
        }
        let item = self.items.iter().find(|it| it.key == key)?;
        let thumb = item.thumb.as_ref()?;
        let img = egui::ColorImage::from_rgb(
            [thumb.width() as usize, thumb.height() as usize],
            thumb.as_raw(),
        );
        let tex = ctx.load_texture(format!("esm-thumb:{key}"), img, TextureOptions::LINEAR);
        self.thumb_tex.insert(key.to_owned(), tex.clone());
        Some(tex)
    }

    // ---------- info line ----------

    fn draw_info(&self, painter: &egui::Painter, t: &Tokens, rect: Rect) {
        let cy = rect.center().y;
        match self.cur_item() {
            None => {
                painter.text(
                    Pos2::new(rect.min.x + 2.0, cy),
                    Align2::LEFT_CENTER,
                    "未载入图片",
                    widgets::font(11.5),
                    t.text_muted,
                );
            }
            Some(it) => {
                let (ow, oh) = self.out_size();
                let text = format!(
                    "{} · {}×{} → {}×{} · 缩放 {:.0}%",
                    it.name,
                    it.iw,
                    it.ih,
                    ow,
                    oh,
                    it.zoom * 100.0
                );
                painter.text(
                    Pos2::new(rect.min.x + 2.0, cy),
                    Align2::LEFT_CENTER,
                    widgets::fit_text(painter.ctx(), &text, 11.5, rect.width() - 90.0),
                    widgets::font(11.5),
                    t.text_secondary,
                );
                let pos = format!("第 {} / {} 张", self.cur.unwrap_or(0) + 1, self.items.len());
                painter.text(
                    Pos2::new(rect.max.x - 2.0, cy),
                    Align2::RIGHT_CENTER,
                    pos,
                    widgets::font(11.5),
                    t.text_muted,
                );
            }
        }
    }

    // ---------- inspector cards ----------

    fn card_frame(
        painter: &egui::Painter,
        t: &Tokens,
        rect: Rect,
        title: &str,
        icon: Icon,
    ) -> Rect {
        widgets::glass_card(painter, rect, t, false);
        let badge = Rect::from_min_size(
            Pos2::new(rect.min.x + 14.0, rect.min.y + 10.0),
            Vec2::splat(26.0),
        );
        painter.circle_filled(badge.center(), 13.0, t.accent_soft);
        widgets::draw_icon(painter, icon, badge.center(), 15.0, t.accent);
        painter.text(
            Pos2::new(badge.max.x + 8.0, badge.center().y),
            Align2::LEFT_CENTER,
            title,
            widgets::bold(14.0),
            t.text_primary,
        );
        Rect::from_min_max(
            Pos2::new(rect.min.x + 16.0, rect.min.y + 42.0),
            Pos2::new(rect.max.x - 16.0, rect.max.y - 12.0),
        )
    }

    fn draw_card_device(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect) {
        let inner = Self::card_frame(painter, t, rect, "设备", Icon::Book);
        let (ow, oh) = self.out_size();
        let inner_w = inner.width();

        // Row A: device dropdown trigger.
        let trigger_rect = Rect::from_min_size(inner.min, Vec2::new(inner_w, 36.0));
        let trigger_text = match self.catalog.device(&self.config.brand, &self.config.model) {
            Some(d) if self.config.custom.is_none() => {
                format!("{} / {}", self.config.brand, d.model)
            }
            _ => format!("{} / {}（自定义）", self.config.brand, self.config.model),
        };
        let resp = widgets::dropdown_trigger(
            ui,
            painter,
            t,
            &mut self.hits,
            "dd.device",
            trigger_rect,
            &trigger_text,
            Some("选择墨水屏机型（可搜索品牌 / 型号 / 分辨率）"),
            true,
            self.dd_open,
        );
        if resp.clicked() {
            self.dd_open = !self.dd_open;
            self.dd_scroll = 0.0;
            self.dd_search.clear();
            if self.dd_open {
                self.edit = Some(TextEditState {
                    target: EditTarget::DeviceSearch,
                    buf: String::new(),
                });
            } else if matches!(
                &self.edit,
                Some(TextEditState {
                    target: EditTarget::DeviceSearch,
                    ..
                })
            ) {
                self.edit = None;
            }
        }

        // Row B: size summary (left) + orientation segmented (right).
        let size_y = trigger_rect.max.y + 10.0;
        painter.text(
            Pos2::new(inner.min.x, size_y + 10.0),
            Align2::LEFT_CENTER,
            format!("{ow} × {oh}"),
            widgets::bold(21.0),
            t.accent,
        );
        let sub = match (
            self.catalog.device(&self.config.brand, &self.config.model),
            self.config.custom,
        ) {
            (Some(d), None) => format!(
                "{} · {:.1} 寸 · {} PPI · 比例 {:.3} : 1",
                if d.certain {
                    "参数可靠"
                } else {
                    "推算参数"
                },
                d.inch,
                d.ppi,
                ow as f64 / oh.max(1) as f64
            ),
            (Some(d), Some(_)) => format!(
                "自定义 · 原机型 {}×{} · 比例 {:.3} : 1",
                d.w,
                d.h,
                ow as f64 / oh.max(1) as f64
            ),
            (None, _) => format!("比例 {:.3} : 1", ow as f64 / oh.max(1) as f64),
        };
        painter.text(
            Pos2::new(inner.min.x, size_y + 36.0),
            Align2::LEFT_CENTER,
            widgets::fit_text(ui.ctx(), &sub, 10.8, inner_w),
            widgets::font(10.8),
            t.text_muted,
        );
        let seg_w = 116.0_f32;
        let seg_rect = Rect::from_min_size(
            Pos2::new(inner.max.x - seg_w, size_y - 2.0),
            Vec2::new(seg_w, 30.0),
        );
        let orient_idx = if self.config.orient == ORIENT_LANDSCAPE {
            1
        } else {
            0
        };
        let seg_enabled = self.config.custom.is_none();
        if let Some(i) = widgets::segmented(
            ui,
            painter,
            t,
            &mut self.hits,
            "orient",
            seg_rect,
            &[("portrait", "竖屏"), ("landscape", "横屏")],
            orient_idx,
            seg_enabled,
            SegTone::Subtle,
        ) {
            let o = if i == 0 {
                ORIENT_PORTRAIT
            } else {
                ORIENT_LANDSCAPE
            };
            self.set_orient(o);
        }

        // Row C: custom size input + apply.
        let custom_y = size_y + 58.0;
        painter.text(
            Pos2::new(inner.min.x, custom_y + 15.0),
            Align2::LEFT_CENTER,
            "自定义",
            widgets::font(11.5),
            t.text_muted,
        );
        let input_rect = Rect::from_min_size(
            Pos2::new(inner.min.x + 44.0, custom_y),
            Vec2::new(inner_w - 44.0 - 58.0, 30.0),
        );
        let editing_custom = matches!(
            &self.edit,
            Some(TextEditState {
                target: EditTarget::CustomSize,
                ..
            })
        );
        let in_resp = widgets::hit(
            ui,
            "custom.input",
            input_rect,
            &mut self.hits,
            "自定义尺寸（宽x高）",
            Some("格式：宽x高，如 1264x1680（100–8000）"),
            true,
        );
        if in_resp.clicked() && !editing_custom {
            let buf = if let Some((w, h)) = self.config.custom {
                format!("{w}x{h}")
            } else {
                self.custom_text.clone()
            };
            self.edit = Some(TextEditState {
                target: EditTarget::CustomSize,
                buf,
            });
        }
        let editing_custom = matches!(
            &self.edit,
            Some(TextEditState {
                target: EditTarget::CustomSize,
                ..
            })
        );
        let input_border = if editing_custom {
            Stroke::new(1.4, t.accent)
        } else if in_resp.hovered() {
            Stroke::new(1.0, t.accent)
        } else {
            Stroke::new(1.0, t.input_stroke)
        };
        painter.rect_filled(input_rect, t.input(), t.input_fill);
        painter.rect_stroke(input_rect, t.input(), input_border, StrokeKind::Inside);
        let shown_custom = if editing_custom {
            self.edit
                .as_ref()
                .map(|e| e.buf.clone())
                .unwrap_or_default()
        } else if let Some((w, h)) = self.config.custom {
            format!("{w}x{h}")
        } else {
            self.custom_text.clone()
        };
        let (text_show, text_col) = if shown_custom.is_empty() {
            ("宽x高".to_owned(), t.text_muted)
        } else {
            (shown_custom, t.text_primary)
        };
        let tx0 = input_rect.min.x + 10.0;
        painter.text(
            Pos2::new(tx0, input_rect.center().y),
            Align2::LEFT_CENTER,
            widgets::fit_text(ui.ctx(), &text_show, 12.0, input_rect.width() - 20.0),
            widgets::font(12.0),
            text_col,
        );
        if editing_custom {
            let buf = self.edit.as_ref().map(|e| e.buf.as_str()).unwrap_or("");
            let caret_x =
                (tx0 + widgets::text_width(ui.ctx(), buf, 12.0) + 1.5).min(input_rect.max.x - 6.0);
            painter.line_segment(
                [
                    Pos2::new(caret_x, input_rect.center().y - 8.0),
                    Pos2::new(caret_x, input_rect.center().y + 8.0),
                ],
                Stroke::new(1.5, t.accent),
            );
        }
        let apply_rect = Rect::from_min_size(
            Pos2::new(input_rect.max.x + 6.0, custom_y),
            Vec2::new(52.0, 30.0),
        );
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            apply_rect,
            PillSpec {
                id: "custom.apply",
                label: "应用",
                kind: PillKind::Ghost,
                enabled: true,
                tooltip: Some("应用自定义输出尺寸（优先于机型与方向）"),
            },
        ) {
            let txt = match &self.edit {
                Some(TextEditState {
                    target: EditTarget::CustomSize,
                    buf,
                }) => buf.clone(),
                _ => self.custom_text.clone(),
            };
            if self.apply_custom_size_text(&txt) {
                self.edit = None;
            }
        }

        // Row D: note / warning line.
        let note_y = custom_y + 46.0;
        let line = if let Some(warn) = self.low_res_hint() {
            Some((warn, widgets::tone_fg(t, Tone::Warning)))
        } else if self.config.custom.is_none() {
            self.selected_device()
                .filter(|d| !d.note.is_empty())
                .map(|d| {
                    let text = if d.certain {
                        d.note.to_owned()
                    } else {
                        format!("推算 · {}", d.note)
                    };
                    (text, t.text_muted)
                })
        } else {
            None
        };
        if let Some((text, color)) = line {
            if note_y + 10.0 <= inner.max.y + 4.0 {
                painter.text(
                    Pos2::new(inner.min.x, note_y),
                    Align2::LEFT_CENTER,
                    widgets::fit_text(ui.ctx(), &text, 10.5, inner_w),
                    widgets::font(10.5),
                    color,
                );
            }
        }
    }
    fn draw_card_crop(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect) {
        let inner = Self::card_frame(painter, t, rect, "构图", Icon::CircleTarget);
        let has_item = self.cur.is_some();
        let interactive = !self.export_blocked();
        let (ow, oh) = self.out_size();
        let zoom_pct = self
            .cur_item()
            .map(|it| (it.zoom * 100.0).round() as i64)
            .unwrap_or(100);

        // Row 1: 缩放 slider.
        let row1 = Rect::from_min_size(inner.min, Vec2::new(inner.width(), 26.0));
        painter.text(
            Pos2::new(row1.min.x, row1.center().y),
            Align2::LEFT_CENTER,
            "缩放",
            widgets::font(11.5),
            t.text_muted,
        );
        let slider_rect = Rect::from_min_size(
            Pos2::new(row1.min.x + 36.0, row1.min.y),
            Vec2::new((row1.width() - 36.0 - 46.0).max(60.0), 26.0),
        );
        if let Some(v) = widgets::slider(
            ui,
            painter,
            t,
            &mut self.hits,
            "crop.zoom_slider",
            slider_rect,
            zoom_pct,
            100,
            500,
            has_item && interactive,
            Some("缩放 100%–500%（滚轮以指针为中心缩放）"),
        ) {
            let z = (v as f64 / 100.0).clamp(1.0, 5.0);
            if let Some(it) = self.cur_item_mut() {
                it.zoom_to(ow, oh, z, ow as f64 / 2.0, oh as f64 / 2.0);
            }
        }
        painter.text(
            Pos2::new(row1.max.x, row1.center().y),
            Align2::RIGHT_CENTER,
            format!("{zoom_pct}%"),
            widgets::font(11.5),
            t.text_primary,
        );

        // Row 2: 铺满 / 重置 / 构图套用全部.
        let row2 = Rect::from_min_size(
            Pos2::new(inner.min.x, row1.max.y + 8.0),
            Vec2::new(inner.width(), 30.0),
        );
        let fit_rect = Rect::from_min_size(row2.min, Vec2::new(64.0, 30.0));
        let reset_rect = Rect::from_min_size(
            Pos2::new(fit_rect.max.x + 8.0, row2.min.y),
            Vec2::new(64.0, 30.0),
        );
        let apply_rect = Rect::from_min_size(
            Pos2::new(row2.max.x - 118.0, row2.min.y),
            Vec2::new(118.0, 30.0),
        );
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            fit_rect,
            PillSpec {
                id: "crop.fit",
                label: "铺满",
                kind: PillKind::Ghost,
                enabled: has_item && interactive,
                tooltip: Some("缩放回到 100%，并在框内居中"),
            },
        ) {
            if let Some(it) = self.cur_item_mut() {
                it.fit(ow, oh);
            }
        }
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            reset_rect,
            PillSpec {
                id: "crop.reset",
                label: "重置",
                kind: PillKind::Ghost,
                enabled: has_item && interactive,
                tooltip: Some("清掉已导出标记并恢复铺满居中"),
            },
        ) {
            if let Some(it) = self.cur_item_mut() {
                it.done = false;
                it.fit(ow, oh);
            }
        }
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            apply_rect,
            PillSpec {
                id: "crop.apply_all",
                label: "构图套用全部",
                kind: PillKind::Quiet,
                enabled: has_item && self.items.len() >= 2 && interactive,
                tooltip: Some("把当前这张的缩放与构图中心复制给其余全部图片"),
            },
        ) {
            self.apply_composition_to_all();
        }
    }

    pub fn apply_composition_to_all(&mut self) {
        if self.export_blocked() || self.edit.is_some() || self.modal.is_some() {
            return;
        }
        let Some(cur) = self.cur else { return };
        if self.items.len() < 2 {
            return;
        }
        let (ow, oh) = self.out_size();
        let snap = self.items[cur].view();
        let mut updated = 0usize;
        for (i, it) in self.items.iter_mut().enumerate() {
            if i == cur {
                continue;
            }
            it.copy_view_from_snapshot(&snap, ow, oh);
            updated += 1;
        }
        self.show_toast(
            format!("已把当前构图套用到其余 {updated} 张"),
            Tone::Success,
        );
    }
    fn draw_card_output(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect) {
        let inner = Self::card_frame(painter, t, rect, "灰度与输出", Icon::Sliders);
        let inner_w = inner.width();

        // Row 1: 扩展黑白点 slider.
        let row1 = Rect::from_min_size(inner.min, Vec2::new(inner_w, 26.0));
        painter.text(
            Pos2::new(row1.min.x, row1.center().y),
            Align2::LEFT_CENTER,
            "扩展黑白点",
            widgets::font(11.5),
            t.text_muted,
        );
        let slider_rect = Rect::from_min_size(
            Pos2::new(row1.min.x + 66.0, row1.min.y),
            Vec2::new((inner_w - 66.0 - 34.0).max(60.0), 26.0),
        );
        if let Some(v) = widgets::slider(
            ui,
            painter,
            t,
            &mut self.hits,
            "out.expand_slider",
            slider_rect,
            self.config.expand,
            0,
            100,
            true,
            Some("把每张图自己的黑白点按强度拉到 0–255（0 = 不动，100 = 拉满）"),
        ) {
            let v = v.clamp(0, 100);
            if v != self.config.expand {
                self.config.expand = v;
                self.persist_config();
            }
        }
        painter.text(
            Pos2::new(row1.max.x, row1.center().y),
            Align2::RIGHT_CENTER,
            format!("{}", self.config.expand),
            widgets::font(11.5),
            t.text_primary,
        );

        // Row 2: two switches.
        let row2 = Rect::from_min_size(
            Pos2::new(inner.min.x, row1.max.y + 6.0),
            Vec2::new(inner_w, 30.0),
        );
        let label1 = "转 8 位灰度";
        painter.text(
            Pos2::new(row2.min.x, row2.center().y),
            Align2::LEFT_CENTER,
            label1,
            widgets::font(11.5),
            t.text_secondary,
        );
        let sw_w = 40.0;
        let sw_h = 24.0;
        let lw1 = widgets::text_width(ui.ctx(), label1, 11.5);
        let sw1 = Rect::from_center_size(
            Pos2::new(row2.min.x + lw1 + 8.0 + sw_w / 2.0, row2.center().y),
            Vec2::new(sw_w, sw_h),
        );
        if widgets::switch(
            ui,
            painter,
            t,
            &mut self.hits,
            "out.gray",
            sw1,
            self.config.gray,
            true,
            Some("开 = 输出 8 位灰度（墨水屏默认）；关 = 输出彩色"),
        ) {
            self.config.gray = !self.config.gray;
            self.persist_config();
        }
        let half_x = row2.min.x + inner_w * 0.52;
        let label2 = "轻微提对比";
        painter.text(
            Pos2::new(half_x, row2.center().y),
            Align2::LEFT_CENTER,
            label2,
            widgets::font(11.5),
            t.text_secondary,
        );
        let lw2 = widgets::text_width(ui.ctx(), label2, 11.5);
        let sw2 = Rect::from_center_size(
            Pos2::new(half_x + lw2 + 8.0 + sw_w / 2.0, row2.center().y),
            Vec2::new(sw_w, sw_h),
        );
        if widgets::switch(
            ui,
            painter,
            t,
            &mut self.hits,
            "out.tone",
            sw2,
            self.config.tone,
            true,
            Some("tone LUT：轻微提对比（gamma 0.96、对比 1.06、亮度 +0.01）"),
        ) {
            self.config.tone = !self.config.tone;
            self.persist_config();
        }

        // Row 3: 格式 segmented + output directory picker.
        let row3 = Rect::from_min_size(
            Pos2::new(inner.min.x, row2.max.y + 6.0),
            Vec2::new(inner_w, 32.0),
        );
        painter.text(
            Pos2::new(row3.min.x, row3.center().y),
            Align2::LEFT_CENTER,
            "格式",
            widgets::font(11.5),
            t.text_muted,
        );
        let fmt_rect = Rect::from_min_size(
            Pos2::new(row3.min.x + 40.0, row3.min.y + 1.0),
            Vec2::new(126.0, 30.0),
        );
        let fmt_idx = if self.config.fmt == config::FORMAT_JPG {
            1
        } else {
            0
        };
        if let Some(i) = widgets::segmented(
            ui,
            painter,
            t,
            &mut self.hits,
            "fmt",
            fmt_rect,
            &[("png", "PNG"), ("jpg", "JPG")],
            fmt_idx,
            true,
            SegTone::Subtle,
        ) {
            self.set_format(if i == 0 {
                config::FORMAT_PNG
            } else {
                config::FORMAT_JPG
            });
        }
        let pick_rect = Rect::from_min_size(
            Pos2::new(row3.max.x - 96.0, row3.min.y + 1.0),
            Vec2::new(96.0, 30.0),
        );
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            pick_rect,
            PillSpec {
                id: "out.pick_dir",
                label: "选择目录",
                kind: PillKind::Ghost,
                enabled: true,
                tooltip: Some("选择导出目录（留空 = 与原图同目录）"),
            },
        ) {
            self.on_pick_out_dir();
        }

        // Row 4: output directory display.
        let dir_text = if self.config.out_dir.trim().is_empty() {
            "输出目录：与原图同目录".to_owned()
        } else {
            format!("输出目录：{}", self.config.out_dir.trim())
        };
        painter.text(
            Pos2::new(inner.min.x, row3.max.y + 14.0),
            Align2::LEFT_CENTER,
            widgets::fit_text(ui.ctx(), &dir_text, 11.0, inner_w),
            widgets::font(11.0),
            t.text_secondary,
        );

        // Row 5: explanation links.
        let links_y = row3.max.y + 28.0;
        let help_rect =
            Rect::from_min_size(Pos2::new(inner.min.x, links_y), Vec2::new(126.0, 30.0));
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            help_rect,
            PillSpec {
                id: "out.help",
                label: "扩展黑白点说明",
                kind: PillKind::Quiet,
                enabled: true,
                tooltip: Some("各代面板建议值与原理（右侧说明抽屉）"),
            },
        ) {
            self.open_drawer(DrawerKind::ExpandHelp);
        }
        let keys_rect = Rect::from_min_size(
            Pos2::new(help_rect.max.x + 6.0, links_y),
            Vec2::new(72.0, 30.0),
        );
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            keys_rect,
            PillSpec {
                id: "out.keys",
                label: "快捷键",
                kind: PillKind::Quiet,
                enabled: true,
                tooltip: Some("画布与快捷键操作说明"),
            },
        ) {
            self.open_drawer(DrawerKind::Keys);
        }
    }
    fn draw_footer(&self, painter: &egui::Painter, t: &Tokens, rect: Rect) {
        let pill = CornerRadius::same(22);
        painter.add(t.shadow.as_shape(rect, pill));
        painter.rect_filled(rect, pill, t.glass_strong);
        painter.rect_stroke(
            rect,
            pill,
            Stroke::new(1.0, t.glass_stroke),
            StrokeKind::Inside,
        );
        let cy = rect.center().y;
        painter.circle_filled(
            Pos2::new(rect.min.x + 20.0, cy),
            4.0,
            widgets::tone_fg(t, Tone::Success),
        );
        let left = if self.items.is_empty() {
            "就绪 · 把图片拖进窗口，或点「添加图片」".to_owned()
        } else {
            format!(
                "就绪 · 共 {} 张 · 已导出 {} 张 · 固定 2 线程导出",
                self.items.len(),
                self.out_done()
            )
        };
        painter.text(
            Pos2::new(rect.min.x + 32.0, cy),
            Align2::LEFT_CENTER,
            widgets::fit_text(painter.ctx(), &left, 12.0, rect.width() * 0.62),
            widgets::font(12.0),
            t.text_primary,
        );
        let mode = match self.theme {
            ThemeMode::Light => "浅色模式",
            ThemeMode::Dark => "深色模式",
        };
        painter.text(
            Pos2::new(rect.max.x - 18.0, cy),
            Align2::RIGHT_CENTER,
            mode,
            widgets::font(11.5),
            t.text_muted,
        );
    }

    // ---------- overlays: dropdown / drawer / modal / toast ----------

    fn draw_device_popup(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, layout: Layout) {
        if !self.dd_open {
            return;
        }
        let Some(anchor) = self.hits.rect("dd.device") else {
            return;
        };
        let ctx = ui.ctx().clone();
        let popup = Rect::from_min_size(
            Pos2::new(anchor.min.x, anchor.max.y + 6.0),
            Vec2::new(
                anchor.width(),
                360.0_f32
                    .min(layout.footer.min.y - anchor.max.y - 16.0)
                    .max(200.0),
            ),
        );
        let appear = ctx.animate_bool_with_time(egui::Id::unique("esm.dd.pop"), true, 0.14);
        let popup = popup.translate(Vec2::new(0.0, -(1.0 - appear) * 5.0));
        self.dd_rect_prev = anchor.union(popup);
        painter.add(t.shadow.as_shape(popup, CornerRadius::same(14)));
        painter.rect_filled(popup, CornerRadius::same(14), t.popup_fill);
        painter.rect_stroke(
            popup,
            CornerRadius::same(14),
            Stroke::new(1.0, t.glass_stroke),
            StrokeKind::Inside,
        );

        // Search field.
        let search_rect = Rect::from_min_size(
            Pos2::new(popup.min.x + 10.0, popup.min.y + 10.0),
            Vec2::new(popup.width() - 20.0, 32.0),
        );
        let editing = matches!(
            &self.edit,
            Some(TextEditState {
                target: EditTarget::DeviceSearch,
                ..
            })
        );
        let s_resp = widgets::hit(
            ui,
            "dd.search",
            search_rect,
            &mut self.hits,
            "搜索机型",
            Some("输入品牌 / 型号 / 分辨率过滤"),
            true,
        );
        if s_resp.clicked() && !editing {
            self.edit = Some(TextEditState {
                target: EditTarget::DeviceSearch,
                buf: self.dd_search.clone(),
            });
        }
        let editing = matches!(
            &self.edit,
            Some(TextEditState {
                target: EditTarget::DeviceSearch,
                ..
            })
        );
        painter.rect_filled(search_rect, CornerRadius::same(10), t.input_fill);
        painter.rect_stroke(
            search_rect,
            CornerRadius::same(10),
            if editing {
                Stroke::new(1.4, t.accent)
            } else {
                Stroke::new(1.0, t.input_stroke)
            },
            StrokeKind::Inside,
        );
        let filter_text = if editing {
            self.edit
                .as_ref()
                .map(|e| e.buf.clone())
                .unwrap_or_default()
        } else {
            self.dd_search.clone()
        };
        let (shown, color) = if filter_text.is_empty() {
            ("搜索机型 / 品牌 / 分辨率…".to_owned(), t.text_muted)
        } else {
            (filter_text.clone(), t.text_primary)
        };
        let sx = search_rect.min.x + 10.0;
        painter.text(
            Pos2::new(sx, search_rect.center().y),
            Align2::LEFT_CENTER,
            widgets::fit_text(&ctx, &shown, 12.0, search_rect.width() - 20.0),
            widgets::font(12.0),
            color,
        );
        if editing {
            let caret_x = (sx + widgets::text_width(&ctx, &filter_text, 12.0) + 1.5)
                .min(search_rect.max.x - 6.0);
            painter.line_segment(
                [
                    Pos2::new(caret_x, search_rect.center().y - 8.0),
                    Pos2::new(caret_x, search_rect.center().y + 8.0),
                ],
                Stroke::new(1.5, t.accent),
            );
        }

        // Filtered device list.
        let kw = filter_text.trim().to_lowercase();
        let mut matches: Vec<(&'static str, &'static Device)> = Vec::new();
        for brand in self.catalog.brand_names() {
            if let Some(devs) = self.catalog.devices(brand) {
                for d in devs {
                    if kw.is_empty() {
                        matches.push((brand, d));
                    } else {
                        let hay = format!(
                            "{} {} {} {} {}x{} {} {}",
                            brand, d.model, d.w, d.h, d.w, d.h, d.note, d.ppi
                        )
                        .to_lowercase();
                        if kw.split_whitespace().all(|w| hay.contains(w)) {
                            matches.push((brand, d));
                        }
                    }
                }
            }
        }
        let row_h = 38.0_f32;
        let list_top = search_rect.max.y + 8.0;
        let list_bottom = popup.max.y - 8.0;
        let view_h = (list_bottom - list_top).max(10.0);
        let total_h = matches.len() as f32 * row_h;
        let max_scroll = (total_h - view_h).max(0.0);
        if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
            if popup.contains(pos) {
                let dy = Self::wheel_dy(&ctx);
                if dy != 0.0 {
                    self.dd_scroll = (self.dd_scroll - dy * 48.0).clamp(0.0, max_scroll);
                }
            }
        }
        self.dd_scroll = self.dd_scroll.clamp(0.0, max_scroll);
        let clip = painter.with_clip_rect(Rect::from_min_max(
            Pos2::new(popup.min.x + 4.0, list_top),
            Pos2::new(popup.max.x - 4.0, list_bottom),
        ));
        if matches.is_empty() {
            painter.text(
                Pos2::new(popup.center().x, list_top + 30.0),
                Align2::CENTER_CENTER,
                "没有匹配的机型",
                widgets::font(12.0),
                t.text_muted,
            );
            return;
        }
        let first = (self.dd_scroll / row_h).floor() as usize;
        let mut clicked_sel: Option<(&'static str, &'static str)> = None;
        let mut idx = first;
        let badge_txt = "推算";
        let badge_w = widgets::badge_width(&ctx, badge_txt, false);
        while idx < matches.len() {
            let y = list_top + idx as f32 * row_h - self.dd_scroll;
            if y >= list_bottom {
                break;
            }
            let row = Rect::from_min_size(
                Pos2::new(popup.min.x + 6.0, y),
                Vec2::new(popup.width() - 12.0, row_h - 2.0),
            );
            if row.max.y < list_top {
                idx += 1;
                continue;
            }
            if row.max.y > list_bottom {
                break;
            }
            let (brand, d) = matches[idx];
            let selected = self.config.custom.is_none()
                && self.config.brand == brand
                && self.config.model == d.model;
            let tip = if d.note.is_empty() {
                format!(
                    "{w}×{h} · {ppi} PPI · {inch:.1} 寸",
                    w = d.w,
                    h = d.h,
                    ppi = d.ppi,
                    inch = d.inch
                )
            } else {
                d.note.to_owned()
            };
            let id = format!("dd.row.{idx}");
            let label = format!("{brand} / {}", d.model);
            let resp = widgets::hit(ui, &id, row, &mut self.hits, &label, Some(&tip), true);
            if selected {
                clip.rect_filled(row, CornerRadius::same(9), t.accent_soft);
            } else if resp.hovered() {
                clip.rect_filled(row, CornerRadius::same(9), t.neutral_soft);
            }
            let res_text = format!("{}×{}", d.w, d.h);
            let res_w = widgets::text_width(&ctx, &res_text, 10.8);
            let res_x = row.max.x - 8.0;
            clip.text(
                Pos2::new(res_x, row.center().y),
                Align2::RIGHT_CENTER,
                &res_text,
                widgets::font(10.8),
                if selected { t.accent } else { t.text_muted },
            );
            let mut text_right = res_x - res_w - 8.0;
            if !d.certain {
                let brect = Rect::from_min_size(
                    Pos2::new(text_right - badge_w, row.center().y - 9.0),
                    Vec2::new(badge_w, 18.0),
                );
                widgets::badge(&clip, brect, t, badge_txt, Tone::Warning, false);
                text_right = brect.min.x - 6.0;
            }
            let label_w = (text_right - (row.min.x + 10.0)).max(40.0);
            clip.text(
                Pos2::new(row.min.x + 10.0, row.center().y),
                Align2::LEFT_CENTER,
                widgets::fit_text(&ctx, &label, 12.0, label_w),
                if selected {
                    widgets::bold(12.0)
                } else {
                    widgets::font(12.0)
                },
                if selected { t.accent } else { t.text_primary },
            );
            if resp.clicked() {
                clicked_sel = Some((brand, d.model));
            }
            idx += 1;
        }
        if let Some((brand, model)) = clicked_sel {
            self.select_device(brand, model);
        }
    }
    fn draw_drawer(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, layout: Layout) {
        let Some(kind) = self.drawer else { return };
        let ctx = ui.ctx().clone();
        let w = 380.0_f32.min(layout.screen.width() - 40.0);
        let rect = Rect::from_min_max(
            Pos2::new(layout.screen.max.x - PAD_X - w, layout.topbar.max.y + 8.0),
            Pos2::new(layout.screen.max.x - PAD_X, layout.footer.min.y - 8.0),
        );
        let appear = ctx.animate_bool_with_time(egui::Id::unique("esm.drawer"), true, 0.16);
        let rect = rect.translate(Vec2::new((1.0 - appear) * 14.0, 0.0));
        painter.add(t.shadow.as_shape(rect, CornerRadius::same(20)));
        painter.rect_filled(rect, CornerRadius::same(20), t.glass_strong);
        painter.rect_stroke(
            rect,
            CornerRadius::same(20),
            Stroke::new(1.0, t.glass_stroke),
            StrokeKind::Inside,
        );
        let (title, body) = match kind {
            DrawerKind::ExpandHelp => ("扩展黑白点 · 说明", expand_help_text()),
            DrawerKind::Keys => ("快捷键与操作", keys_text()),
        };
        painter.text(
            Pos2::new(rect.min.x + 18.0, rect.min.y + 24.0),
            Align2::LEFT_CENTER,
            title,
            widgets::bold(15.0),
            t.text_primary,
        );
        let close = Rect::from_min_size(
            Pos2::new(rect.max.x - 40.0, rect.min.y + 10.0),
            Vec2::splat(28.0),
        );
        if widgets::circle_icon_button(
            ui,
            painter,
            t,
            &mut self.hits,
            "drawer.close",
            close,
            Icon::X,
            Some("关闭（Esc）"),
            true,
        ) {
            self.drawer = None;
        }
        let body_rect = Rect::from_min_max(
            Pos2::new(rect.min.x + 18.0, rect.min.y + 46.0),
            Pos2::new(rect.max.x - 18.0, rect.max.y - 14.0),
        );
        let lines = wrap_lines(&ctx, &body, 11.8, body_rect.width());
        let line_h = 18.0_f32;
        let total_h = lines.len() as f32 * line_h;
        let max_scroll = (total_h - body_rect.height()).max(0.0);
        if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
            if body_rect.contains(pos) {
                let dy = Self::wheel_dy(&ctx);
                if dy != 0.0 {
                    self.drawer_scroll = (self.drawer_scroll + dy * 24.0).clamp(0.0, max_scroll);
                }
            }
        }
        self.drawer_scroll = self.drawer_scroll.clamp(0.0, max_scroll);
        let clip = painter.with_clip_rect(body_rect);
        let mut y = body_rect.min.y - self.drawer_scroll + 12.0;
        for line in &lines {
            if y > body_rect.min.y - 16.0 && y < body_rect.max.y + 16.0 {
                clip.text(
                    Pos2::new(body_rect.min.x, y),
                    Align2::LEFT_CENTER,
                    line,
                    widgets::font(11.8),
                    t.text_secondary,
                );
            }
            y += line_h;
        }
    }

    fn draw_modal(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, screen: Rect) {
        let Some(notice) = self.modal.clone() else {
            return;
        };
        let ctx = ui.ctx().clone();
        let appear = ctx.animate_bool_with_time(egui::Id::unique("esm.modal"), true, 0.16);
        let dim = (110.0 * appear).round().clamp(0.0, 255.0) as u8;
        painter.rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(dim));
        let w = 520.0_f32.min(screen.width() - 80.0);
        let lines = {
            let mut out = Vec::new();
            for raw in &notice.lines {
                out.extend(wrap_lines(&ctx, raw, 12.5, w - 44.0));
            }
            out
        };
        // Title band (≈62 px) + one 20 px row per wrapped line + 10 px gap +
        // the 34 px OK button + 22 px bottom padding, with a little slack.
        let h = (134.0 + lines.len() as f32 * 20.0).min(screen.height() - 120.0);
        let rect = Rect::from_center_size(screen.center(), Vec2::new(w, h))
            .scale_from_center(0.985 + 0.015 * appear);
        painter.add(t.shadow.as_shape(rect, CornerRadius::same(18)));
        painter.rect_filled(rect, CornerRadius::same(18), t.glass_strong);
        painter.rect_stroke(
            rect,
            CornerRadius::same(18),
            Stroke::new(1.0, t.glass_stroke),
            StrokeKind::Inside,
        );
        painter.text(
            Pos2::new(rect.min.x + 22.0, rect.min.y + 28.0),
            Align2::LEFT_CENTER,
            &notice.title,
            widgets::bold(16.0),
            t.text_primary,
        );
        let clip = painter.with_clip_rect(rect.shrink(10.0));
        let mut y = rect.min.y + 62.0;
        // Rows must stay clear of the OK button (bottom 22 px pad + 34 px high
        // + 10 px gap); this used to under-count by the whole button height and
        // hid the body text entirely on short notices.
        let content_bottom = rect.max.y - 22.0 - 34.0 - 10.0;
        let max_lines = (((content_bottom - y) / 20.0) + 0.01).max(0.0) as usize;
        for line in lines.iter().take(max_lines) {
            clip.text(
                Pos2::new(rect.min.x + 22.0, y),
                Align2::LEFT_CENTER,
                line,
                widgets::font(12.5),
                t.text_secondary,
            );
            y += 20.0;
        }
        let ok_rect = Rect::from_min_size(
            Pos2::new(rect.max.x - 22.0 - 92.0, rect.max.y - 22.0 - 34.0),
            Vec2::new(92.0, 34.0),
        );
        if widgets::pill_button(
            ui,
            painter,
            t,
            &mut self.hits,
            ok_rect,
            PillSpec {
                id: "modal.ok",
                label: "知道了",
                kind: PillKind::Primary,
                enabled: true,
                tooltip: None,
            },
        ) {
            self.modal = None;
        }
    }

    fn draw_toast(&self, painter: &egui::Painter, t: &Tokens, layout: Layout) {
        let Some(toast) = &self.toast else { return };
        let ctx = painter.ctx();
        let text = widgets::fit_text(ctx, &toast.text, 12.5, layout.screen.width() - 160.0);
        let w = widgets::text_width(ctx, &text, 12.5) + 44.0;
        let h = 36.0;
        let appear = ctx.animate_bool_with_time(egui::Id::unique("esm.toast"), true, 0.16);
        let rect = Rect::from_center_size(
            Pos2::new(
                layout.screen.center().x,
                layout.footer.min.y - 26.0 + (1.0 - appear) * 8.0,
            ),
            Vec2::new(w, h),
        );
        painter.add(t.shadow.as_shape(rect, CornerRadius::same(255)));
        painter.rect_filled(rect, CornerRadius::same(255), t.glass_strong);
        painter.rect_stroke(
            rect,
            CornerRadius::same(255),
            Stroke::new(1.0, t.glass_stroke),
            StrokeKind::Inside,
        );
        let dot = widgets::tone_fg(t, toast.tone);
        painter.circle_filled(Pos2::new(rect.min.x + 18.0, rect.center().y), 4.0, dot);
        painter.text(
            Pos2::new(rect.min.x + 28.0, rect.center().y),
            Align2::LEFT_CENTER,
            &text,
            widgets::font(12.5),
            t.text_primary,
        );
    }

    // ---------- export placeholders (N15 wires the real flow) ----------

    pub fn on_save_one(&mut self) {
        if self.export_blocked() || self.edit.is_some() {
            return;
        }
        let Some(cur) = self.cur else {
            self.show_toast("先载入一张图片", Tone::Info);
            return;
        };
        let (ow, oh) = self.out_size();
        let fmt = OutputFormat::from_config(&self.config.fmt);
        let suggested = suggested_output_name(&self.items[cur].name, ow, oh, fmt);
        let default_dir = self.default_save_dir();
        let chosen = match &mut self.pick_save {
            Some(f) => f(&suggested),
            None => {
                let label = if fmt == OutputFormat::Jpeg {
                    "JPEG 图片"
                } else {
                    "PNG 图片"
                };
                rfd::FileDialog::new()
                    .set_title("保存屏保")
                    .set_directory(&default_dir)
                    .set_file_name(&suggested)
                    .add_filter(label, &[fmt.ext()])
                    .save_file()
            }
        };
        let Some(path) = chosen else { return };
        if path.as_os_str().is_empty() {
            return;
        }
        let out_dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(std::path::Path::to_path_buf)
            .unwrap_or_else(|| default_dir.clone());
        let job = self.make_job(cur, &out_dir);
        let saved = render_job(&job)
            .and_then(|img| save_rendered(&img, fmt, &path).map_err(|e| e.to_string()));
        match saved {
            Ok(()) => {
                self.items[cur].done = true;
                let file_name = path
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.display().to_string());
                self.show_toast(format!("已保存 {ow}×{oh} · {file_name}"), Tone::Success);
                self.step_cur(1);
            }
            Err(err) => {
                let name = self.items[cur].name.clone();
                self.set_notice("保存失败", vec![format!("{name}：{err}")]);
            }
        }
    }
    pub fn on_export_all(&mut self) {
        if self.export_blocked() || self.edit.is_some() {
            return;
        }
        if self.items.is_empty() {
            self.show_toast("还没有图片", Tone::Info);
            return;
        }
        let initial = self.default_save_dir();
        let dir = match &mut self.pick_folder {
            Some(f) => f(),
            None => rfd::FileDialog::new()
                .set_title("选择输出目录")
                .set_directory(&initial)
                .pick_folder(),
        };
        let Some(dir) = dir else { return };
        if dir.as_os_str().is_empty() {
            return;
        }
        let out_str = dir.to_string_lossy().into_owned();
        if self.config.out_dir != out_str {
            self.config.out_dir = out_str;
            self.persist_config();
        }
        self.start_batch_export(dir);
    }

    fn draw_export_overlay(&self, _ui: &Ui, painter: &egui::Painter, t: &Tokens, screen: Rect) {
        let Some(st) = &self.export else { return };
        let ctx = painter.ctx();
        painter.rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha(120));
        let w = 430.0_f32.min(screen.width() - 60.0);
        let rect = Rect::from_center_size(screen.center(), Vec2::new(w, 148.0));
        painter.add(t.shadow.as_shape(rect, CornerRadius::same(18)));
        painter.rect_filled(rect, CornerRadius::same(18), t.glass_strong);
        painter.rect_stroke(
            rect,
            CornerRadius::same(18),
            Stroke::new(1.0, t.glass_stroke),
            StrokeKind::Inside,
        );
        painter.text(
            Pos2::new(rect.min.x + 22.0, rect.min.y + 30.0),
            Align2::LEFT_CENTER,
            "正在导出…",
            widgets::bold(16.0),
            t.text_primary,
        );
        let total = st.total.max(1);
        let raw_frac = (st.done as f32 / total as f32).clamp(0.0, 1.0);
        let frac = ctx.animate_value_with_time(egui::Id::unique("esm.export.frac"), raw_frac, 0.12);
        let count_text = format!("{} / {}", st.done, st.total);
        painter.text(
            Pos2::new(rect.max.x - 22.0, rect.min.y + 30.0),
            Align2::RIGHT_CENTER,
            count_text,
            widgets::bold(14.0),
            t.accent,
        );
        // Progress track + accent fill.
        let track = Rect::from_min_size(
            Pos2::new(rect.min.x + 22.0, rect.min.y + 52.0),
            Vec2::new(rect.width() - 44.0, 8.0),
        );
        painter.rect_filled(track, CornerRadius::same(255), t.track);
        let fill_w = (track.width() * frac).max(if st.done > 0 { 8.0 } else { 0.0 });
        if fill_w > 0.0 {
            painter.rect_filled(
                Rect::from_min_size(
                    track.min,
                    Vec2::new(fill_w.min(track.width()), track.height()),
                ),
                CornerRadius::same(255),
                t.accent,
            );
        }
        let cur_name = if st.current.is_empty() {
            "准备中…".to_owned()
        } else {
            st.current.clone()
        };
        painter.text(
            Pos2::new(rect.min.x + 22.0, rect.min.y + 82.0),
            Align2::LEFT_CENTER,
            widgets::fit_text(ctx, &cur_name, 12.5, rect.width() - 44.0),
            widgets::font(12.5),
            t.text_primary,
        );
        painter.text(
            Pos2::new(rect.min.x + 22.0, rect.min.y + 110.0),
            Align2::LEFT_CENTER,
            "固定 2 线程导出 · 完成或失败都会逐张报告，请稍候",
            widgets::font(11.0),
            t.text_muted,
        );
        let _ = t;
    }
}

// ---------- text helpers & static help content ----------

/// Greedy line wrapping for mixed CJK/Latin text using measured glyph widths.
pub fn wrap_lines(ctx: &egui::Context, text: &str, size: f32, max_w: f32) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        if para.is_empty() {
            out.push(String::new());
            continue;
        }
        let mut cur = String::new();
        for ch in para.chars() {
            let mut trial = cur.clone();
            trial.push(ch);
            if !cur.is_empty() && widgets::text_width(ctx, &trial, size) > max_w {
                out.push(cur);
                cur = ch.to_string();
            } else {
                cur = trial;
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    out
}

fn expand_help_text() -> String {
    [
        "【它做什么】",
        "相机直出、扫描件、网图，像素其实大多没跑满 0–255：暗部停在 20 上下，高光只到 235 左右。墨水屏的 16 级灰阶是固定铺在 0–255 上的，图只占了中间一段，等于把 16 级用成了 13 级。",
        "",
        "这个滑块把每张图自己的黑点 / 白点线性拉到 0 和 255。强度 0 = 完全不动，100 = 拉满，中间值是插值，所以它调的是「渐变程度」而不是开关。黑点白点是每张图各自按直方图算的（各裁掉两端 0.5% 的极端像素），不是全局统一参数。",
        "",
        "【各代面板建议值】",
        "Carta 1.0 及以前（Pearl / 早期，10–15:1）　80",
        "Carta 1.2（15:1，2016–2021 主力）　60–70",
        "Carta 1000　50–60",
        "Carta 1200（≈17:1，2021–2024 主力）　30–40",
        "Carta 1300（≈20:1，2023 至今）　10–20",
        "彩色 Kaleido 3（彩膜拉低反射率）　40–60",
        "",
        "老屏要拉得更狠，是因为面板对比度低、白态本来就发灰，16 级之间已经很挤，图再浪费一截就真糊成一片。新屏（1300）自带余量，轻推一点就够，拉过头反而削掉高光。",
        "",
        "【两个提醒】",
        "· 拉得越狠，16 级之间每级跳变越大。设备 256 级抖动如果是关着的，会出现更明显的色带——别盲拉，看着预览调。",
        "· 它不会凭空增加对比度，只是把图里已有的范围铺开。已经调过对比的图，拉满也几乎看不出变化。",
        "",
        "【快捷键】",
        "拖动画面：移动构图　　滚轮：以指针为中心缩放",
        "方向键：微调 1px（Shift 10px）　　A / D：上一张 / 下一张",
        "Ctrl + O：添加图片　　Delete：从列表移除当前图",
        "每张图的缩放与位置各自记住；「构图套用全部」把当前这张的构图中心与缩放复制给其余图片。",
    ]
    .join("\n")
}

fn keys_text() -> String {
    [
        "拖动画面　　移动构图",
        "滚轮　　　　以指针为中心缩放（100%–500%）",
        "方向键　　　微调 1px（按住 Shift 为 10px）",
        "A / D　　　 上一张 / 下一张",
        "Ctrl + O　　添加图片",
        "Delete　　　从列表移除当前图",
        "Esc　　　　 关闭弹层 / 取消编辑",
        "",
        "每张图的缩放与位置各自记住，切来切去不会丢。",
        "「构图套用全部」把当前这张的构图中心与缩放复制给所有图，适合同一个系列批量出图。",
    ]
    .join("\n")
}

impl Drop for EsmApp {
    fn drop(&mut self) {
        // Flush a pending debounced window-geometry write on exit.
        self.flush_pending_config();
    }
}

impl eframe::App for EsmApp {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}
