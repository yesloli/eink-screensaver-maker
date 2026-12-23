//! 渲染内核（N06）：cover 构图、fractional crop + Lanczos3、灰度、黑白点、
//! LUT、预览底图。
//!
//! 与旧版 `crop_studio.py` 的 `cover_scale` / `clamp_pos` / `center` /
//! `render_crop` / `level_points` / `tone_lut` / `build_lut` 逐项对齐：
//!
//! - 构图框 `(-tx/s, -ty/s, ow/s, oh/s)`，夹到原图范围；退化时按旧版退成 1px。
//! - 优先 `fast_image_resize` 的 `ResizeOptions::crop`（f64）+ Lanczos3；失败
//!   或越界回退 `image::imageops`（整数裁剪 + Lanczos3）。
//! - 先 RGB 缩放再转 8 位灰度（Pillow `convert("L")` 的 BT.601 整数系数）。
//! - `level_points` 在底图上两端各裁 0.5%，跨度 <8 退回 `(0, 255)`。
//! - `build_lut`：强度 `expand/100` 在原图与拉满间插值，`tone` 分支逐项照
//!   旧版公式（`(x/255)^0.96`、对比 1.06、偏移 +2.55）；彩色模式 LUT×3。

use std::path::Path;

use fast_image_resize::images::{Image as FrImage, ImageRef};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer};
use image::imageops::FilterType as ImageFilter;
use image::{GrayImage, Luma, Rgb, RgbImage};

use crate::decode::{decode_rgb8, ImageError};

/// 预览底图最长边（旧版 `MAX_BASE = 2600`）。
pub const MAX_BASE_SIDE: u32 = 2600;
/// 黑白点两端各裁掉的比例（旧版 `level_points(im, clip=0.005)`）。
pub const LEVEL_CLIP: f64 = 0.005;

/// 旧版 `cover_scale(iw, ih, ow, oh)`。
pub fn cover_scale(iw: u32, ih: u32, ow: u32, oh: u32) -> f64 {
    (f64::from(ow) / f64::from(iw)).max(f64::from(oh) / f64::from(ih))
}

/// 当前构图缩放：`cover_scale * zoom`。
pub fn view_scale(iw: u32, ih: u32, ow: u32, oh: u32, zoom: f64) -> f64 {
    cover_scale(iw, ih, ow, oh) * zoom
}

/// 旧版 `center(it, ow, oh)`：铺满并居中后的 `(tx, ty)`。
pub fn center_offsets(iw: u32, ih: u32, ow: u32, oh: u32, zoom: f64) -> (f64, f64) {
    let s = view_scale(iw, ih, ow, oh, zoom);
    (
        (f64::from(ow) - f64::from(iw) * s) / 2.0,
        (f64::from(oh) - f64::from(ih) * s) / 2.0,
    )
}

/// 旧版 `clamp_pos`：平移不露出空白（`tx ∈ [ow - iw*s, 0]`）。
pub fn clamp_offsets(
    iw: u32,
    ih: u32,
    ow: u32,
    oh: u32,
    zoom: f64,
    tx: f64,
    ty: f64,
) -> (f64, f64) {
    let s = view_scale(iw, ih, ow, oh, zoom);
    let w = f64::from(iw) * s;
    let h = f64::from(ih) * s;
    (
        tx.min(0.0).max(f64::from(ow) - w),
        ty.min(0.0).max(f64::from(oh) - h),
    )
}

/// 原图中的构图裁剪框（浮点坐标，来源像素单位）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropBox {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

/// 旧版 `render_crop` 的构图框计算（含夹取与 1px 退化处理）。
pub fn cover_box(iw: u32, ih: u32, ow: u32, oh: u32, zoom: f64, tx: f64, ty: f64) -> CropBox {
    let s = view_scale(iw, ih, ow, oh, zoom);
    let iw_f = f64::from(iw);
    let ih_f = f64::from(ih);
    let mut x0 = (-tx / s).max(0.0).min(iw_f);
    let mut y0 = (-ty / s).max(0.0).min(ih_f);
    let mut x1 = ((f64::from(ow) - tx) / s).max(x0).min(iw_f);
    let mut y1 = ((f64::from(oh) - ty) / s).max(y0).min(ih_f);
    if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
        // 构图被推到图外：退化成 1px（保留在画面内，避免 0 宽/越界）。
        x0 = x0.min((iw_f - 1.0).max(0.0));
        y0 = y0.min((ih_f - 1.0).max(0.0));
        x1 = (x0 + 1.0).min(iw_f);
        y1 = (y0 + 1.0).min(ih_f);
    }
    CropBox {
        left: x0,
        top: y0,
        width: (x1 - x0).max(0.0),
        height: (y1 - y0).max(0.0),
    }
}
/// `fast_image_resize` Lanczos3 缩放 RGB8（可带浮点裁剪框）。
fn resize_rgb_fast(src: &RgbImage, dw: u32, dh: u32, crop: Option<CropBox>) -> Option<RgbImage> {
    let (sw, sh) = src.dimensions();
    let src_view = ImageRef::new(sw, sh, src.as_raw().as_slice(), PixelType::U8x3).ok()?;
    let mut dst = FrImage::new(dw, dh, PixelType::U8x3);
    let mut opts = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(FilterType::Lanczos3));
    if let Some(c) = crop {
        opts = opts.crop(c.left, c.top, c.width, c.height);
    }
    let mut resizer = Resizer::new();
    resizer.resize(&src_view, &mut dst, &opts).ok()?;
    RgbImage::from_raw(dw, dh, dst.into_vec())
}

/// 回退路径：整数裁剪（四舍五入）+ `image::imageops::resize` Lanczos3。
fn resize_rgb_fallback(src: &RgbImage, dw: u32, dh: u32, crop: Option<CropBox>) -> RgbImage {
    let (sw, sh) = src.dimensions();
    let Some(c) = crop else {
        return image::imageops::resize(src, dw, dh, ImageFilter::Lanczos3);
    };
    let left = (c.left.round() as i64).clamp(0, i64::from(sw) - 1) as u32;
    let top = (c.top.round() as i64).clamp(0, i64::from(sh) - 1) as u32;
    let right =
        ((c.left + c.width).round() as i64).clamp(i64::from(left) + 1, i64::from(sw)) as u32;
    let bottom =
        ((c.top + c.height).round() as i64).clamp(i64::from(top) + 1, i64::from(sh)) as u32;
    let cropped = image::imageops::crop_imm(src, left, top, right - left, bottom - top).to_image();
    image::imageops::resize(&cropped, dw, dh, ImageFilter::Lanczos3)
}

/// 按裁剪框把 RGB 缩放到 `dw × dh`：优先 `fast_image_resize`，失败回退
/// `image::imageops`。
pub fn resize_crop_rgb(src: &RgbImage, dw: u32, dh: u32, crop: CropBox) -> RgbImage {
    if let Some(out) = resize_rgb_fast(src, dw, dh, Some(crop)) {
        return out;
    }
    resize_rgb_fallback(src, dw, dh, Some(crop))
}

/// 旧版 `im.convert("L")`：BT.601，整数公式
/// `(r*19595 + g*38470 + b*7471 + 32768) >> 16`（与 Pillow 逐像素一致）。
pub fn luma_pillow(rgb: &RgbImage) -> GrayImage {
    let (w, h) = rgb.dimensions();
    let mut out = GrayImage::new(w, h);
    for (dst, p) in out.pixels_mut().zip(rgb.pixels()) {
        let v =
            (u32::from(p[0]) * 19595 + u32::from(p[1]) * 38470 + u32::from(p[2]) * 7471 + 32768)
                >> 16;
        *dst = Luma([v as u8]);
    }
    out
}

/// 旧版 `level_points(im, clip=0.005)`：在灰度图上按直方图两端各裁
/// `clip` 比例找黑点/白点；跨度 <8 退回 `(0, 255)`（视为已跑满）。
pub fn level_points(gray: &GrayImage, clip: f64) -> (i32, i32) {
    let mut hist = [0u64; 256];
    for p in gray.pixels() {
        hist[p[0] as usize] += 1;
    }
    let total = (gray.width() as u64 * gray.height() as u64) as f64;
    if total <= 0.0 {
        return (0, 255);
    }
    let mut lo = 0i32;
    let mut acc = 0u64;
    for (v, h) in hist.iter().enumerate() {
        acc += *h;
        if acc as f64 / total >= clip {
            lo = v as i32;
            break;
        }
    }
    let mut hi = 255i32;
    let mut acc = 0u64;
    for (v, h) in hist.iter().enumerate().rev() {
        acc += *h;
        if acc as f64 / total >= clip {
            hi = v as i32;
            break;
        }
    }
    if hi - lo < 8 {
        (0, 255)
    } else {
        (lo, hi)
    }
}

/// RGB 图上的黑白点（先按 Pillow 灰度系数转 L 再统计，与旧版一致）。
pub fn level_points_rgb(rgb: &RgbImage, clip: f64) -> (i32, i32) {
    level_points(&luma_pillow(rgb), clip)
}

/// 旧版 `tone_lut()`：`eq=contrast=1.06:gamma=0.96:brightness=0.01` 的
/// 256 项查找表（公式逐项照旧版 `build_lut` 的 tone 分支）。
pub fn tone_lut() -> [u8; 256] {
    let mut lut = [0u8; 256];
    for (v, slot) in lut.iter_mut().enumerate() {
        *slot = tone_map(v as f64);
    }
    lut
}

fn tone_map(x: f64) -> u8 {
    let mut y = (x / 255.0).powf(0.96) * 255.0;
    y = (y - 128.0) * 1.06 + 128.0 + 2.55;
    y.round().clamp(0.0, 255.0) as u8
}

/// 旧版 `build_lut(lo, hi, expand, tone)`：把「扩展黑白点」+「轻微提对比」
/// 合成 256 项 LUT；两个参数都中性时返回 `None`（调用方跳过 point）。
pub fn build_lut(lo: i32, hi: i32, expand: i64, tone: bool) -> Option<[u8; 256]> {
    let s = expand.clamp(0, 100) as f64 / 100.0;
    if s <= 0.0 && !tone {
        return None;
    }
    let span = f64::from(hi - lo);
    let lo_f = f64::from(lo);
    let mut lut = [0u8; 256];
    for (v, slot) in lut.iter_mut().enumerate() {
        let mut x = v as f64;
        if s > 0.0 && span >= 8.0 {
            let t = ((x - lo_f) * 255.0 / span).clamp(0.0, 255.0);
            x += (t - x) * s;
        }
        if tone {
            *slot = tone_map(x);
        } else {
            *slot = x.round().clamp(0.0, 255.0) as u8;
        }
    }
    Some(lut)
}
/// 对灰度图应用 256 项 LUT（旧版 `out.point(lut)`）。
pub fn apply_lut_gray(gray: &GrayImage, lut: &[u8; 256]) -> GrayImage {
    let (w, h) = gray.dimensions();
    let mut out = GrayImage::new(w, h);
    for (dst, p) in out.pixels_mut().zip(gray.pixels()) {
        *dst = Luma([lut[p[0] as usize]]);
    }
    out
}

/// 对 RGB 图逐通道应用同一张 LUT（旧版 `out.point(lut * 3)`）。
pub fn apply_lut_rgb(rgb: &RgbImage, lut: &[u8; 256]) -> RgbImage {
    let (w, h) = rgb.dimensions();
    let mut out = RgbImage::new(w, h);
    for (dst, p) in out.pixels_mut().zip(rgb.pixels()) {
        *dst = Rgb([lut[p[0] as usize], lut[p[1] as usize], lut[p[2] as usize]]);
    }
    out
}

/// 旧版 `Item.base`：最长边 > [`MAX_BASE_SIDE`] 时按比例缩到 2600 以内
/// （`bw = max(1, round(iw * f))`，Lanczos3）；否则原样返回。
pub fn preview_base(rgb: &RgbImage) -> RgbImage {
    let (iw, ih) = rgb.dimensions();
    let longest = iw.max(ih);
    if longest <= MAX_BASE_SIDE {
        return rgb.clone();
    }
    let f = f64::from(MAX_BASE_SIDE) / f64::from(longest);
    let bw = (f64::from(iw) * f).round().max(1.0) as u32;
    let bh = (f64::from(ih) * f).round().max(1.0) as u32;
    if let Some(out) = resize_rgb_fast(rgb, bw, bh, None) {
        return out;
    }
    resize_rgb_fallback(rgb, bw, bh, None)
}

/// 在预览底图上算黑白点并合成 LUT（默认 `expand=40, tone=true` 即旧版默认）。
pub fn preview_lut(base: &RgbImage, expand: i64, tone: bool) -> Option<[u8; 256]> {
    let (lo, hi) = level_points_rgb(base, LEVEL_CLIP);
    build_lut(lo, hi, expand, tone)
}

/// 一次导出渲染的参数（构图由 `zoom` / `tx` / `ty` 给出，与旧版一致）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderParams {
    pub ow: u32,
    pub oh: u32,
    pub zoom: f64,
    pub tx: f64,
    pub ty: f64,
    /// `true` → 8 位灰度 L8；`false` → RGB8。
    pub gray: bool,
    /// 在底图上算出的 256 项 LUT；`None` 跳过 point。
    pub lut: Option<[u8; 256]>,
}

/// 渲染结果（8 位灰度或 RGB8，尺寸恒为 `ow × oh`）。
#[derive(Debug, Clone, PartialEq)]
pub enum RenderedImage {
    Gray(GrayImage),
    Rgb(RgbImage),
}

impl RenderedImage {
    pub fn dimensions(&self) -> (u32, u32) {
        match self {
            Self::Gray(g) => g.dimensions(),
            Self::Rgb(r) => r.dimensions(),
        }
    }
}

/// 旧版 `render_crop` 的纯像素部分：先 RGB 缩放（cover + Lanczos3），
/// 再按 `gray` 转 L 并应用 LUT（彩色模式 LUT×3）。
pub fn render_from_rgb(src: &RgbImage, p: &RenderParams) -> RenderedImage {
    let (iw, ih) = src.dimensions();
    let cb = cover_box(iw, ih, p.ow, p.oh, p.zoom, p.tx, p.ty);
    let resized = resize_crop_rgb(src, p.ow, p.oh, cb);
    if p.gray {
        let mut g = luma_pillow(&resized);
        if let Some(lut) = &p.lut {
            g = apply_lut_gray(&g, lut);
        }
        RenderedImage::Gray(g)
    } else {
        let out = match &p.lut {
            Some(lut) => apply_lut_rgb(&resized, lut),
            None => resized,
        };
        RenderedImage::Rgb(out)
    }
}

/// 完整导出链：重新打开原图 → N05 前处理 → 渲染。
pub fn render_path(path: &Path, p: &RenderParams) -> Result<RenderedImage, ImageError> {
    let rgb = decode_rgb8(path)?;
    Ok(render_from_rgb(&rgb, p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("fixtures")
            .join("images")
    }

    fn approx(a: f64, b: f64, tol: f64) -> bool {
        (a - b).abs() <= tol
    }

    #[test]
    fn cover_math_matches_python_formulas() {
        // 320x240 -> 758x1024: s = max(758/320, 1024/240) = 1024/240.
        let s = cover_scale(320, 240, 758, 1024);
        assert!(approx(s, 1024.0 / 240.0, 1e-12));
        assert!(approx(view_scale(320, 240, 758, 1024, 1.5), s * 1.5, 1e-12));

        let (tx, ty) = center_offsets(320, 240, 758, 1024, 1.0);
        assert!(approx(tx, -303.666_666_666_666_7, 1e-9), "tx={tx}");
        assert!(approx(ty, 0.0, 1e-12));

        // Landscape swap: 758x1024 in 1024x758.
        assert!(!approx(
            center_offsets(758, 1024, 1024, 758, 1.0).0,
            1e9,
            1e-3
        ));
    }

    #[test]
    fn clamp_offsets_prevents_blank_borders() {
        let (tx, ty) = clamp_offsets(320, 240, 758, 1024, 1.0, 500.0, 500.0);
        assert_eq!((tx, ty), (0.0, 0.0));
        let (tx, ty) = clamp_offsets(320, 240, 758, 1024, 1.0, -1e6, -1e6);
        let s = cover_scale(320, 240, 758, 1024);
        assert!(approx(tx, 758.0 - 320.0 * s, 1e-9));
        assert!(approx(ty, 1024.0 - 240.0 * s, 1e-9));
        // Inside range is preserved.
        let (tx, ty) = clamp_offsets(320, 240, 758, 1024, 2.0, -100.0, -50.0);
        assert_eq!((tx, ty), (-100.0, -50.0));
    }

    #[test]
    fn cover_box_fractional_and_degenerate() {
        let (tx, ty) = center_offsets(320, 240, 758, 1024, 1.0);
        let cb = cover_box(320, 240, 758, 1024, 1.0, tx, ty);
        assert!(approx(cb.left, 71.171875, 1e-9), "left={}", cb.left);
        assert!(approx(cb.top, 0.0, 1e-12));
        assert!(approx(cb.width, 177.65625, 1e-9), "w={}", cb.width);
        assert!(approx(cb.height, 240.0, 1e-9));

        // Off-centre zoom 1.5 on 1072x1448 gives non-integer source bounds.
        let (ow, oh) = (1072u32, 1448u32);
        let s = view_scale(320, 240, ow, oh, 1.5);
        let tx = (f64::from(ow) - 320.0 * s) / 2.0 - 37.5;
        let ty = (f64::from(oh) - 240.0 * s) / 2.0 + 21.25;
        let cb = cover_box(320, 240, ow, oh, 1.5, tx, ty);
        assert!(cb.left > 0.0 && cb.top > 0.0);
        assert!(cb.left.fract() != 0.0 || cb.top.fract() != 0.0);
        assert!(cb.left + cb.width <= 320.0 + 1e-9);
        assert!(cb.top + cb.height <= 240.0 + 1e-9);

        // Pushed far off-screen: still a valid >=1px box inside the source.
        let cb = cover_box(320, 240, 758, 1024, 1.0, -1e6, -1e6);
        assert!(cb.width >= 1.0 && cb.height >= 1.0);
        assert!(cb.left >= 0.0 && cb.top >= 0.0);
        assert!(cb.left + cb.width <= 320.0 + 1e-9);
        assert!(cb.top + cb.height <= 240.0 + 1e-9);

        // Extreme positive offsets clamp to the top-left corner.
        let cb = cover_box(320, 240, 758, 1024, 1.0, 1e6, 1e6);
        assert_eq!((cb.left, cb.top), (0.0, 0.0));
        assert!(cb.width >= 1.0 && cb.height >= 1.0);
    }

    #[test]
    fn luma_matches_pillow_bt601() {
        let mut img = RgbImage::new(6, 1);
        let src = [
            [255u8, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [12, 34, 56],
            [200, 100, 50],
            [255, 255, 255],
        ];
        for (x, p) in src.iter().enumerate() {
            img.put_pixel(x as u32, 0, Rgb(*p));
        }
        let gray = luma_pillow(&img);
        let vals: Vec<u8> = gray.pixels().map(|p| p[0]).collect();
        assert_eq!(vals, vec![76, 150, 29, 30, 124, 255]);
    }

    fn gray_from(vals: &[u8], width: u32) -> GrayImage {
        let h = (vals.len() as u32) / width;
        GrayImage::from_fn(width, h, |x, y| Luma([vals[(y * width + x) as usize]]))
    }

    #[test]
    fn level_points_matches_python_rules() {
        // Uniform 0..255 gradient: clip 0.5% trims one pixel at each end.
        let grad: Vec<u8> = (0..=255u8).collect();
        let g = gray_from(&grad, 256);
        assert_eq!(level_points(&g, LEVEL_CLIP), (1, 254));

        // Flat 128: span < 8 -> (0, 255).
        let flat = vec![128u8; 256];
        assert_eq!(level_points(&gray_from(&flat, 16), LEVEL_CLIP), (0, 255));

        // Low-contrast band 100..=105: each value is >0.5% -> span 5 < 8.
        let band: Vec<u8> = (0..2560).map(|i| 100 + (i % 6) as u8).collect();
        assert_eq!(level_points(&gray_from(&band, 256), LEVEL_CLIP), (0, 255));

        // Wide band 100..=109 (10 levels) is reported as-is.
        let wide: Vec<u8> = (0..2560).map(|i| 100 + (i % 10) as u8).collect();
        assert_eq!(level_points(&gray_from(&wide, 256), LEVEL_CLIP), (100, 109));
    }

    #[test]
    fn tone_lut_matches_python_values() {
        let lut = tone_lut();
        let expected: [(usize, u8); 16] = [
            (0, 0),
            (16, 14),
            (32, 32),
            (48, 49),
            (64, 67),
            (80, 84),
            (96, 101),
            (112, 118),
            (128, 134),
            (144, 151),
            (160, 168),
            (176, 184),
            (192, 201),
            (208, 217),
            (224, 234),
            (240, 250),
        ];
        for (i, v) in expected {
            assert_eq!(lut[i], v, "tone_lut[{i}]");
        }
        assert_eq!(lut[255], 255);
        for i in 1..256 {
            assert!(lut[i] >= lut[i - 1], "tone_lut not monotonic at {i}");
        }
    }

    #[test]
    fn build_lut_matches_python_values() {
        assert_eq!(build_lut(23, 231, 0, false), None);
        assert_eq!(build_lut(23, 231, -100, false), None);

        let l1 = build_lut(23, 231, 40, true).unwrap();
        for (i, v) in [
            (0usize, 0u8),
            (1, 0),
            (16, 6),
            (64, 61),
            (128, 135),
            (200, 216),
            (254, 255),
            (255, 255),
        ] {
            assert_eq!(l1[i], v, "l1[{i}]");
        }

        let l2 = build_lut(23, 231, 100, false).unwrap();
        for (i, v) in [
            (0usize, 0u8),
            (23, 0),
            (64, 50),
            (128, 129),
            (200, 217),
            (231, 255),
            (255, 255),
        ] {
            assert_eq!(l2[i], v, "l2[{i}]");
        }

        let l3 = build_lut(46, 183, 0, true).unwrap();
        for (i, v) in [(0usize, 0u8), (64, 67), (128, 134), (192, 201), (255, 255)] {
            assert_eq!(l3[i], v, "l3[{i}]");
        }

        let l4 = build_lut(10, 40, 100, false).unwrap();
        for (i, v) in [(0usize, 0u8), (10, 0), (25, 128), (40, 255), (255, 255)] {
            assert_eq!(l4[i], v, "l4[{i}]");
        }

        // expand is clamped to 0..=100.
        assert_eq!(build_lut(23, 231, 250, true), build_lut(23, 231, 100, true));
        assert_eq!(build_lut(23, 231, 150, true), build_lut(23, 231, 100, true));
        assert_eq!(build_lut(23, 231, -5, true), build_lut(23, 231, 0, true));
        // Span < 8 disables expansion -> identity when tone is off.
        let id = build_lut(100, 105, 100, false).unwrap();
        for (v, out) in id.iter().enumerate() {
            assert_eq!(*out, v as u8);
        }
    }

    #[test]
    fn apply_lut_works_for_gray_and_each_rgb_channel() {
        let lut = build_lut(23, 231, 40, true).unwrap();
        let mut rgb = RgbImage::new(1, 1);
        rgb.put_pixel(0, 0, Rgb([16, 64, 200]));
        let out = apply_lut_rgb(&rgb, &lut);
        assert_eq!(*out.get_pixel(0, 0), Rgb([lut[16], lut[64], lut[200]]));
        assert_eq!(*out.get_pixel(0, 0), Rgb([6, 61, 216]));

        let mut g = GrayImage::new(2, 1);
        g.put_pixel(0, 0, Luma([16]));
        g.put_pixel(1, 0, Luma([64]));
        let g2 = apply_lut_gray(&g, &lut);
        assert_eq!(g2.get_pixel(0, 0)[0], 6);
        assert_eq!(g2.get_pixel(1, 0)[0], 61);
    }

    fn solid(w: u32, h: u32, color: [u8; 3]) -> RgbImage {
        RgbImage::from_pixel(w, h, Rgb(color))
    }

    #[test]
    fn cover_render_fills_every_pixel_without_borders() {
        let src = solid(200, 100, [80, 120, 160]);
        let cases = [
            (758u32, 1024u32, 1.0f64),
            (1920, 1080, 1.0),
            (300, 400, 2.0),
            (758, 1024, 5.0),
        ];
        for (ow, oh, zoom) in cases {
            let (tx, ty) = center_offsets(200, 100, ow, oh, zoom);
            let p = RenderParams {
                ow,
                oh,
                zoom,
                tx,
                ty,
                gray: false,
                lut: None,
            };
            let out = render_from_rgb(&src, &p);
            let RenderedImage::Rgb(img) = out else {
                panic!("expected rgb");
            };
            assert_eq!(img.dimensions(), (ow, oh));
            for px in img.pixels() {
                assert_eq!(
                    *px,
                    Rgb([80, 120, 160]),
                    "blank border at {ow}x{oh} zoom {zoom}"
                );
            }
        }
    }

    #[test]
    fn gray_pipeline_uses_lut_and_is_deterministic() {
        let src = decode_rgb8(&fixtures().join("card.png")).unwrap();
        let base = preview_base(&src);
        assert_eq!(base, src, "small image keeps its base pixels");
        let (lo, hi) = level_points_rgb(&base, LEVEL_CLIP);
        assert_eq!((lo, hi), (23, 231));
        let lut = build_lut(lo, hi, 40, true).unwrap();
        let (ow, oh) = (758u32, 1024u32);
        let (tx, ty) = center_offsets(320, 240, ow, oh, 1.0);
        let p = RenderParams {
            ow,
            oh,
            zoom: 1.0,
            tx,
            ty,
            gray: true,
            lut: Some(lut),
        };
        let a = render_from_rgb(&src, &p);
        let b = render_from_rgb(&src, &p);
        assert_eq!(a, b, "render must be deterministic");
        let RenderedImage::Gray(g) = a else {
            panic!("expected gray");
        };
        assert_eq!(g.dimensions(), (ow, oh));
        let min = g.pixels().map(|p| p[0]).min().unwrap();
        let max = g.pixels().map(|p| p[0]).max().unwrap();
        assert!(min < 30, "dynamic range low end {min}");
        assert!(max > 240, "dynamic range high end {max}");
        // Without LUT the gray ramp is narrower (plain Pillow L conversion).
        let plain = RenderParams { lut: None, ..p };
        let RenderedImage::Gray(pg) = render_from_rgb(&src, &plain) else {
            panic!("expected gray");
        };
        let pmin = pg.pixels().map(|p| p[0]).min().unwrap();
        let pmax = pg.pixels().map(|p| p[0]).max().unwrap();
        assert!(
            pmin > min && pmax < max,
            "LUT should stretch {pmin}..{pmax}"
        );
    }

    #[test]
    fn fallback_resizer_agrees_with_fast_path() {
        let src = decode_rgb8(&fixtures().join("card.png")).unwrap();
        let (dw, dh) = (512u32, 384u32);
        let full = CropBox {
            left: 0.0,
            top: 0.0,
            width: 320.0,
            height: 240.0,
        };
        let fast = resize_rgb_fast(&src, dw, dh, Some(full)).unwrap();
        let slow = resize_rgb_fallback(&src, dw, dh, Some(full));
        assert_eq!(fast.dimensions(), (dw, dh));
        assert_eq!(slow.dimensions(), (dw, dh));
        let mut sum = 0.0f64;
        for (a, b) in fast.pixels().zip(slow.pixels()) {
            for c in 0..3 {
                let d = f64::from(a[c]) - f64::from(b[c]);
                sum += d * d;
            }
        }
        let mse = sum / (f64::from(dw) * f64::from(dh) * 3.0);
        let psnr = 10.0 * (255.0 * 255.0 / mse.max(1e-9)).log10();
        assert!(psnr > 40.0, "fast vs fallback PSNR {psnr:.2} dB");
        // Fallback handles fractional crop boxes too.
        let cb = cover_box(320, 240, 400, 500, 1.5, -20.0, -30.0);
        let out = resize_rgb_fallback(&src, 400, 500, Some(cb));
        assert_eq!(out.dimensions(), (400, 500));
        // And a fractional crop via the public entry point.
        let out2 = resize_crop_rgb(&src, 400, 500, cb);
        assert_eq!(out2.dimensions(), (400, 500));
    }

    #[test]
    fn preview_base_downscales_to_2600_and_matches_pillow_golden() {
        let big = decode_rgb8(&fixtures().join("big.jpg")).unwrap();
        assert_eq!(big.dimensions(), (3000, 2100));
        let base = preview_base(&big);
        assert_eq!(base.dimensions(), (2600, 1820));
        let expected = image::open(fixtures().join("big_base.png"))
            .unwrap()
            .to_rgb8();
        assert_eq!(expected.dimensions(), (2600, 1820));
        let mut sum = 0.0f64;
        for (a, b) in base.pixels().zip(expected.pixels()) {
            for c in 0..3 {
                let d = f64::from(a[c]) - f64::from(b[c]);
                sum += d * d;
            }
        }
        let mse = sum / (2600.0 * 1820.0 * 3.0);
        let psnr = 10.0 * (255.0 * 255.0 / mse.max(1e-9)).log10();
        assert!(psnr > 40.0, "preview base PSNR {psnr:.2} dB");
    }

    #[test]
    fn render_path_rejects_bad_files() {
        let p = RenderParams {
            ow: 100,
            oh: 100,
            zoom: 1.0,
            tx: 0.0,
            ty: 0.0,
            gray: true,
            lut: None,
        };
        for name in ["bad.jpg", "truncated.png", "missing.png"] {
            assert!(render_path(&fixtures().join(name), &p).is_err(), "{name}");
        }
        // A valid path renders through the full chain.
        let out = render_path(&fixtures().join("card.png"), &p).unwrap();
        assert_eq!(out.dimensions(), (100, 100));
    }

    #[test]
    fn fast_resizer_accepts_cover_boxes_for_selftest_shapes() {
        for (sw, sh, ow, oh) in [
            (1200u32, 1600u32, 1440u32, 1920u32),
            (1920, 400, 1440, 1920),
            (600, 4000, 1680, 1264),
        ] {
            let src = RgbImage::new(sw, sh);
            let base = cover_box(sw, sh, ow, oh, 1.0, 0.0, 0.0);
            let (tx, ty) = center_offsets(sw, sh, ow, oh, 1.0);
            let cb = cover_box(sw, sh, ow, oh, 1.0, tx, ty);
            assert!(
                resize_rgb_fast(&src, ow, oh, Some(cb)).is_some(),
                "{sw}x{sh} -> {ow}x{oh}"
            );
            let _ = base;
        }
    }
}
