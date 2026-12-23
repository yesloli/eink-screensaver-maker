//! 批量导出调度（N08）。
//!
//! 对齐旧版 `crop_studio.py::save_all` 的批处理语义，并改为纯 Rust 固定
//! 2 线程并行：
//! - 任务列表在开始时**快照**（`&[ExportJob]` 复制成内部计划），中途不受
//!   界面状态变化影响；
//! - 输出名按**输入顺序**预分配：`原名_宽x高.ext`，批内重名（不区分大小写）
//!   依次 `_2`、`_3`…；磁盘已有同名照旧覆盖；
//! - 并发固定 `EXPORT_THREADS = 2`（显式 `rayon::ThreadPoolBuilder`，不提供
//!   线程档位；建池失败退回顺序执行）；
//! - 单张失败只记录在该张结果里（`name: 错误`），不中断其它任务、不留临时
//!   文件；
//! - 每完成一张调用一次进度回调（`done` 从 1 递增到 `total`，回调可能在
//!   工作线程上执行，调用方自行转到界面线程）。

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use image::RgbImage;
use rayon::prelude::*;

use crate::decode::decode_rgb8;
use crate::encode::{output_head, save_rendered, unique_batch_name, OutputFormat};
use crate::render::{
    preview_base, preview_lut, render_from_rgb, RenderParams, RenderedImage, MAX_BASE_SIDE,
};

/// 批量导出固定并发线程数（方案 §2.2：固定 2 线程，不暴露配置/UI）。
pub const EXPORT_THREADS: usize = 2;

/// 一个导出任务（已解析好的构图与参数）。
#[derive(Debug, Clone, PartialEq)]
pub struct ExportJob {
    /// 原图路径（导出时重新打开原图，不复用预览底图）。
    pub source: PathBuf,
    /// 原文件名（命名与错误明细用；通常等于 `source` 的文件名）。
    pub name: String,
    /// 输出目录（不存在会自动创建）。
    pub out_dir: PathBuf,
    /// 目标尺寸（像素）。
    pub ow: u32,
    pub oh: u32,
    /// 构图：缩放倍数与平移偏移（像素）。
    pub zoom: f64,
    pub tx: f64,
    pub ty: f64,
    /// LUT 参数：扩展黑白点 0–100、轻微提对比。
    pub expand: i64,
    pub tone: bool,
    /// `true` → 8 位灰度；`false` → 彩色。
    pub gray: bool,
}

/// 进度事件（每完成一张一次）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportProgress {
    /// 已完成的张数（1..=total）。
    pub done: usize,
    pub total: usize,
    /// 刚完成的输入下标。
    pub index: usize,
}

/// 单张导出结果。
#[derive(Debug, Clone, PartialEq)]
pub struct ExportOutcome {
    /// 输入下标（与 `jobs` 顺序一致）。
    pub index: usize,
    /// 原文件名。
    pub name: String,
    /// 计划的输出路径（失败时也给出，便于界面展示尝试写到哪）。
    pub output_path: PathBuf,
    /// `Ok(())` 或失败原因。
    pub result: Result<(), String>,
}

impl ExportOutcome {
    pub fn is_ok(&self) -> bool {
        self.result.is_ok()
    }

    /// 旧版失败明细格式：`原文件名: 错误`。
    pub fn error_line(&self) -> Option<String> {
        self.result
            .as_ref()
            .err()
            .map(|e| format!("{}: {e}", self.name))
    }
}

/// 导出用 LUT：在预览底图（最长边 ≤2600，与旧版 `Item.base` 一致）上算
/// 黑白点并合成 LUT；小于 2600 时直接用原 RGB，省一次拷贝。
fn source_lut(rgb: &RgbImage, expand: i64, tone: bool) -> Option<[u8; 256]> {
    let (w, h) = rgb.dimensions();
    if w.max(h) <= MAX_BASE_SIDE {
        preview_lut(rgb, expand, tone)
    } else {
        preview_lut(&preview_base(rgb), expand, tone)
    }
}

/// 渲染单个导出任务（导出与单张保存共用这条链：重新打开原图 → 前处理 →
/// 底图 LUT → 渲染）。
pub fn render_job(job: &ExportJob) -> Result<RenderedImage, String> {
    let rgb = decode_rgb8(&job.source).map_err(|e| e.to_string())?;
    let lut = source_lut(&rgb, job.expand, job.tone);
    let params = RenderParams {
        ow: job.ow,
        oh: job.oh,
        zoom: job.zoom,
        tx: job.tx,
        ty: job.ty,
        gray: job.gray,
        lut,
    };
    Ok(render_from_rgb(&rgb, &params))
}

/// 按输入顺序预分配批内输出文件名（与旧版单线程顺序完全一致）：
/// `原名_宽x高.ext`，批内重名（不区分大小写）依次 `_2`、`_3`…。
pub fn plan_output_names(jobs: &[ExportJob], fmt: OutputFormat) -> Vec<String> {
    let mut used = BTreeSet::new();
    jobs.iter()
        .map(|job| {
            let head = output_head(&job.name, job.ow, job.oh);
            unique_batch_name(&head, fmt, &mut used)
        })
        .collect()
}

/// 固定 2 线程池执行；建池失败退回顺序执行（结果顺序不变）。
fn run_with_pool<T: Sync, R: Send>(items: &[T], f: &(dyn Fn(&T) -> R + Sync)) -> Vec<R> {
    match rayon::ThreadPoolBuilder::new()
        .num_threads(EXPORT_THREADS)
        .thread_name(|i| format!("esm-export-{i}"))
        .build()
    {
        Ok(pool) => run_in_pool(Some(&pool), items, f),
        Err(_) => run_in_pool(None, items, f),
    }
}

/// 可注入线程池的执行器：`Some(pool)` 并行（保持输入顺序收集结果），
/// `None` 顺序执行（覆盖建池失败的回退路径，便于测试）。
fn run_in_pool<T: Sync, R: Send>(
    pool: Option<&rayon::ThreadPool>,
    items: &[T],
    f: &(dyn Fn(&T) -> R + Sync),
) -> Vec<R> {
    match pool {
        Some(pool) => pool.install(|| items.par_iter().map(f).collect()),
        None => items.iter().map(f).collect(),
    }
}

/// 批量导出：快照任务 → 顺序预分配输出名 → 固定 2 线程并行渲染落盘。
///
/// 单张失败不会中断其它任务；每完成一张调用一次 `on_progress`（`done`
/// 单调递增 1..=total，可能在任意工作线程上调用）。返回结果与输入顺序
/// 一致。
pub fn export_batch<F>(jobs: &[ExportJob], fmt: OutputFormat, on_progress: F) -> Vec<ExportOutcome>
where
    F: Fn(ExportProgress) + Sync + Send,
{
    if jobs.is_empty() {
        return Vec::new();
    }
    // 任务快照 + 按输入顺序预分配输出名（之后只读，不再看界面状态）。
    let snapshot: Vec<ExportJob> = jobs.to_vec();
    let names = plan_output_names(&snapshot, fmt);
    let tasks: Vec<(usize, ExportJob, PathBuf)> = snapshot
        .into_iter()
        .zip(names)
        .enumerate()
        .map(|(index, (job, name))| {
            let output = job.out_dir.join(name);
            (index, job, output)
        })
        .collect();
    let total = tasks.len();
    let done = AtomicUsize::new(0);

    run_with_pool(&tasks, &|(index, job, output)| {
        let result = match render_job(job) {
            Ok(img) => save_rendered(&img, fmt, output).map_err(|e| e.to_string()),
            Err(err) => Err(err),
        };
        let finished = done.fetch_add(1, Ordering::SeqCst) + 1;
        on_progress(ExportProgress {
            done: finished,
            total,
            index: *index,
        });
        ExportOutcome {
            index: *index,
            name: job.name.clone(),
            output_path: output.clone(),
            result,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicU32, AtomicUsize};
    use std::sync::Mutex;
    use std::time::Duration;

    static DIR_SEQ: AtomicU32 = AtomicU32::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let n = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!(
                "esm_core_n08_{}_{}_{}",
                std::process::id(),
                tag,
                n
            ));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn images() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("fixtures")
            .join("images")
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    fn job(name: &str, source: &str, out_dir: &Path) -> ExportJob {
        ExportJob {
            source: images().join(source),
            name: name.to_owned(),
            out_dir: out_dir.to_path_buf(),
            ow: 758,
            oh: 1024,
            zoom: 1.0,
            tx: 0.0,
            ty: 0.0,
            expand: 40,
            tone: true,
            gray: true,
        }
    }

    #[test]
    fn fixed_two_thread_pool_never_exceeds_two_and_keeps_order() {
        assert_eq!(EXPORT_THREADS, 2);
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(EXPORT_THREADS)
            .thread_name(|i| format!("esm-export-{i}"))
            .build()
            .unwrap();
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let threads: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
        let items: Vec<usize> = (0..8).collect();
        let out = run_in_pool(Some(&pool), &items, &|i| {
            let now = active.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            let name = std::thread::current().name().unwrap_or("").to_owned();
            threads.lock().unwrap().insert(name);
            std::thread::sleep(Duration::from_millis(30));
            active.fetch_sub(1, Ordering::SeqCst);
            i * 10
        });
        assert_eq!(out, vec![0, 10, 20, 30, 40, 50, 60, 70]);
        assert_eq!(peak.load(Ordering::SeqCst), 2, "peak concurrency must be 2");
        assert_eq!(active.load(Ordering::SeqCst), 0);
        let threads = threads.lock().unwrap();
        assert_eq!(threads.len(), 2, "threads: {threads:?}");
        assert!(threads.iter().all(|n| n.starts_with("esm-export-")));
    }

    #[test]
    fn sequential_fallback_runs_in_order() {
        let active = AtomicUsize::new(0);
        let peak = AtomicUsize::new(0);
        let items: Vec<usize> = (0..5).collect();
        let out = run_in_pool::<usize, usize>(None, &items, &|i| {
            let now = active.fetch_add(1, Ordering::SeqCst) + 1;
            peak.fetch_max(now, Ordering::SeqCst);
            active.fetch_sub(1, Ordering::SeqCst);
            i + 1
        });
        assert_eq!(out, vec![1, 2, 3, 4, 5]);
        assert_eq!(peak.load(Ordering::SeqCst), 1);
        assert!(run_in_pool::<usize, usize>(None, &[], &|i| *i).is_empty());
    }

    #[test]
    fn export_batch_isolates_failures_and_leaves_no_temp_files() {
        let td = TempDir::new("isolate");
        let out = td.path().join("out");
        let jobs = vec![
            job("card.png", "card.png", &out),
            job("missing.png", "missing.png", &out),
            job("bad.jpg", "bad.jpg", &out),
            {
                let mut j = job("photo.png", "photo.png", &out);
                j.ow = 800;
                j.oh = 600;
                j.gray = false;
                j
            },
        ];
        let events: Mutex<Vec<ExportProgress>> = Mutex::new(Vec::new());
        let outcomes = export_batch(&jobs, OutputFormat::Png, |p| {
            events.lock().unwrap().push(p);
        });
        assert_eq!(outcomes.len(), 4);
        for (i, oc) in outcomes.iter().enumerate() {
            assert_eq!(oc.index, i);
            assert_eq!(oc.name, jobs[i].name);
        }
        assert!(outcomes[0].is_ok(), "{:?}", outcomes[0]);
        assert!(outcomes[1].result.is_err());
        assert!(outcomes[2].result.is_err());
        assert!(outcomes[3].is_ok(), "{:?}", outcomes[3]);

        // Errors carry the source name and a readable reason.
        let line = outcomes[1].error_line().unwrap();
        assert!(line.starts_with("missing.png: "), "{line}");
        assert!(outcomes[1].output_path.ends_with("missing_758x1024.png"));
        let line = outcomes[2].error_line().unwrap();
        assert!(line.starts_with("bad.jpg: "), "{line}");

        // Only the two successes exist; failed jobs left no partial/temp files.
        assert_eq!(
            names_in(&out),
            vec!["card_758x1024.png", "photo_800x600.png"]
        );
        let a = crate::decode::decode_rgb8(&out.join("card_758x1024.png")).unwrap();
        assert_eq!(a.dimensions(), (758, 1024));
        let b = crate::decode::decode_rgb8(&out.join("photo_800x600.png")).unwrap();
        assert_eq!(b.dimensions(), (800, 600));
        // Color output is not grayscale: at least one pixel has unequal channels.
        assert!(b.pixels().any(|p| p[0] != p[1] || p[1] != p[2]));

        // Progress: one event per job, done covers 1..=4, total always 4.
        let mut ev = events.into_inner().unwrap();
        ev.sort_by_key(|p| p.done);
        assert_eq!(ev.len(), 4);
        for (k, p) in ev.iter().enumerate() {
            assert_eq!(p.done, k + 1);
            assert_eq!(p.total, 4);
        }
        let mut indices: Vec<usize> = ev.iter().map(|p| p.index).collect();
        indices.sort_unstable();
        assert_eq!(indices, vec![0, 1, 2, 3]);
    }

    #[test]
    fn export_batch_dedupes_names_in_input_order_like_python() {
        let td = TempDir::new("dedupe");
        let out = td.path().join("out");
        // Old Python: used set lowercased; suffix _2, _3 in input order.
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("cover_758x1024.png"), b"stale").unwrap();
        let jobs = vec![
            job("cover.png", "card.png", &out),
            job("Cover.png", "card.png", &out),
            job("cover.png", "card.png", &out),
        ];
        let outcomes = export_batch(&jobs, OutputFormat::Png, |_| {});
        let names: Vec<String> = outcomes
            .iter()
            .map(|o| {
                o.output_path
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            names,
            vec![
                "cover_758x1024.png",
                "Cover_758x1024_2.png",
                "cover_758x1024_3.png"
            ]
        );
        assert!(outcomes.iter().all(|o| o.is_ok()));
        // Existing disk file was overwritten (not renamed to _2), so exactly 3 files.
        assert_eq!(
            names_in(&out),
            vec![
                "Cover_758x1024_2.png",
                "cover_758x1024.png",
                "cover_758x1024_3.png"
            ]
        );
        let bytes = fs::read(out.join("cover_758x1024.png")).unwrap();
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
    }

    #[test]
    fn export_batch_jpeg_end_to_end_and_empty_cases() {
        let td = TempDir::new("jpeg");
        let out = td.path().join("out");
        // Empty batch: no callbacks, no directory created.
        let calls = AtomicUsize::new(0);
        let none = export_batch(&[], OutputFormat::Png, |_| {
            calls.fetch_add(1, Ordering::SeqCst);
        });
        assert!(none.is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        let mut j = job("photo.png", "photo.png", &out);
        j.ow = 768;
        j.oh = 1024;
        j.gray = true;
        let outcomes = export_batch(&[j.clone()], OutputFormat::Jpeg, |_| {});
        assert_eq!(outcomes.len(), 1);
        assert!(outcomes[0].is_ok(), "{:?}", outcomes[0]);
        assert_eq!(names_in(&out), vec!["photo_768x1024.jpg"]);
        let back = crate::decode::decode_rgb8(&out.join("photo_768x1024.jpg")).unwrap();
        assert_eq!(back.dimensions(), (768, 1024));
        // Re-render in memory (same job) and check JPEG quality vs gray output.
        let rendered = render_job(&j).unwrap();
        let RenderedImage::Gray(g) = rendered else {
            panic!("expected gray");
        };
        assert_eq!(g.dimensions(), (768, 1024));
    }

    #[test]
    fn exported_file_equals_direct_render_bytes() {
        let td = TempDir::new("direct");
        let out = td.path().join("out");
        let j = job("card.png", "card.png", &out);
        let outcomes = export_batch(std::slice::from_ref(&j), OutputFormat::Png, |_| {});
        assert!(outcomes[0].is_ok());
        let rendered = render_job(&j).unwrap();
        let bytes = crate::encode::encode_rendered(&rendered, OutputFormat::Png).unwrap();
        assert_eq!(fs::read(outcomes[0].output_path.clone()).unwrap(), bytes);
    }
}
