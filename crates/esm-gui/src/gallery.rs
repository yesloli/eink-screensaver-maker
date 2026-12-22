//! N02 设计画廊：`esm-gui --gallery`。
//!
//! 用同一套 `theme.rs` / `fonts.rs` / `widgets.rs` 画一页组件陈列，供与
//! `MangaResizeRust` 的界面并排核对设计语言（极光底、玻璃卡片、胶囊按钮、
//! 分段、开关、滑块、弹层、图标、语义色）。全部布局可无头运行（见
//! `tests/gallery.rs`），窗口只在显式 `--gallery` 时打开。

use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, Stroke, StrokeKind, Ui, Vec2};

use crate::theme::{self, ThemeMode, Tokens};
use crate::widgets::{self, HitMap, Icon, PillKind, PillSpec, SegTone, Tone};

const PAD_X: f32 = 22.0;
const TOP_Y: f32 = 14.0;
const TOP_H: f32 = 56.0;
const FOOT_H: f32 = 46.0;
const GAP: f32 = 14.0;

/// Painted names for the icon sheet.
const ICON_LIST: [(&str, Icon); 14] = [
    ("plus", Icon::Plus),
    ("sun", Icon::Sun),
    ("moon", Icon::Moon),
    ("folder", Icon::Folder),
    ("trash", Icon::Trash),
    ("check", Icon::Check),
    ("alert", Icon::Alert),
    ("book", Icon::Book),
    ("chevron_down", Icon::ChevronDown),
    ("chevron_up", Icon::ChevronUp),
    ("x", Icon::X),
    ("target", Icon::CircleTarget),
    ("rotate", Icon::Rotate),
    ("sliders", Icon::Sliders),
];

/// Device names shown by the dropdown demo (geometry only, no catalog yet).
const GALLERY_DEVICES: [&str; 3] = [
    "掌阅 iReader / Ocean 3 Plus / Ocean 4 Plus 典藏版",
    "掌阅 iReader / Ocean 5",
    "掌阅 iReader / Smart X 10 Pro",
];

/// State of the design gallery.
pub struct GalleryApp {
    pub theme: ThemeMode,
    pub hits: HitMap,
    /// Active index of the orientation segmented control.
    pub seg: usize,
    /// State of the demo switch.
    pub switch_on: bool,
    /// Value of the demo slider (`0..=100`).
    pub slider: i64,
    /// How many demo pill buttons were clicked.
    pub clicks: usize,
    /// Whether the demo dropdown popup is open.
    pub dropdown_open: bool,
    /// Chosen index in [`GALLERY_DEVICES`].
    pub device: usize,
    /// Last frame's dropdown trigger rect (popup anchors below it).
    dd_anchor: Rect,
}

impl Default for GalleryApp {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Light,
            hits: HitMap::default(),
            seg: 0,
            switch_on: true,
            slider: 40,
            clicks: 0,
            dropdown_open: false,
            device: 0,
            dd_anchor: Rect::NOTHING,
        }
    }
}

impl GalleryApp {
    pub fn new() -> Self {
        Self::default()
    }

    /// Run one headless frame (mirrors `GuiApp::run_frame` in MangaResizeRust).
    pub fn run_frame(&mut self, ctx: &egui::Context, input: egui::RawInput) -> egui::FullOutput {
        let mut out = ctx.run_ui(input, |ui| self.show(ui));
        out.textures_delta.clear();
        out
    }

    pub fn set_theme(&mut self, ctx: &egui::Context, mode: ThemeMode) {
        self.theme = mode;
        theme::apply_theme(ctx, mode);
    }

    pub fn toggle_theme(&mut self, ctx: &egui::Context) {
        self.set_theme(ctx, self.theme.toggled());
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let mut t = theme::tokens(self.theme);
        let screen = ui.max_rect();
        let painter = ui.painter().clone();
        theme::paint_backdrop(&painter, screen, &t);
        self.hits.clear();

        let topbar = Rect::from_min_size(
            Pos2::new(screen.min.x + PAD_X, screen.min.y + TOP_Y),
            Vec2::new((screen.width() - PAD_X * 2.0).max(10.0), TOP_H),
        );
        let footer = Rect::from_min_size(
            Pos2::new(screen.min.x + PAD_X, screen.max.y - TOP_Y - FOOT_H),
            Vec2::new((screen.width() - PAD_X * 2.0).max(10.0), FOOT_H),
        );

        if self.draw_topbar(ui, &painter, &t, topbar) {
            // Both palettes are pre-installed; the next repaint picks up the
            // new tokens everywhere.
            t = theme::tokens(self.theme);
            ctx.request_repaint();
        }

        let content = Rect::from_min_max(
            Pos2::new(screen.min.x + PAD_X, topbar.max.y + GAP),
            Pos2::new(screen.max.x - PAD_X, footer.min.y - GAP),
        );
        let col_w = ((content.width() - GAP) / 2.0).max(10.0);
        let row_h = ((content.height() - GAP) / 2.0).max(10.0);
        let cell = |c: usize, r: usize| {
            Rect::from_min_size(
                Pos2::new(
                    content.min.x + (col_w + GAP) * c as f32,
                    content.min.y + (row_h + GAP) * r as f32,
                ),
                Vec2::new(col_w, row_h),
            )
        };

        self.draw_palette_card(ui, &painter, &t, cell(0, 0));
        self.draw_buttons_card(ui, &painter, &t, cell(1, 0));
        let controls_cell = cell(0, 1);
        self.draw_controls_card(ui, &painter, &t, controls_cell);
        if self.dropdown_open {
            self.draw_dropdown_popup(ui, &t, controls_cell);
        }
        self.draw_icons_card(ui, &painter, &t, cell(1, 1));
        self.draw_footer(ui, &painter, &t, footer);
    }

    // ---- topbar ----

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

        // Right: theme toggle (in-memory only).
        let theme_rect =
            Rect::from_center_size(Pos2::new(rect.max.x - 28.0, cy), Vec2::new(36.0, 36.0));
        let (icon, tip) = match self.theme {
            ThemeMode::Light => (Icon::Moon, "切换到深色"),
            ThemeMode::Dark => (Icon::Sun, "切换到浅色"),
        };
        let mut toggled = false;
        if widgets::circle_icon_button(
            ui,
            painter,
            t,
            &mut self.hits,
            "gallery.theme",
            theme_rect,
            icon,
            Some(tip),
            true,
        ) {
            self.toggle_theme(&ctx);
            toggled = true;
        }

        // Left: brand mark + title + version pill.
        let mark = Rect::from_min_size(
            Pos2::new(rect.min.x + 12.0, cy - 18.0),
            Vec2::new(36.0, 36.0),
        );
        painter.add(t.shadow.as_shape(mark, CornerRadius::same(12)));
        painter.rect_filled(mark, CornerRadius::same(12), t.accent);
        widgets::draw_icon(painter, Icon::Book, mark.center(), 20.0, Color32::WHITE);

        let title = "墨水屏阅读器屏保制作";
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
        painter.rect_filled(ver_rect, tokens_pill(), t.accent_soft);
        painter.text(
            ver_rect.center(),
            Align2::CENTER_CENTER,
            &ver_text,
            widgets::font(10.0),
            t.accent,
        );
        // Center: page label badge.
        let label = "设计画廊 · N02";
        let lw = widgets::text_width(&ctx, label, 11.0) + 24.0;
        let label_rect =
            Rect::from_center_size(Pos2::new(rect.center().x, cy), Vec2::new(lw, 24.0));
        painter.rect_filled(label_rect, tokens_pill(), t.neutral_soft);
        painter.text(
            label_rect.center(),
            Align2::CENTER_CENTER,
            label,
            widgets::font(11.0),
            t.text_secondary,
        );
        toggled
    }

    // ---- cards ----

    fn card(ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect, title: &str) -> Rect {
        widgets::glass_card(painter, rect, t, false);
        painter.text(
            Pos2::new(rect.min.x + 18.0, rect.min.y + 22.0),
            Align2::LEFT_CENTER,
            title,
            widgets::bold(14.0),
            t.text_primary,
        );
        let _ = ui;
        Rect::from_min_max(
            Pos2::new(rect.min.x + 18.0, rect.min.y + 44.0),
            Pos2::new(rect.max.x - 18.0, rect.max.y - 14.0),
        )
    }

    fn draw_palette_card(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect) {
        let inner = Self::card(ui, painter, t, rect, "色板与语义色");
        let ctx = ui.ctx().clone();
        let x = inner.min.x;
        let mut y = inner.min.y + 10.0;

        // Text levels.
        painter.text(
            Pos2::new(x, y + 10.0),
            Align2::LEFT_CENTER,
            "主文字 20 号 · 墨水屏阅读器",
            widgets::bold(20.0),
            t.text_primary,
        );
        painter.text(
            Pos2::new(x, y + 38.0),
            Align2::LEFT_CENTER,
            "次要文字 15 号 · 保存这张 / 导出全部",
            widgets::font(15.0),
            t.text_secondary,
        );
        painter.text(
            Pos2::new(x, y + 60.0),
            Align2::LEFT_CENTER,
            "弱化文字 12 号 · 固定 2 线程，PNG / JPG q93",
            widgets::font(12.0),
            t.text_muted,
        );
        y += 84.0;

        // Semantic swatches.
        let swatches: [(Color32, &str); 5] = [
            (t.accent, "强调"),
            (t.success, "成功"),
            (t.warning, "警告"),
            (t.danger, "危险"),
            (t.neutral_text, "中性"),
        ];
        let sw = 30.0;
        let step = 76.0;
        for (i, (color, label)) in swatches.iter().enumerate() {
            let r = Rect::from_min_size(Pos2::new(x + step * i as f32, y), Vec2::splat(sw));
            painter.add(t.shadow.as_shape(r, CornerRadius::same(8)));
            painter.rect_filled(r, CornerRadius::same(8), *color);
            painter.text(
                Pos2::new(r.center().x, r.max.y + 12.0),
                Align2::CENTER_CENTER,
                *label,
                widgets::font(11.0),
                t.text_secondary,
            );
        }
        y += sw + 34.0;

        // Badges.
        let badges: [(&str, Tone, bool); 5] = [
            ("就绪", Tone::Accent, true),
            ("已完成", Tone::Success, true),
            ("需注意", Tone::Warning, true),
            ("失败", Tone::Danger, true),
            ("等待中", Tone::Neutral, false),
        ];
        let mut bx = x;
        for (text, tone, dot) in badges {
            let w = widgets::badge_width(&ctx, text, dot);
            let br = Rect::from_min_size(Pos2::new(bx, y), Vec2::new(w, 22.0));
            widgets::badge(painter, br, t, text, tone, dot);
            bx = br.max.x + 8.0;
        }
        y += 40.0;

        // Glass tiles.
        let tiles = [("普通玻璃", t.glass), ("强玻璃", t.glass_strong)];
        let tw = ((inner.width() - 12.0) / 2.0).max(10.0);
        for (i, (label, fill)) in tiles.iter().enumerate() {
            let r = Rect::from_min_size(
                Pos2::new(x + (tw + 12.0) * i as f32, y),
                Vec2::new(tw, (inner.max.y - y).clamp(18.0, 60.0)),
            );
            widgets::glass_tile(painter, r, t, *fill, t.tile());
            painter.text(
                r.center(),
                Align2::CENTER_CENTER,
                *label,
                widgets::font(12.0),
                t.text_secondary,
            );
        }
    }

    fn draw_buttons_card(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect) {
        let inner = Self::card(ui, painter, t, rect, "胶囊按钮");
        let bw = ((inner.width() - 12.0) / 2.0).max(10.0);
        let bh = 34.0;
        let specs: [(&str, &str, PillKind); 8] = [
            ("gallery.btn.primary", "导出全部", PillKind::Primary),
            ("gallery.btn.ghost", "保存这张", PillKind::Ghost),
            ("gallery.btn.quiet", "重置构图", PillKind::Quiet),
            ("gallery.btn.danger", "移除所选", PillKind::Danger),
            ("gallery.btn.primary.off", "导出全部", PillKind::Primary),
            ("gallery.btn.ghost.off", "保存这张", PillKind::Ghost),
            ("gallery.btn.quiet.off", "重置构图", PillKind::Quiet),
            ("gallery.btn.danger.off", "移除所选", PillKind::Danger),
        ];
        let mut y = inner.min.y + 8.0;
        for (i, (id, label, kind)) in specs.iter().enumerate() {
            // Two columns × four rows; the lower four are the disabled states.
            let col = i % 2;
            let r = Rect::from_min_size(
                Pos2::new(inner.min.x + (bw + 12.0) * col as f32, y),
                Vec2::new(bw, bh),
            );
            let enabled = i < 4;
            if widgets::pill_button(
                ui,
                painter,
                t,
                &mut self.hits,
                r,
                PillSpec {
                    id,
                    label,
                    kind: *kind,
                    enabled,
                    tooltip: Some(if enabled { label } else { "禁用态" }),
                },
            ) {
                self.clicks += 1;
            }
            if col == 1 {
                y += bh + 10.0;
            }
        }
    }

    fn draw_controls_card(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect) {
        let inner = Self::card(ui, painter, t, rect, "分段 · 开关 · 滑块 · 下拉");
        let x = inner.min.x;
        let mut y = inner.min.y + 6.0;

        // Segmented orientation control.
        painter.text(
            Pos2::new(x, y + 10.0),
            Align2::LEFT_CENTER,
            "方向",
            widgets::font(12.0),
            t.text_secondary,
        );
        let seg_rect = Rect::from_min_size(Pos2::new(x + 52.0, y), Vec2::new(148.0, 36.0));
        let options = [("portrait", "竖屏"), ("landscape", "横屏")];
        if let Some(i) = widgets::segmented(
            ui,
            painter,
            t,
            &mut self.hits,
            "gallery.seg",
            seg_rect,
            &options,
            self.seg,
            true,
            SegTone::Subtle,
        ) {
            self.seg = i;
        }
        y += 48.0;

        // Switch.
        let track = Rect::from_min_size(Pos2::new(x, y), Vec2::new(44.0, 26.0));
        if widgets::switch(
            ui,
            painter,
            t,
            &mut self.hits,
            "gallery.switch",
            track,
            self.switch_on,
            true,
            Some("导出完成后自动跳到下一张"),
        ) {
            self.switch_on = !self.switch_on;
        }
        painter.text(
            Pos2::new(track.max.x + 10.0, track.center().y),
            Align2::LEFT_CENTER,
            "导出后自动跳到下一张",
            widgets::font(12.5),
            t.text_primary,
        );
        y += 44.0;

        // Slider.
        painter.text(
            Pos2::new(x, y + 10.0),
            Align2::LEFT_CENTER,
            "扩展黑白点",
            widgets::font(12.0),
            t.text_secondary,
        );
        let val_text = format!("{}%", self.slider);
        painter.text(
            Pos2::new(inner.max.x, y + 10.0),
            Align2::RIGHT_CENTER,
            &val_text,
            widgets::bold(12.0),
            t.text_primary,
        );
        let slider_rect =
            Rect::from_min_size(Pos2::new(x, y + 22.0), Vec2::new(inner.width(), 26.0));
        if let Some(v) = widgets::slider(
            ui,
            painter,
            t,
            &mut self.hits,
            "gallery.slider",
            slider_rect,
            self.slider,
            0,
            100,
            true,
            Some("拖动调整灰度动态范围"),
        ) {
            self.slider = v;
        }
        y += 60.0;

        // Dropdown trigger.
        painter.text(
            Pos2::new(x, y + 10.0),
            Align2::LEFT_CENTER,
            "机型",
            widgets::font(12.0),
            t.text_secondary,
        );
        let dd_rect = Rect::from_min_size(
            Pos2::new(x + 44.0, y),
            Vec2::new((inner.width() - 44.0).max(60.0), 34.0),
        );
        let resp = widgets::dropdown_trigger(
            ui,
            painter,
            t,
            &mut self.hits,
            "gallery.dd",
            dd_rect,
            GALLERY_DEVICES[self.device],
            Some("选择墨水屏机型"),
            true,
            self.dropdown_open,
        );
        self.dd_anchor = dd_rect;
        if resp.clicked() {
            self.dropdown_open = !self.dropdown_open;
        }
    }

    fn draw_dropdown_popup(&mut self, ui: &Ui, t: &Tokens, _anchor_card: Rect) {
        // Popup panel anchors below the trigger; it may slightly cross the
        // card edge into the grid gap, never outside the window.
        let w = 360.0_f32.min((self.dd_anchor.width()).max(200.0));
        let row_h = 34.0;
        let h = row_h * GALLERY_DEVICES.len() as f32 + 12.0;
        let rect = Rect::from_min_size(
            Pos2::new(self.dd_anchor.min.x, self.dd_anchor.max.y + 4.0),
            Vec2::new(w, h),
        );
        let ctx = ui.ctx().clone();
        let painter = ui.painter().clone();
        painter.add(t.shadow.as_shape(rect, t.popup()));
        painter.rect_filled(rect, t.popup(), t.popup_fill);
        painter.rect_stroke(
            rect,
            t.popup(),
            Stroke::new(1.0, t.glass_stroke),
            StrokeKind::Inside,
        );
        for (i, name) in GALLERY_DEVICES.iter().enumerate() {
            let r = Rect::from_min_size(
                Pos2::new(rect.min.x + 6.0, rect.min.y + 6.0 + row_h * i as f32),
                Vec2::new(w - 12.0, row_h),
            );
            let id = format!("gallery.dd.opt{i}");
            let resp = widgets::hit(ui, &id, r, &mut self.hits, name, None, true);
            if i == self.device {
                painter.rect_filled(r, t.input(), t.accent_soft);
            } else if resp.hovered() {
                painter.rect_filled(r, t.input(), t.neutral_soft);
            }
            let label = widgets::fit_text(&ctx, name, 12.0, r.width() - 24.0);
            painter.text(
                Pos2::new(r.min.x + 12.0, r.center().y),
                Align2::LEFT_CENTER,
                label,
                widgets::font(12.0),
                if i == self.device {
                    t.accent
                } else {
                    t.text_primary
                },
            );
            if resp.clicked() {
                self.device = i;
                self.dropdown_open = false;
            }
        }
    }

    fn draw_icons_card(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect) {
        let inner = Self::card(ui, painter, t, rect, "图标");
        let cols = 7usize;
        let cell_w = (inner.width() / cols as f32).max(10.0);
        let cell_h = ((inner.height() - 6.0) / 2.0).max(10.0);
        for (i, (name, icon)) in ICON_LIST.iter().enumerate() {
            let col = i % cols;
            let row = i / cols;
            let center = Pos2::new(
                inner.min.x + cell_w * (col as f32 + 0.5),
                inner.min.y + 6.0 + cell_h * (row as f32 + 0.5),
            );
            let btn = Rect::from_center_size(center, Vec2::splat(38.0));
            let id = format!("gallery.icon.{i}");
            widgets::circle_icon_button(
                ui,
                painter,
                t,
                &mut self.hits,
                &id,
                btn,
                *icon,
                Some(name),
                true,
            );
            painter.text(
                Pos2::new(center.x, btn.max.y + 11.0),
                Align2::CENTER_CENTER,
                *name,
                widgets::font(10.0),
                t.text_muted,
            );
        }
    }

    fn draw_footer(&mut self, ui: &Ui, painter: &egui::Painter, t: &Tokens, rect: Rect) {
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
        let dot_color = widgets::tone_fg(t, Tone::Success);
        painter.circle_filled(Pos2::new(rect.min.x + 20.0, cy), 4.0, dot_color);
        painter.text(
            Pos2::new(rect.min.x + 32.0, cy),
            Align2::LEFT_CENTER,
            "就绪 · 设计画廊（N02）",
            widgets::font(12.5),
            t.text_primary,
        );

        let mode_text = match self.theme {
            ThemeMode::Light => "浅色模式",
            ThemeMode::Dark => "深色模式",
        };
        let stat_text = if self.clicks > 0 {
            format!("已点击按钮 {} 次 · {}", self.clicks, mode_text)
        } else {
            format!("旋钮 {} · 分段 {} · {}", self.slider, self.seg, mode_text)
        };
        painter.text(
            Pos2::new(rect.max.x - 18.0, cy),
            Align2::RIGHT_CENTER,
            widgets::fit_text(ui.ctx(), &stat_text, 11.5, rect.width() * 0.45),
            widgets::font(11.5),
            t.text_muted,
        );
    }
}

/// Pill radius helper (keeps call sites terse).
fn tokens_pill() -> CornerRadius {
    CornerRadius::same(255)
}
