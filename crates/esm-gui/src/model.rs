//! Pure application model shared by the GUI shell and headless tests.
//!
//! No egui types live here: gallery items, composition math (pan / zoom /
//! size-change reframing), thumbnail / preview-base loading and path dedupe.
//! The formulas mirror the old Python `crop_studio.py` (`center`, `clamp_pos`,
//! `_after_size_change`, `apply_to_all`) byte for byte in behaviour.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use esm_core::decode::decode_rgb8;
use esm_core::render::{
    center_offsets, clamp_offsets, cover_box, cover_scale, level_points_rgb, preview_base,
    resize_crop_rgb, LEVEL_CLIP,
};
use image::RgbImage;

/// Thumbnail edge in the image strip (old Python `TH = 62`).
pub const THUMB: u32 = 62;
/// Zoom bounds (old Python slider 100–500 %).
pub const ZOOM_MIN: f64 = 1.0;
pub const ZOOM_MAX: f64 = 5.0;

/// Accepted image extensions (lower-case, with dot). `.heic/.heif` from the old
/// picker are intentionally dropped: the built-in Rust decoder cannot read them
/// and would only report them as failed files.
pub const IMG_EXTS: &[&str] = &[
    ".jpg", ".jpeg", ".jfif", ".png", ".webp", ".bmp", ".tif", ".tiff", ".gif",
];

/// Preview base (≤2600 px long side) + its histogram black/white points.
#[derive(Debug)]
pub struct BaseCache {
    pub rgb: RgbImage,
    pub lo: i32,
    pub hi: i32,
}

/// One loaded gallery image with its own remembered composition.
#[derive(Debug)]
pub struct GalleryItem {
    pub path: PathBuf,
    /// Display name (file name).
    pub name: String,
    /// Normalized absolute path, used for dedupe / caches.
    pub key: String,
    pub iw: u32,
    pub ih: u32,
    pub zoom: f64,
    pub tx: f64,
    pub ty: f64,
    /// Export succeeded in this session (strip check-mark / counts).
    pub done: bool,
    /// 62×62 cover thumbnail (RGB8).
    pub thumb: Option<RgbImage>,
    /// Preview base; kept only for the current item and its neighbours
    /// (plan §2.2), reloaded on demand.
    pub base: Option<BaseCache>,
}

impl GalleryItem {
    /// Reset to cover + centred (`do_fit` / initial placement).
    pub fn fit(&mut self, ow: u32, oh: u32) {
        self.zoom = 1.0;
        let (tx, ty) = center_offsets(self.iw, self.ih, ow, oh, 1.0);
        self.tx = tx;
        self.ty = ty;
    }

    /// Clamp offsets so the picture never leaves the frame.
    pub fn clamp(&mut self, ow: u32, oh: u32) {
        let (tx, ty) = clamp_offsets(self.iw, self.ih, ow, oh, self.zoom, self.tx, self.ty);
        self.tx = tx;
        self.ty = ty;
    }

    /// Nudge by output-pixel deltas (`nudge` in old code).
    pub fn nudge(&mut self, ow: u32, oh: u32, dx: f64, dy: f64) {
        self.tx += dx;
        self.ty += dy;
        self.clamp(ow, oh);
    }

    /// Zoom to `zoom` keeping the output-space point `(ax, ay)` fixed on screen
    /// (wheel around pointer / slider around output centre).
    pub fn zoom_to(&mut self, ow: u32, oh: u32, zoom: f64, ax: f64, ay: f64) {
        let z = zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        if (z - self.zoom).abs() < 1e-9 {
            return;
        }
        let ratio = z / self.zoom;
        self.tx = ax - (ax - self.tx) * ratio;
        self.ty = ay - (ay - self.ty) * ratio;
        self.zoom = z;
        self.clamp(ow, oh);
    }

    /// Keep the relative composition centre when the output size changes
    /// (old `_after_size_change`).
    pub fn reframe(&mut self, old: (u32, u32), new: (u32, u32)) {
        if old == new || old.0 == 0 || old.1 == 0 {
            return;
        }
        let so = cover_scale(self.iw, self.ih, old.0, old.1) * self.zoom;
        let ncx = (old.0 as f64 / 2.0 - self.tx) / (self.iw as f64 * so);
        let ncy = (old.1 as f64 / 2.0 - self.ty) / (self.ih as f64 * so);
        let sn = cover_scale(self.iw, self.ih, new.0, new.1) * self.zoom;
        self.tx = new.0 as f64 / 2.0 - ncx * self.iw as f64 * sn;
        self.ty = new.1 as f64 / 2.0 - ncy * self.ih as f64 * sn;
        self.clamp(new.0, new.1);
    }

    /// Snapshot of the view fields used to copy a composition between items.
    pub fn view(&self) -> ViewSnapshot {
        ViewSnapshot {
            iw: self.iw,
            ih: self.ih,
            zoom: self.zoom,
            tx: self.tx,
            ty: self.ty,
        }
    }

    /// Copy zoom + composition centre from a snapshot (`apply_to_all`).
    pub fn copy_view_from_snapshot(&mut self, src: &ViewSnapshot, ow: u32, oh: u32) {
        if ow == 0 || oh == 0 {
            return;
        }
        let s = cover_scale(src.iw, src.ih, ow, oh) * src.zoom;
        let ncx = (ow as f64 / 2.0 - src.tx) / (src.iw as f64 * s);
        let ncy = (oh as f64 / 2.0 - src.ty) / (src.ih as f64 * s);
        self.zoom = src.zoom.clamp(ZOOM_MIN, ZOOM_MAX);
        let sn = cover_scale(self.iw, self.ih, ow, oh) * self.zoom;
        self.tx = ow as f64 / 2.0 - ncx * self.iw as f64 * sn;
        self.ty = oh as f64 / 2.0 - ncy * self.ih as f64 * sn;
        self.clamp(ow, oh);
    }

    /// Copy zoom + composition centre from `src` (`apply_to_all`).
    pub fn copy_view_from(&mut self, src: &GalleryItem, ow: u32, oh: u32) {
        self.copy_view_from_snapshot(&src.view(), ow, oh);
    }

    /// Whether the base cache is loaded.
    pub fn has_base(&self) -> bool {
        self.base.is_some()
    }

    /// Drop the base buffer (keeps geometry and thumbnail).
    pub fn drop_base(&mut self) {
        self.base = None;
    }
}

/// Lightweight copy of an item's view fields (for `apply_to_all`).
#[derive(Debug, Clone, Copy)]
pub struct ViewSnapshot {
    pub iw: u32,
    pub ih: u32,
    pub zoom: f64,
    pub tx: f64,
    pub ty: f64,
}

/// Normalized key for dedupe: canonical absolute path, `\\?\` stripped, `/`→`\`,
/// lower-case (Windows is case-insensitive, old `normcase(abspath)`).
pub fn norm_key(path: &Path) -> String {
    let resolved = std::fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        }
    });
    let s = resolved.to_string_lossy().replace('/', "\\");
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    s.to_lowercase()
}

/// True when `path` has a supported image extension (case-insensitive).
pub fn is_image_path(path: &Path) -> bool {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    IMG_EXTS.iter().any(|ext| name.ends_with(ext))
}

/// 62×62 cover thumbnail (round corners / selection ring are drawn by the UI).
fn make_thumb(rgb: &RgbImage) -> RgbImage {
    let (w, h) = rgb.dimensions();
    let (cx, cy) = center_offsets(w, h, THUMB, THUMB, 1.0);
    let cb = cover_box(w, h, THUMB, THUMB, 1.0, cx, cy);
    resize_crop_rgb(rgb, THUMB, THUMB, cb)
}

/// Load one image: decode → thumbnail → preview base (≤2600) → levels → centre.
/// Returns a human-readable Chinese error on unreadable files.
pub fn load_item(path: &Path, ow: u32, oh: u32) -> Result<GalleryItem, String> {
    let rgb = decode_rgb8(path).map_err(|e| e.to_string())?;
    let (iw, ih) = rgb.dimensions();
    if iw == 0 || ih == 0 {
        return Err("空图片".to_owned());
    }
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let thumb = make_thumb(&rgb);
    let base_rgb = preview_base(&rgb);
    let (lo, hi) = level_points_rgb(&base_rgb, LEVEL_CLIP);
    let mut item = GalleryItem {
        path: path.to_path_buf(),
        name,
        key: norm_key(path),
        iw,
        ih,
        zoom: 1.0,
        tx: 0.0,
        ty: 0.0,
        done: false,
        thumb: Some(thumb),
        base: Some(BaseCache {
            rgb: base_rgb,
            lo,
            hi,
        }),
    };
    item.fit(ow, oh);
    Ok(item)
}

/// Rebuild only the preview base + levels for an item whose base was evicted.
pub fn reload_base(item: &mut GalleryItem) -> Result<(), String> {
    if item.base.is_some() {
        return Ok(());
    }
    let rgb = decode_rgb8(&item.path).map_err(|e| e.to_string())?;
    let base_rgb = preview_base(&rgb);
    let (lo, hi) = level_points_rgb(&base_rgb, LEVEL_CLIP);
    // Dimensions may have changed if the file was replaced on disk: refresh.
    let (iw, ih) = rgb.dimensions();
    item.iw = iw;
    item.ih = ih;
    item.base = Some(BaseCache {
        rgb: base_rgb,
        lo,
        hi,
    });
    Ok(())
}

/// Aspect-fit a `ow × oh` output into `(avail_w, avail_h)` (old `_fit_canvas`).
pub fn fit_canvas(out_w: u32, out_h: u32, avail_w: f32, avail_h: f32) -> (f32, f32) {
    let aw = avail_w.max(1.0);
    let ah = avail_h.max(1.0);
    let r = out_w.max(1) as f32 / out_h.max(1) as f32;
    if aw / ah > r {
        let h = ah;
        (h * r, h)
    } else {
        let w = aw;
        (w, w / r)
    }
}

/// Result of adding a batch of paths to the gallery.
#[derive(Debug, Default)]
pub struct InsertOutcome {
    pub added: usize,
    pub skipped_dupes: usize,
    pub failed: Vec<(String, String)>,
}

/// Filter + dedupe + load a list of candidate paths. Directory entries are NOT
/// expanded here (the caller passes files; drop/folder helpers expand).
/// `existing` holds normalized keys already in the gallery.
pub fn build_items(
    candidates: &[PathBuf],
    existing: &BTreeSet<String>,
    ow: u32,
    oh: u32,
) -> (Vec<GalleryItem>, InsertOutcome) {
    let mut seen = existing.clone();
    let mut out = Vec::new();
    let mut res = InsertOutcome::default();
    for path in candidates {
        if !is_image_path(path) {
            continue;
        }
        let key = norm_key(path);
        if seen.contains(&key) {
            res.skipped_dupes += 1;
            continue;
        }
        match load_item(path, ow, oh) {
            Ok(item) => {
                seen.insert(key);
                out.push(item);
                res.added += 1;
            }
            Err(err) => {
                res.failed.push((
                    path.file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string()),
                    err,
                ));
            }
        }
    }
    (out, res)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_canvas_matches_aspect() {
        let (w, h) = fit_canvas(1440, 1920, 600.0, 400.0);
        assert!((h - 400.0).abs() < 1e-3);
        assert!((w - 300.0).abs() < 1e-3);
        let (w2, h2) = fit_canvas(1680, 1264, 600.0, 400.0);
        assert!((h2 - 400.0).abs() < 1e-3, "h2={h2}");
        assert!((w2 - 400.0 * 1680.0 / 1264.0).abs() < 1e-2, "w2={w2}");
        let (w3, h3) = fit_canvas(1440, 1920, 1.0, 1.0);
        assert!(w3 > 0.0 && h3 > 0.0);
    }

    #[test]
    fn image_extension_check_is_case_insensitive() {
        assert!(is_image_path(Path::new("a.PNG")));
        assert!(is_image_path(Path::new("dir/b.JpEg")));
        assert!(is_image_path(Path::new("x.webp")));
        assert!(!is_image_path(Path::new("readme.txt")));
        assert!(!is_image_path(Path::new("noext")));
    }

    #[test]
    fn norm_key_is_stable_for_relative_and_absolute() {
        let cwd = std::env::current_dir().unwrap();
        let a = cwd.join("Cargo.toml");
        let b = PathBuf::from("./Cargo.toml");
        assert_eq!(norm_key(&a), norm_key(&b));
        assert!(norm_key(&a).ends_with("cargo.toml"));
    }
}
