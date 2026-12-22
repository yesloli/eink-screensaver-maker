//! N06 golden baseline: Rust render chain vs old Python (`crop_studio.render_crop`).
//!
//! Fixtures and the manifest come from `tools/gen_fixtures.py` (Pillow LANCZOS +
//! old `level_points` / `build_lut`). Thresholds follow plan section 3.2:
//! grayscale PSNR >= 45 dB, MAE <= 0.5 level, 16-level bucket agreement >= 97%;
//! colour PSNR >= 42 dB.

use std::path::PathBuf;

use esm_core::decode::decode_rgb8;
use esm_core::render::{
    build_lut, level_points_rgb, preview_base, render_from_rgb, RenderParams, RenderedImage,
    LEVEL_CLIP,
};
use image::{GrayImage, RgbImage};
use serde_json::Value;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn psnr_gray(a: &GrayImage, b: &GrayImage) -> (f64, f64, f64) {
    assert_eq!(a.dimensions(), b.dimensions());
    let mut sum_sq = 0.0f64;
    let mut sum_abs = 0.0f64;
    let mut same = 0u64;
    let mut n = 0u64;
    for (p, q) in a.pixels().zip(b.pixels()) {
        let d = f64::from(p[0]) - f64::from(q[0]);
        sum_sq += d * d;
        sum_abs += d.abs();
        let bucket = |v: u8| (u32::from(v) * 15 + 127) / 255;
        if bucket(p[0]) == bucket(q[0]) {
            same += 1;
        }
        n += 1;
    }
    let nf = n as f64;
    let mse = sum_sq / nf;
    let psnr = if mse == 0.0 {
        f64::INFINITY
    } else {
        10.0 * (255.0 * 255.0 / mse).log10()
    };
    (psnr, sum_abs / nf, same as f64 / nf)
}

fn psnr_rgb(a: &RgbImage, b: &RgbImage) -> f64 {
    assert_eq!(a.dimensions(), b.dimensions());
    let mut sum_sq = 0.0f64;
    for (p, q) in a.pixels().zip(b.pixels()) {
        for c in 0..3 {
            let d = f64::from(p[c]) - f64::from(q[c]);
            sum_sq += d * d;
        }
    }
    let mse = sum_sq / (a.width() as f64 * a.height() as f64 * 3.0);
    if mse == 0.0 {
        f64::INFINITY
    } else {
        10.0 * (255.0 * 255.0 / mse).log10()
    }
}

#[test]
fn golden_cases_match_old_python_renderer() {
    let manifest_path = root().join("fixtures/golden/manifest.json");
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    let cases = manifest["golden"].as_array().unwrap();
    assert_eq!(cases.len(), 4);

    for c in cases {
        let name = c["name"].as_str().unwrap();
        let source = root()
            .join("fixtures/images")
            .join(c["source"].as_str().unwrap());
        let golden_path = root()
            .join("fixtures/golden")
            .join(c["out"].as_str().unwrap());
        let ow = c["ow"].as_u64().unwrap() as u32;
        let oh = c["oh"].as_u64().unwrap() as u32;
        let zoom = c["zoom"].as_f64().unwrap();
        let tx = c["tx"].as_f64().unwrap();
        let ty = c["ty"].as_f64().unwrap();
        let expand = c["expand"].as_i64().unwrap();
        let tone = c["tone"].as_bool().unwrap();
        let gray = c["gray"].as_bool().unwrap();

        let src = decode_rgb8(&source).unwrap_or_else(|e| panic!("{name}: {e}"));
        let base = preview_base(&src);
        let (lo, hi) = level_points_rgb(&base, LEVEL_CLIP);
        assert_eq!(lo as i64, c["lo"].as_i64().unwrap(), "{name}: lo");
        assert_eq!(hi as i64, c["hi"].as_i64().unwrap(), "{name}: hi");
        let lut = build_lut(lo, hi, expand, tone);

        let params = RenderParams {
            ow,
            oh,
            zoom,
            tx,
            ty,
            gray,
            lut,
        };
        let out = render_from_rgb(&src, &params);
        assert_eq!(out.dimensions(), (ow, oh), "{name}: dims");

        if gray {
            let RenderedImage::Gray(g) = out else {
                panic!("{name}: expected gray");
            };
            let golden = image::open(&golden_path).unwrap().to_luma8();
            assert_eq!(golden.dimensions(), (ow, oh));
            let (psnr, mae, same16) = psnr_gray(&g, &golden);
            eprintln!(
                "{name}: gray PSNR {psnr:.2} dB MAE {mae:.3} 16-level {same16:.4} lo/hi {lo}/{hi}"
            );
            assert!(
                psnr >= 45.0,
                "{name}: gray PSNR {psnr:.2} dB < 45 (MAE {mae:.3}, 16-level {same16:.4})"
            );
            assert!(mae <= 0.5, "{name}: MAE {mae:.4} > 0.5");
            assert!(
                same16 >= 0.97,
                "{name}: 16-level agreement {same16:.4} < 0.97"
            );
        } else {
            let RenderedImage::Rgb(rgb) = out else {
                panic!("{name}: expected rgb");
            };
            let golden = image::open(&golden_path).unwrap().to_rgb8();
            assert_eq!(golden.dimensions(), (ow, oh));
            let psnr = psnr_rgb(&rgb, &golden);
            eprintln!("{name}: colour PSNR {psnr:.2} dB lo/hi {lo}/{hi}");
            assert!(psnr >= 42.0, "{name}: colour PSNR {psnr:.2} dB < 42");
        }
    }
}
