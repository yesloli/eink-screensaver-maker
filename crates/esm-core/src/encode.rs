//! 编码与原子写出（N07）。
//!
//! - PNG：`PngEncoder::new_with_quality(..., PngCompression::Best,
//!   PngFilterType::Adaptive)`，8 位灰度 L8 / 彩色 RGB8；无损回读一致。
//! - JPG：`jpeg-encoder` baseline、标准 IJG 质量表、q93；灰度输出 L8（单通道
//!   JPEG），彩色 `SamplingFactor::F_1_1`（4:4:4，对齐旧版 `subsampling=0`）；
//!   optimize Huffman 关闭。
//! - 元数据（EXIF/ICC/XMP/DPI）一律不写入：编码器只接收像素数据。
//! - 命名：`原名_宽x高.ext`（旧版 `os.path.splitext` 语义）；批内重名（不区分
//!   大小写）依次加 `_2`、`_3`…；磁盘已有同名文件照旧覆盖。
//! - 写盘：同目录临时文件 `.name.<pid>.<n>.esm_tmp` → rename 覆盖；失败清
//!   临时文件并返回错误。

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::codecs::png::{
    CompressionType as PngCompression, FilterType as PngFilterType, PngEncoder,
};
use image::{ExtendedColorType, ImageEncoder};
use jpeg_encoder::{ColorType as JpegColorType, Encoder as JpegEncoder, SamplingFactor};

use crate::render::RenderedImage;

/// JPEG 固定质量（旧版 `quality=93`）。
pub const JPEG_QUALITY: u8 = 93;

/// 输出容器格式（对应配置 `fmt`：`png` / `jpg`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    Png,
    Jpeg,
}

impl OutputFormat {
    /// 配置值 → 格式；只认 `jpg`/`jpeg`（不区分大小写），其余按 `png`。
    pub fn from_config(fmt: &str) -> Self {
        let f = fmt.trim();
        if f.eq_ignore_ascii_case("jpg") || f.eq_ignore_ascii_case("jpeg") {
            Self::Jpeg
        } else {
            Self::Png
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
        }
    }
}

/// 内存编码错误（编码器返回的失败原因）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodeError {
    pub message: String,
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "图片编码失败：{}", self.message)
    }
}

impl std::error::Error for EncodeError {}

/// 编码为 PNG 字节流：灰度 L8 / 彩色 RGB8，Best 压缩 + Adaptive 滤波。
pub fn encode_png(img: &RenderedImage) -> Result<Vec<u8>, EncodeError> {
    let mut buf = Vec::new();
    let res = match img {
        RenderedImage::Gray(g) => {
            let (w, h) = g.dimensions();
            PngEncoder::new_with_quality(&mut buf, PngCompression::Best, PngFilterType::Adaptive)
                .write_image(g.as_raw(), w, h, ExtendedColorType::L8)
        }
        RenderedImage::Rgb(r) => {
            let (w, h) = r.dimensions();
            PngEncoder::new_with_quality(&mut buf, PngCompression::Best, PngFilterType::Adaptive)
                .write_image(r.as_raw(), w, h, ExtendedColorType::Rgb8)
        }
    };
    res.map_err(|e| EncodeError {
        message: e.to_string(),
    })?;
    Ok(buf)
}

/// 编码为 JPEG 字节流：baseline、q93、标准 IJG 表、optimize Huffman 关闭；
/// 灰度 L8 单通道，彩色 RGB 4:4:4（`F_1_1`）。
pub fn encode_jpeg(img: &RenderedImage) -> Result<Vec<u8>, EncodeError> {
    let mut buf = Vec::new();
    let mut enc = JpegEncoder::new(&mut buf, JPEG_QUALITY);
    enc.set_optimized_huffman_tables(false);
    let res = match img {
        RenderedImage::Gray(g) => {
            let (w, h) = g.dimensions();
            let (w16, h16) = dimension_u16(w, h)?;
            enc.set_sampling_factor(SamplingFactor::F_1_1);
            enc.encode(g.as_raw(), w16, h16, JpegColorType::Luma)
        }
        RenderedImage::Rgb(r) => {
            let (w, h) = r.dimensions();
            let (w16, h16) = dimension_u16(w, h)?;
            enc.set_sampling_factor(SamplingFactor::F_1_1);
            enc.encode(r.as_raw(), w16, h16, JpegColorType::Rgb)
        }
    };
    res.map_err(|e| EncodeError {
        message: e.to_string(),
    })?;
    Ok(buf)
}

fn dimension_u16(w: u32, h: u32) -> Result<(u16, u16), EncodeError> {
    match (u16::try_from(w), u16::try_from(h)) {
        (Ok(a), Ok(b)) if a > 0 && b > 0 => Ok((a, b)),
        _ => Err(EncodeError {
            message: format!("尺寸超出 JPEG 上限（{w}x{h}）"),
        }),
    }
}

/// 按格式编码为内存字节流。
pub fn encode_rendered(img: &RenderedImage, fmt: OutputFormat) -> Result<Vec<u8>, EncodeError> {
    match fmt {
        OutputFormat::Png => encode_png(img),
        OutputFormat::Jpeg => encode_jpeg(img),
    }
}

/// 保存失败：编码失败或写盘失败（附目标路径，便于批量导出收集明细）。
#[derive(Debug)]
pub enum SaveError {
    Encode { path: PathBuf, source: EncodeError },
    Write { path: PathBuf, source: io::Error },
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Encode { path, source } => {
                write!(f, "图片编码失败（{}）：{}", path.display(), source.message)
            }
            Self::Write { path, source } => {
                write!(f, "图片写入失败（{}）：{source}", path.display())
            }
        }
    }
}

impl std::error::Error for SaveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Encode { source, .. } => Some(source),
            Self::Write { source, .. } => Some(source),
        }
    }
}

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 原子写文件：按需建父目录 → 同目录临时文件 → rename 覆盖目标。
/// 任一步失败都会删除临时文件；目标已有文件在 rename 前保持原样。
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), io::Error> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "image".to_owned());
    let tmp = path.with_file_name(format!(".{name}.{}.{}.esm_tmp", std::process::id(), n));
    if let Err(e) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// 编码并原子落盘：写成功才算保存成功（单张保存与批量导出共用）。
pub fn save_rendered(img: &RenderedImage, fmt: OutputFormat, dst: &Path) -> Result<(), SaveError> {
    let bytes = encode_rendered(img, fmt).map_err(|source| SaveError::Encode {
        path: dst.to_path_buf(),
        source,
    })?;
    write_atomic(dst, &bytes).map_err(|source| SaveError::Write {
        path: dst.to_path_buf(),
        source,
    })
}

/// 原文件名主干：去掉最后一个扩展名，其余点保留（对齐 `os.path.splitext`；
/// `.hidden` 无其它点时保持原名）。
pub fn source_stem(file_name: &str) -> String {
    match Path::new(file_name).file_stem().and_then(|s| s.to_str()) {
        Some(s) if !s.is_empty() => s.to_owned(),
        _ => file_name.to_owned(),
    }
}

/// 输出文件名主干：`原名_宽x高`。
pub fn output_head(file_name: &str, ow: u32, oh: u32) -> String {
    format!("{}_{}x{}", source_stem(file_name), ow, oh)
}

/// 建议的完整文件名：`原名_宽x高.ext`（单张保存对话框的默认名）。
pub fn suggested_output_name(file_name: &str, ow: u32, oh: u32, fmt: OutputFormat) -> String {
    format!("{}.{}", output_head(file_name, ow, oh), fmt.ext())
}

/// 批内重名去重（不区分大小写）：首次 `head.ext`，冲突依次 `head_2.ext`、
/// `head_3.ext`…；只登记本批已用名（磁盘已有同名照旧覆盖，与旧版一致）。
pub fn unique_batch_name(head: &str, fmt: OutputFormat, used: &mut BTreeSet<String>) -> String {
    let ext = fmt.ext();
    let mut name = format!("{head}.{ext}");
    let mut n = 2u32;
    while used.contains(&name.to_lowercase()) {
        name = format!("{head}_{n}.{ext}");
        n += 1;
    }
    used.insert(name.to_lowercase());
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{GrayImage, Luma, Rgb, RgbImage};
    use std::sync::atomic::AtomicU32;

    static DIR_SEQ: AtomicU32 = AtomicU32::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let n = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!(
                "esm_core_n07_{}_{}_{}",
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

    fn names_in(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    fn gray_pattern(w: u32, h: u32) -> GrayImage {
        GrayImage::from_fn(w, h, |x, y| {
            Luma([((x * 255 / (w - 1)) + (y * 7) % 41) as u8])
        })
    }

    fn color_pattern(w: u32, h: u32) -> RgbImage {
        RgbImage::from_fn(w, h, |x, y| {
            Rgb([
                (x * 255 / (w - 1)) as u8,
                (y * 255 / (h - 1)) as u8,
                ((x + y) % 256) as u8,
            ])
        })
    }

    fn psnr_gray(a: &GrayImage, b: &GrayImage) -> f64 {
        assert_eq!(a.dimensions(), b.dimensions());
        let mut s = 0.0f64;
        for (p, q) in a.pixels().zip(b.pixels()) {
            let d = f64::from(p[0]) - f64::from(q[0]);
            s += d * d;
        }
        let mse = s / (a.width() as f64 * a.height() as f64);
        10.0 * (255.0 * 255.0 / mse.max(1e-9)).log10()
    }

    fn psnr_rgb(a: &RgbImage, b: &RgbImage) -> f64 {
        assert_eq!(a.dimensions(), b.dimensions());
        let mut s = 0.0f64;
        for (p, q) in a.pixels().zip(b.pixels()) {
            for c in 0..3 {
                let d = f64::from(p[c]) - f64::from(q[c]);
                s += d * d;
            }
        }
        let mse = s / (a.width() as f64 * a.height() as f64 * 3.0);
        10.0 * (255.0 * 255.0 / mse.max(1e-9)).log10()
    }

    #[test]
    fn png_gray_and_color_roundtrip_exactly() {
        let g = gray_pattern(160, 120);
        let bytes = encode_png(&RenderedImage::Gray(g.clone())).unwrap();
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]));
        // IHDR: bit depth 8, colour type 0 (grayscale), 2 (RGB).
        assert_eq!(bytes[24], 8);
        assert_eq!(bytes[25], 0);
        let back = image::load_from_memory(&bytes).unwrap();
        assert_eq!(back.color(), image::ColorType::L8);
        assert_eq!(back.as_luma8().unwrap(), &g);

        let c = color_pattern(160, 120);
        let bytes = encode_png(&RenderedImage::Rgb(c.clone())).unwrap();
        assert_eq!(bytes[24], 8);
        assert_eq!(bytes[25], 2);
        let back = image::load_from_memory(&bytes).unwrap();
        assert_eq!(back.color(), image::ColorType::Rgb8);
        assert_eq!(back.as_rgb8().unwrap(), &c);
    }

    #[test]
    fn png_has_no_metadata_chunks() {
        let img = RenderedImage::Rgb(color_pattern(40, 30));
        let bytes = encode_png(&img).unwrap();
        for chunk in [b"iCCP".as_slice(), b"eXIf", b"tEXt", b"zTXt", b"iTXt"] {
            assert!(
                !bytes.windows(4).any(|w| w == chunk),
                "unexpected PNG chunk {:?}",
                String::from_utf8_lossy(chunk)
            );
        }
    }

    #[test]
    fn jpeg_gray_is_single_channel_q93() {
        let g = gray_pattern(160, 120);
        let bytes = encode_jpeg(&RenderedImage::Gray(g.clone())).unwrap();
        assert_eq!(&bytes[..2], &[0xFF, 0xD8], "SOI");
        let back = image::load_from_memory(&bytes).unwrap();
        assert_eq!(back.color(), image::ColorType::L8);
        let p = psnr_gray(&g, back.as_luma8().unwrap());
        assert!(p > 36.0, "gray JPEG PSNR {p:.2} dB");
        // SOF0: 1 component (grayscale L8) and 8-bit precision.
        let (ncomp, _) = jpeg_sof0(&bytes).expect("SOF0 present");
        assert_eq!(ncomp, 1);
        assert!(!bytes.windows(4).any(|w| w == b"Exif"));
        assert!(!bytes.windows(11).any(|w| w == b"ICC_PROFILE"));
    }

    #[test]
    fn jpeg_color_is_444_q93() {
        let c = color_pattern(160, 120);
        let bytes = encode_jpeg(&RenderedImage::Rgb(c.clone())).unwrap();
        let back = image::load_from_memory(&bytes).unwrap();
        assert_eq!(back.color(), image::ColorType::Rgb8);
        let p = psnr_rgb(&c, back.as_rgb8().unwrap());
        assert!(p > 34.0, "colour JPEG PSNR {p:.2} dB");
        let (ncomp, sampling) = jpeg_sof0(&bytes).expect("SOF0 present");
        assert_eq!(ncomp, 3);
        assert_eq!(sampling, vec![0x11, 0x11, 0x11], "4:4:4 sampling");
        assert!(!bytes.windows(4).any(|w| w == b"Exif"));
    }

    /// Returns (component count, sampling bytes) from the first SOF0 marker.
    fn jpeg_sof0(data: &[u8]) -> Option<(u8, Vec<u8>)> {
        let mut i = 2usize;
        while i + 1 < data.len() {
            if data[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = data[i + 1];
            i += 2;
            if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                continue;
            }
            if marker == 0xDA || marker == 0xD9 {
                return None;
            }
            let len = usize::from(u16::from_be_bytes([data[i], data[i + 1]]));
            if (0xC0..=0xCF).contains(&marker) && marker != 0xC4 && marker != 0xC8 && marker != 0xCC
            {
                let n = data[i + 7] as usize;
                let mut samp = Vec::new();
                for k in 0..n {
                    samp.push(data[i + 8 + k * 3 + 1]);
                }
                return Some((data[i + 7], samp));
            }
            i += len;
        }
        None
    }

    #[test]
    fn save_rendered_writes_atomically_and_reads_back() {
        let td = TempDir::new("save");
        let g = RenderedImage::Gray(gray_pattern(120, 90));
        let dst = td.path().join("nested").join("photo_120x90.png");
        save_rendered(&g, OutputFormat::Png, &dst).unwrap();
        assert_eq!(names_in(dst.parent().unwrap()), vec!["photo_120x90.png"]);
        // Decode through the app pipeline: gray PNG becomes RGB with equal channels.
        let back = crate::decode::decode_rgb8(&dst).unwrap();
        let RenderedImage::Gray(orig) = &g else {
            unreachable!()
        };
        assert_eq!(back.dimensions(), orig.dimensions());
        for (p, g) in back.pixels().zip(orig.pixels()) {
            assert_eq!([p[0], p[1], p[2]], [g[0], g[0], g[0]]);
        }

        let c = RenderedImage::Rgb(color_pattern(120, 90));
        let dst = td.path().join("photo_120x90.jpg");
        save_rendered(&c, OutputFormat::Jpeg, &dst).unwrap();
        assert_eq!(names_in(td.path()), vec!["nested", "photo_120x90.jpg"]);
        let back = crate::decode::decode_rgb8(&dst).unwrap();
        let RenderedImage::Rgb(orig) = &c else {
            unreachable!()
        };
        let p = psnr_rgb(orig, &back);
        assert!(p > 34.0, "saved JPEG PSNR {p:.2} dB");
    }

    #[test]
    fn existing_disk_file_is_overwritten_not_renamed() {
        let td = TempDir::new("overwrite");
        let dst = td.path().join("cover_100x100.png");
        fs::write(&dst, b"old contents").unwrap();
        let img = RenderedImage::Gray(gray_pattern(100, 100));
        save_rendered(&img, OutputFormat::Png, &dst).unwrap();
        assert_eq!(names_in(td.path()), vec!["cover_100x100.png"]);
        let bytes = fs::read(&dst).unwrap();
        assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']));
        assert_ne!(bytes, b"old contents");
    }

    #[test]
    fn suggested_names_follow_old_splitext_rules() {
        assert_eq!(
            suggested_output_name("photo.jpg", 1440, 1920, OutputFormat::Png),
            "photo_1440x1920.png"
        );
        assert_eq!(
            suggested_output_name("photo.png", 758, 1024, OutputFormat::Jpeg),
            "photo_758x1024.jpg"
        );
        assert_eq!(
            suggested_output_name("a.b.c.png", 1264, 1680, OutputFormat::Png),
            "a.b.c_1264x1680.png"
        );
        assert_eq!(
            suggested_output_name("noext", 100, 200, OutputFormat::Png),
            "noext_100x200.png"
        );
        assert_eq!(
            suggested_output_name(".hidden", 100, 200, OutputFormat::Png),
            ".hidden_100x200.png"
        );
        assert_eq!(source_stem("cover.webp"), "cover");
        assert_eq!(source_stem("cover"), "cover");
    }

    #[test]
    fn batch_names_dedupe_case_insensitively() {
        let mut used = BTreeSet::new();
        let head = "cover_1440x1920";
        assert_eq!(
            unique_batch_name(head, OutputFormat::Png, &mut used),
            "cover_1440x1920.png"
        );
        assert_eq!(
            unique_batch_name(head, OutputFormat::Png, &mut used),
            "cover_1440x1920_2.png"
        );
        assert_eq!(
            unique_batch_name(head, OutputFormat::Png, &mut used),
            "cover_1440x1920_3.png"
        );
        // Case-insensitive collision with the first three names already used.
        assert_eq!(
            unique_batch_name("Cover_1440x1920", OutputFormat::Png, &mut used),
            "Cover_1440x1920_4.png"
        );
        // Different format/extension does not collide.
        assert_eq!(
            unique_batch_name(head, OutputFormat::Jpeg, &mut used),
            "cover_1440x1920.jpg"
        );
        // Same base with a 2 suffix inserted naturally still gets deduped.
        assert_eq!(
            unique_batch_name("cover_1440x1920", OutputFormat::Jpeg, &mut used),
            "cover_1440x1920_2.jpg"
        );
    }

    #[test]
    fn failed_rename_cleans_temp_file() {
        let td = TempDir::new("failrename");
        // Target path is a directory -> rename fails.
        let dst = td.path().join("out.png");
        fs::create_dir(&dst).unwrap();
        let img = RenderedImage::Gray(gray_pattern(64, 64));
        let err = save_rendered(&img, OutputFormat::Png, &dst).unwrap_err();
        assert!(matches!(err, SaveError::Write { .. }));
        assert!(err.to_string().contains("out.png"));
        // Only the directory remains; the .esm_tmp file was cleaned up.
        assert_eq!(names_in(td.path()), vec!["out.png"]);
    }

    #[test]
    fn parent_creation_failure_is_reported() {
        let td = TempDir::new("failparent");
        // A regular file occupies the parent path -> create_dir_all fails.
        let blocker = td.path().join("blocker");
        fs::write(&blocker, b"x").unwrap();
        let dst = blocker.join("sub").join("out.png");
        let err = write_atomic(&dst, b"data").unwrap_err();
        assert!(err.raw_os_error().is_some() || !err.to_string().is_empty());
        assert_eq!(names_in(td.path()), vec!["blocker"]);
        let se = SaveError::Write {
            path: dst.clone(),
            source: err,
        };
        assert!(se.to_string().contains("out.png"));
        let ee = SaveError::Encode {
            path: dst.clone(),
            source: EncodeError {
                message: "boom".to_owned(),
            },
        };
        assert!(ee.to_string().contains("boom"));
        assert!(ee.to_string().contains("图片编码失败"));
    }

    #[test]
    fn format_from_config_is_lenient() {
        assert_eq!(OutputFormat::from_config("jpg"), OutputFormat::Jpeg);
        assert_eq!(OutputFormat::from_config(" JPG "), OutputFormat::Jpeg);
        assert_eq!(OutputFormat::from_config("jpeg"), OutputFormat::Jpeg);
        assert_eq!(OutputFormat::from_config("png"), OutputFormat::Png);
        assert_eq!(OutputFormat::from_config("webp"), OutputFormat::Png);
        assert_eq!(OutputFormat::from_config(""), OutputFormat::Png);
        assert_eq!(OutputFormat::Png.ext(), "png");
        assert_eq!(OutputFormat::Jpeg.ext(), "jpg");
    }
}
