//! 自检（N09）：`esm-gui --selftest [报告文件]`，无窗口跑完整渲染链 +
//! 编码落盘回读 + 机型库自洽 + 内嵌图标资源，返回 0/1 退出码。
//!
//! 对齐旧版 `crop_studio.py::selftest` 的覆盖项（图标、黑白点、目标尺寸、
//! 8 位灰度、四边铺满、LUT 动态范围、PNG 落盘回读、重复渲染幂等、机型库
//! 自洽），并补充 JPG q93 落盘回读（新版灰度 JPG 走单通道 Luma）。

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use esm_core::catalog::{Catalog, PREFERRED_BRAND, PREFERRED_MODEL};
use esm_core::decode::decode_rgb8;
use esm_core::encode::{encode_png, save_rendered, write_atomic, OutputFormat};
use esm_core::render::RenderedImage;
use esm_core::render::{
    build_lut, center_offsets, level_points_rgb, preview_base, render_from_rgb, RenderParams,
};
use image::{GrayImage, Rgb, RgbImage};

/// 图标资源（沿用旧版 `app.ico`，编译期内嵌，隔离目录也能校验）。
pub const ICON_BYTES: &[u8] = include_bytes!("../../../assets/app.ico");

/// 自检结果：`ok` 为退出码依据，`text` 为完整报告。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub ok: bool,
    pub text: String,
}

struct Recorder {
    lines: Vec<String>,
    fails: Vec<String>,
}

impl Recorder {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            fails: Vec::new(),
        }
    }

    fn line(&mut self, text: impl Into<String>) {
        self.lines.push(text.into());
    }

    fn ok(&mut self, cond: bool, msg: impl Into<String>) -> bool {
        let msg = msg.into();
        if cond {
            self.lines.push(format!("PASS  {msg}"));
        } else {
            self.lines.push(format!("FAIL  {msg}"));
            self.fails.push(msg);
        }
        cond
    }
}

struct TempGuard(PathBuf);

impl Drop for TempGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn fresh_temp_dir() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!("esm_selftest_{}_{}", std::process::id(), nanos))
}

fn gradient_rgb(w: u32, h: u32) -> RgbImage {
    // Old selftest used Pillow linear_gradient scaled to 12..243; this vertical
    // ramp spans the same range with the same intent.
    RgbImage::from_fn(w, h, |_x, y| {
        let v = (y * 255) / h.max(1).saturating_sub(1).max(1);
        let g = 12 + (v * 231) / 255;
        Rgb([g as u8, g as u8, g as u8])
    })
}

fn gray_range(g: &GrayImage) -> (u8, u8) {
    let mut lo = 255u8;
    let mut hi = 0u8;
    for p in g.pixels() {
        lo = lo.min(p[0]);
        hi = hi.max(p[0]);
    }
    (lo, hi)
}

fn edge_min(g: &GrayImage) -> u8 {
    let (w, h) = g.dimensions();
    let mut m = 255u8;
    for x in 0..w {
        m = m.min(g.get_pixel(x, 0)[0]);
        m = m.min(g.get_pixel(x, h - 1)[0]);
    }
    for y in 0..h {
        m = m.min(g.get_pixel(0, y)[0]);
        m = m.min(g.get_pixel(w - 1, y)[0]);
    }
    m
}

fn psnr_gray_vs_rgb(gray: &GrayImage, rgb: &RgbImage) -> f64 {
    let mut sum = 0.0f64;
    for (g, p) in gray.pixels().zip(rgb.pixels()) {
        let d = f64::from(g[0]) - f64::from(p[0]);
        sum += d * d;
    }
    let n = (gray.width() as u64 * gray.height() as u64).max(1) as f64;
    let mse = sum / n;
    if mse == 0.0 {
        f64::INFINITY
    } else {
        10.0 * (255.0 * 255.0 / mse).log10()
    }
}

fn render_checks(r: &mut Recorder, dir: &Path) -> Result<(), String> {
    let sources: [(&str, u32, u32); 3] = [
        ("tall_4x3.png", 1200, 1600),
        ("banner_16x5.png", 1920, 400),
        ("long_1x6.png", 600, 4000),
    ];
    let targets: [(u32, u32, &str); 3] = [
        (1440, 1920, "8 寸竖屏"),
        (1264, 1680, "7 寸竖屏"),
        (1680, 1264, "7 寸横屏"),
    ];

    for (file, w, h) in sources {
        let path = dir.join(file);
        let input = RenderedImage::Rgb(gradient_rgb(w, h));
        let bytes = encode_png(&input).map_err(|e| e.to_string())?;
        write_atomic(&path, &bytes).map_err(|e| e.to_string())?;
        let rgb = decode_rgb8(&path).map_err(|e| e.to_string())?;
        let base = preview_base(&rgb);
        let (lo, hi) = level_points_rgb(&base, esm_core::render::LEVEL_CLIP);
        r.ok(
            lo < 40 && hi > 210,
            format!("{file} 黑白点识别 lo={lo} hi={hi}"),
        );
        let (iw, ih) = rgb.dimensions();

        for (ow, oh, tag) in targets {
            let label = format!("{file} → {ow}x{oh} {tag}");
            let (tx, ty) = center_offsets(iw, ih, ow, oh, 1.0);
            let plain = render_from_rgb(
                &rgb,
                &RenderParams {
                    ow,
                    oh,
                    zoom: 1.0,
                    tx,
                    ty,
                    gray: true,
                    lut: None,
                },
            );
            let RenderedImage::Gray(plain_g) = plain else {
                r.ok(false, format!("{label} 输出为 8 位灰度"));
                continue;
            };
            if !r.ok(
                plain_g.dimensions() == (ow, oh),
                format!("{label} 尺寸精确"),
            ) {
                continue;
            }
            r.ok(true, format!("{label} 输出为 8 位灰度"));
            let emin = edge_min(&plain_g);
            r.ok(emin > 0, format!("{label} 四边铺满无黑边（最暗 {emin}）"));

            let lut = build_lut(lo, hi, 100, true);
            let wide = match render_from_rgb(
                &rgb,
                &RenderParams {
                    ow,
                    oh,
                    zoom: 1.0,
                    tx,
                    ty,
                    gray: true,
                    lut,
                },
            ) {
                RenderedImage::Gray(g) => g,
                RenderedImage::Rgb(_) => unreachable!("gray request returned rgb"),
            };
            let (pmin, pmax) = gray_range(&plain_g);
            let (wmin, wmax) = gray_range(&wide);
            r.ok(
                wmax.saturating_sub(wmin) >= pmax.saturating_sub(pmin),
                format!(
                    "{label} 扩展黑白点后动态范围 {}→{}",
                    pmax.saturating_sub(pmin),
                    wmax.saturating_sub(wmin)
                ),
            );

            // PNG save + read back must be pixel-exact.
            let png_out = dir.join("out_check.png");
            let out_img = RenderedImage::Gray(wide.clone());
            let roundtrip = save_rendered(&out_img, OutputFormat::Png, &png_out).is_ok()
                && decode_rgb8(&png_out)
                    .map(|back| {
                        back.dimensions() == (ow, oh)
                            && back
                                .pixels()
                                .zip(wide.pixels())
                                .all(|(p, g)| p[0] == g[0] && p[1] == g[0] && p[2] == g[0])
                    })
                    .unwrap_or(false);
            r.ok(roundtrip, format!("{label} PNG 落盘回读一致"));

            // One JPEG q93 roundtrip check (grayscale single-channel path).
            if file == "tall_4x3.png" && tag == "8 寸竖屏" {
                let jpg_out = dir.join("out_check.jpg");
                let mut psnr = 0.0f64;
                let jpg_ok = save_rendered(&out_img, OutputFormat::Jpeg, &jpg_out).is_ok()
                    && match decode_rgb8(&jpg_out) {
                        Ok(back) if back.dimensions() == (ow, oh) => {
                            psnr = psnr_gray_vs_rgb(&wide, &back);
                            psnr >= 35.0
                        }
                        _ => false,
                    };
                r.ok(
                    jpg_ok,
                    format!("{label} JPG q93 落盘回读 PSNR {psnr:.2} dB ≥ 35"),
                );
            }
        }

        // Same input rendered twice must be pixel-identical (idempotent).
        let lut40 = build_lut(lo, hi, 40, true);
        let (tx, ty) = center_offsets(iw, ih, 1264, 1680, 1.0);
        let make = || {
            render_from_rgb(
                &rgb,
                &RenderParams {
                    ow: 1264,
                    oh: 1680,
                    zoom: 1.0,
                    tx,
                    ty,
                    gray: true,
                    lut: lut40,
                },
            )
        };
        r.ok(make() == make(), format!("{file} 重复渲染幂等"));
    }
    Ok(())
}

/// 跑一遍无窗口自检，返回结果与报告文本。
pub fn run() -> Outcome {
    let mut r = Recorder::new();
    r.line(format!(
        "{} {} · selftest",
        esm_core::APP_NAME,
        esm_core::APP_VERSION
    ));
    r.line(format!(
        "esm-gui ({}) · {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    ));
    let cat = Catalog::builtin();
    let brand_names = cat.brand_names();
    let device_count: usize = brand_names
        .iter()
        .map(|b| cat.devices(b).map_or(0, |d| d.len()))
        .sum();
    let alias_count = esm_core::catalog_data::ALIASES.len();
    r.line(format!(
        "机型库 {} 品牌 / {} 机型 / {} 别名",
        brand_names.len(),
        device_count,
        alias_count
    ));
    r.line("");

    // 1) Icon resource (embedded copy of the legacy app.ico).
    let ico_count = if ICON_BYTES.len() >= 6 {
        u16::from_le_bytes([ICON_BYTES[4], ICON_BYTES[5]])
    } else {
        0
    };
    let ico_ok = ICON_BYTES.len() > 2000
        && ICON_BYTES.len() >= 6
        && ICON_BYTES[..4] == [0, 0, 1, 0]
        && ico_count >= 1;
    r.ok(
        ico_ok,
        format!(
            "图标资源已内嵌（{} 字节，ICO {} 张）",
            ICON_BYTES.len(),
            ico_count
        ),
    );

    // 2) Catalog integrity.
    r.ok(
        brand_names.len() == 10 && device_count == 94 && alias_count == 74,
        format!(
            "机型库数量（10 品牌 / 94 机型 / 74 别名，实际 {}/{}/{}）",
            brand_names.len(),
            device_count,
            alias_count
        ),
    );
    let aliases_ok = esm_core::catalog_data::ALIASES
        .iter()
        .all(|(brand, _old, new)| cat.models(brand).contains(new));
    r.ok(aliases_ok, "旧名别名目标全部存在于机型库");
    let mut dup_or_bad: Vec<String> = Vec::new();
    let mut dup = false;
    for brand in &brand_names {
        let mut seen = BTreeSet::new();
        for d in cat.devices(brand).unwrap_or(&[]) {
            if !seen.insert(d.model) {
                dup = true;
                dup_or_bad.push(format!("{brand} 重复 {}", d.model));
            }
            let bounds = (400..=4000).contains(&d.w)
                && (400..=4000).contains(&d.h)
                && (100..=400).contains(&d.ppi)
                && (3.0..=32.0).contains(&d.inch);
            let diag = ((f64::from(d.w) / f64::from(d.ppi)).powi(2)
                + (f64::from(d.h) / f64::from(d.ppi)).powi(2))
            .sqrt();
            let dev = (diag - d.inch).abs() / d.inch;
            if !bounds || dev > 0.08 {
                dup_or_bad.push(format!("{brand} / {}", d.model));
            }
        }
    }
    r.ok(
        !dup && dup_or_bad.is_empty(),
        if dup_or_bad.is_empty() {
            "机型参数自洽（无重名、尺寸/PPI/英寸/对角偏差 ≤8%）".to_owned()
        } else {
            format!("机型参数自洽（异常：{}）", dup_or_bad.join("；"))
        },
    );
    let (def_brand, def_model) = cat.default_choice();
    r.ok(
        def_brand == PREFERRED_BRAND
            && def_model == "Ocean 3 Plus / Ocean 4 Plus 典藏版"
            && PREFERRED_MODEL == "Ocean 3 Plus",
        format!("默认机型：{def_brand} / {def_model}"),
    );
    r.line("");

    // 3) Render chain (synthetic gradients in an isolated temp dir).
    let dir = fresh_temp_dir();
    let _guard = TempGuard(dir.clone());
    let outcome = fs::create_dir_all(&dir)
        .map_err(|e| e.to_string())
        .and_then(|_| render_checks(&mut r, &dir));
    if let Err(err) = outcome {
        r.ok(false, format!("渲染链自检异常：{err}"));
    }

    r.line("");
    let fails = r.fails.len();
    r.line(format!(
        "结果：{}（{} 项失败）",
        if fails == 0 { "通过" } else { "失败" },
        fails
    ));
    Outcome {
        ok: fails == 0,
        text: r.lines.join("\n"),
    }
}
