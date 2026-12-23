//! QA 无窗口批量渲染入口（N10）：`esm-gui --render-cases <spec.json>`。
//!
//! 供 `tools/quality_compare.py` 驱动 Rust v2 与旧 Python v1 做同输入对照。
//! 与导出链共用同一组 `esm_core` 函数（`decode_rgb8` → 底图黑白点 → LUT →
//! `render_from_rgb` → `encode_png` / `encode_jpeg` → 原子写），并固定 2 线程；
//! QA 批次内按源文件缓存解码结果与黑白点（同一像素、不同用例复用，不改变
//! 输出）。另支持 QA 专用无损原始像素 `raw_gray`（`.gray8`）/ `raw_rgb`
//! （`.rgb8`），供 PNG 无损参数的像素对比直读（PNG 为无损容器，跳过编码不
//! 改变像素；编码器自身由 N07 测试与 N09 自检覆盖）。
//!
//! spec 是 JSON 数组，每项一条渲染任务：
//!
//! ```json
//! {"id":"s00_t00_c00_p00","source":"...","out_dir":"...","ow":758,"oh":1024,
//!  "zoom":1.0,"tx":-100.0,"ty":0.0,"expand":40,"tone":true,"gray":true,"fmt":"png"}
//! ```
//!
//! 输出文件名：`<out_dir>/<id>_<ow>x<oh>.<ext>`（`ext` ∈ `png` / `jpg` /
//! `gray8` / `rgb8`）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use esm_core::decode::decode_rgb8;
use esm_core::encode::{encode_jpeg, encode_png, write_atomic};
use esm_core::render::{
    build_lut, level_points_rgb, preview_base, render_from_rgb, RenderParams, RenderedImage,
    LEVEL_CLIP, MAX_BASE_SIDE,
};
use image::RgbImage;
use rayon::prelude::*;
use serde::Deserialize;

/// spec 里的一条渲染任务。
#[derive(Debug, Clone, Deserialize)]
pub struct RenderCase {
    pub id: String,
    pub source: PathBuf,
    pub out_dir: PathBuf,
    pub ow: u32,
    pub oh: u32,
    pub zoom: f64,
    pub tx: f64,
    pub ty: f64,
    pub expand: i64,
    pub tone: bool,
    pub gray: bool,
    pub fmt: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CaseKind {
    Png,
    Jpeg,
    RawGray,
    RawRgb,
}

impl RenderCase {
    fn kind(&self) -> CaseKind {
        match self.fmt.trim().to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => CaseKind::Jpeg,
            "raw_gray" | "gray8" => CaseKind::RawGray,
            "raw_rgb" | "rgb8" => CaseKind::RawRgb,
            _ => CaseKind::Png,
        }
    }

    fn ext(&self) -> &'static str {
        match self.kind() {
            CaseKind::Png => "png",
            CaseKind::Jpeg => "jpg",
            CaseKind::RawGray => "gray8",
            CaseKind::RawRgb => "rgb8",
        }
    }

    /// 该任务预期的输出路径（与导出命名一致）。
    pub fn output_path(&self) -> PathBuf {
        self.out_dir.join(format!(
            "{}_{}x{}.{}",
            self.id,
            self.ow,
            self.oh,
            self.ext()
        ))
    }
}

/// Per-source cached decode result + black/white points on the preview base.
struct Prepared {
    rgb: RgbImage,
    lo: i32,
    hi: i32,
}

fn prepare_source(path: &Path) -> Result<Prepared, String> {
    let rgb = decode_rgb8(path).map_err(|e| e.to_string())?;
    let (w, h) = rgb.dimensions();
    // Same rule as `export::source_lut`: compute levels on the ≤2600 preview base.
    let (lo, hi) = if w.max(h) <= MAX_BASE_SIDE {
        level_points_rgb(&rgb, LEVEL_CLIP)
    } else {
        level_points_rgb(&preview_base(&rgb), LEVEL_CLIP)
    };
    Ok(Prepared { rgb, lo, hi })
}

fn render_case(case: &RenderCase, prepared: &Prepared) -> Result<Vec<u8>, String> {
    let lut = build_lut(prepared.lo, prepared.hi, case.expand, case.tone);
    let params = RenderParams {
        ow: case.ow,
        oh: case.oh,
        zoom: case.zoom,
        tx: case.tx,
        ty: case.ty,
        gray: case.gray,
        lut,
    };
    let img = render_from_rgb(&prepared.rgb, &params);
    let kind = case.kind();
    match (kind, &img) {
        (CaseKind::RawGray, RenderedImage::Gray(g)) => Ok(g.as_raw().clone()),
        (CaseKind::RawRgb, RenderedImage::Rgb(r)) => Ok(r.as_raw().clone()),
        (CaseKind::RawGray, _) => Err("raw_gray 需要 gray=true".to_owned()),
        (CaseKind::RawRgb, _) => Err("raw_rgb 需要 gray=false".to_owned()),
        (CaseKind::Png, _) => encode_png(&img).map_err(|e| e.to_string()),
        (CaseKind::Jpeg, _) => encode_jpeg(&img).map_err(|e| e.to_string()),
    }
}

/// 读取 spec 并渲染；返回退出码（全部成功 0，有失败或读入错误 1）。
pub fn run_render_cases(spec_path: &str) -> ExitCode {
    let text = match std::fs::read_to_string(spec_path) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("读取 spec 失败（{spec_path}）：{err}");
            return ExitCode::from(1);
        }
    };
    let cases: Vec<RenderCase> = match serde_json::from_str(&text) {
        Ok(cases) => cases,
        Err(err) => {
            eprintln!("spec JSON 解析失败（{spec_path}）：{err}");
            return ExitCode::from(1);
        }
    };
    run_cases(&cases)
}

/// 渲染内存中的任务列表（测试与 CLI 共用）。
pub fn run_cases(cases: &[RenderCase]) -> ExitCode {
    // Prepare every unique source once (decode + level points).
    let mut prepared: HashMap<PathBuf, Result<Prepared, String>> = HashMap::new();
    for case in cases {
        if !prepared.contains_key(&case.source) {
            prepared.insert(case.source.clone(), prepare_source(&case.source));
        }
    }

    let work = |case: &RenderCase| -> Result<(), String> {
        let prep = prepared
            .get(&case.source)
            .ok_or_else(|| "internal: source not prepared".to_owned())?;
        let prep = prep.as_ref().map_err(Clone::clone)?;
        let bytes = render_case(case, prep)?;
        write_atomic(&case.output_path(), &bytes).map_err(|e| e.to_string())
    };
    let results: Vec<Result<(), String>> = match rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .thread_name(|i| format!("esm-qa-{i}"))
        .build()
    {
        Ok(pool) => pool.install(|| cases.par_iter().map(work).collect()),
        Err(_) => cases.iter().map(work).collect(),
    };

    let mut ok = 0usize;
    let mut fail = 0usize;
    for (case, res) in cases.iter().zip(results) {
        match res {
            Ok(()) => ok += 1,
            Err(err) => {
                fail += 1;
                eprintln!("FAIL {}: {err}", case.id);
            }
        }
    }

    // Print without panicking when stdout is unavailable.
    use std::io::Write;
    let _ = writeln!(std::io::stdout(), "render-cases: ok={ok} fail={fail}");
    if fail == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}

/// 解析 spec 文件（测试辅助）。
pub fn parse_spec_file(path: &Path) -> Result<Vec<RenderCase>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    serde_json::from_str(&text).map_err(|e| e.to_string())
}
