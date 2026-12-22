//! 图片解码与前处理（N05）。
//!
//! 流水线（对齐方案 §2.2，旧版 `ImageOps.exif_transpose(im).convert("RGB")`
//! 的 Rust 版本）：
//! 1. `ImageReader::with_guessed_format().decode()`：按魔数嗅探格式并解码；
//!    支持 bmp / gif / jpeg / png / webp / tiff；动图取首帧；
//! 2. EXIF Orientation 自解析（JPEG APP1 / TIFF IFD0 tag 0x0112），按 8 种
//!    方向旋转/翻转；解析失败或非 1–8 一律按 1（不旋转）；
//! 3. 带透明通道的图按白底合成（RGBA → RGB8，整数四舍五入）；旧版
//!    `convert("RGB")` 直接丢 alpha（变黑），新版有意改为白底（方案 §2.2）；
//! 4. 统一输出 RGB8。

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use image::{DynamicImage, ImageReader, RgbImage, RgbaImage};

/// 读 EXIF 时最多读取的文件头字节数（EXIF APP1 总是在 JPEG 开头附近；
/// TIFF 的 IFD0 也通常在前部）。
const EXIF_HEAD_LIMIT: u64 = 1024 * 1024;

/// 可读的图片错误；坏输入只返回错误，不 panic。
#[derive(Debug)]
pub enum ImageError {
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    Decode {
        path: PathBuf,
        source: image::ImageError,
    },
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(f, "文件读取失败（{}）：{source}", path.display())
            }
            Self::Decode { path, source } => {
                write!(f, "图片解码失败（{}）：{source}", path.display())
            }
        }
    }
}

impl std::error::Error for ImageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Decode { source, .. } => Some(source),
        }
    }
}
/// 解码任意受支持格式为 `DynamicImage`（动图取首帧；格式按魔数嗅探）。
pub fn decode_dynamic(path: &Path) -> Result<DynamicImage, ImageError> {
    let reader = ImageReader::open(path)
        .map_err(|source| ImageError::Io {
            path: path.to_path_buf(),
            source,
        })?
        .with_guessed_format()
        .map_err(|source| ImageError::Io {
            path: path.to_path_buf(),
            source,
        })?;
    reader.decode().map_err(|source| ImageError::Decode {
        path: path.to_path_buf(),
        source,
    })
}

/// RGBA → RGB：透明图按白底合成，整数公式
/// `(c * a + 255 * (255 - a) + 127) / 255`（四舍五入；a=255 原值、a=0 纯白）。
pub fn composite_white(rgba: &RgbaImage) -> RgbImage {
    let (w, h) = rgba.dimensions();
    let mut out = RgbImage::new(w, h);
    for (dst, src) in out.pixels_mut().zip(rgba.pixels()) {
        let a = u32::from(src[3]);
        let inv = 255 - a;
        for c in 0..3 {
            let v = (u32::from(src[c]) * a + 255 * inv + 127) / 255;
            dst[c] = v as u8;
        }
    }
    out
}

fn be16(d: &[u8], i: usize) -> u32 {
    (u32::from(d[i]) << 8) | u32::from(d[i + 1])
}

/// 从 JPEG 字节流里找第一个带 `Exif\0\0` 头的 APP1 段，返回其后的 TIFF 数据。
fn jpeg_exif_payload(data: &[u8]) -> Option<&[u8]> {
    let mut i = 2usize;
    while i + 1 < data.len() {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }
        while i < data.len() && data[i] == 0xFF {
            i += 1;
        }
        if i >= data.len() {
            return None;
        }
        let marker = data[i];
        i += 1;
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if marker == 0xD9 || marker == 0xDA || i + 2 > data.len() {
            return None;
        }
        let len = be16(data, i) as usize;
        if len < 2 {
            return None;
        }
        let start = i + 2;
        let end = i + len;
        if end > data.len() {
            return None;
        }
        if marker == 0xE1 && end - start >= 6 && &data[start..start + 6] == b"Exif\0\0" {
            return Some(&data[start + 6..end]);
        }
        i = end;
    }
    None
}

/// 解析 TIFF 头 + IFD0，取 tag 0x0112（Orientation）。
fn parse_tiff_orientation(tiff: &[u8]) -> Option<u8> {
    if tiff.len() < 8 {
        return None;
    }
    let little = match &tiff[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let r16 = |off: usize| -> Option<u32> {
        let s = tiff.get(off..off + 2)?;
        Some(if little {
            u32::from(u16::from_le_bytes([s[0], s[1]]))
        } else {
            u32::from(u16::from_be_bytes([s[0], s[1]]))
        })
    };
    let r32 = |off: usize| -> Option<u32> {
        let s = tiff.get(off..off + 4)?;
        Some(if little {
            u32::from_le_bytes([s[0], s[1], s[2], s[3]])
        } else {
            u32::from_be_bytes([s[0], s[1], s[2], s[3]])
        })
    };
    if r16(2)? != 42 {
        return None;
    }
    let ifd = r32(4)? as usize;
    let count = r16(ifd)? as usize;
    for k in 0..count {
        let e = ifd + 2 + k * 12;
        if e + 12 > tiff.len() {
            break;
        }
        if r16(e)? != 0x0112 {
            continue;
        }
        let typ = r16(e + 2)?;
        let cnt = r32(e + 4)?;
        if cnt == 0 {
            return None;
        }
        let value = match typ {
            3 => r16(e + 8)?,
            4 => r32(e + 8)?,
            _ => return None,
        };
        return if (1..=8).contains(&value) {
            Some(value as u8)
        } else {
            None
        };
    }
    None
}

/// 从文件头字节里读 EXIF 方向（JPEG APP1 或 TIFF）；失败返回 1。
pub fn exif_orientation_from_bytes(bytes: &[u8]) -> u8 {
    if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xD8 {
        return match jpeg_exif_payload(bytes) {
            Some(tiff) => parse_tiff_orientation(tiff).unwrap_or(1),
            None => 1,
        };
    }
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return parse_tiff_orientation(bytes).unwrap_or(1);
    }
    1
}

/// 读文件头（最多 [`EXIF_HEAD_LIMIT`] 字节）拿 EXIF 方向；打不开/无 EXIF → 1。
pub fn read_exif_orientation(path: &Path) -> u8 {
    let Ok(file) = File::open(path) else {
        return 1;
    };
    let mut data = Vec::new();
    if file.take(EXIF_HEAD_LIMIT).read_to_end(&mut data).is_err() {
        return 1;
    }
    exif_orientation_from_bytes(&data)
}

/// 应用 EXIF 方向（1–8）：1 原样；2 水平翻转；3 旋转 180°；4 垂直翻转；
/// 5 转置（主对角）；6 顺时针 90°；7 反转置（副对角）；8 逆时针 90°。
pub fn apply_orientation(rgb: RgbImage, orientation: u8) -> RgbImage {
    use image::imageops::{flip_horizontal, flip_vertical, rotate180, rotate270, rotate90};
    match orientation {
        2 => flip_horizontal(&rgb),
        3 => rotate180(&rgb),
        4 => flip_vertical(&rgb),
        5 => flip_horizontal(&rotate90(&rgb)),
        6 => rotate90(&rgb),
        7 => flip_vertical(&rotate90(&rgb)),
        8 => rotate270(&rgb),
        _ => rgb,
    }
}

/// 完整 N05 前处理：解码 → EXIF 方向 → 透明合成白底 → RGB8。
pub fn decode_rgb8(path: &Path) -> Result<RgbImage, ImageError> {
    let decoded = decode_dynamic(path)?;
    let rgb = if decoded.color().has_alpha() {
        composite_white(&decoded.to_rgba8())
    } else {
        decoded.to_rgb8()
    };
    let orientation = read_exif_orientation(path);
    Ok(apply_orientation(rgb, orientation))
}
#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("fixtures")
            .join("images")
    }

    fn load_rgb(name: &str) -> RgbImage {
        image::open(fixtures().join(name)).unwrap().to_rgb8()
    }

    fn psnr(a: &RgbImage, b: &RgbImage) -> f64 {
        assert_eq!(a.dimensions(), b.dimensions());
        let mut sum = 0.0f64;
        for (p, q) in a.pixels().zip(b.pixels()) {
            for c in 0..3 {
                let d = f64::from(p[c]) - f64::from(q[c]);
                sum += d * d;
            }
        }
        let mse = sum / (a.width() as f64 * a.height() as f64 * 3.0);
        if mse == 0.0 {
            f64::INFINITY
        } else {
            10.0 * (255.0 * 255.0 / mse).log10()
        }
    }

    fn mae(a: &RgbImage, b: &RgbImage) -> f64 {
        assert_eq!(a.dimensions(), b.dimensions());
        let mut sum = 0u64;
        for (p, q) in a.pixels().zip(b.pixels()) {
            for c in 0..3 {
                sum += u64::from(p[c].abs_diff(q[c]));
            }
        }
        sum as f64 / (a.width() as f64 * a.height() as f64 * 3.0)
    }

    fn tiff_with_orientation(little: bool, value: u16, tag: u16) -> Vec<u8> {
        let mut v = Vec::new();
        if little {
            v.extend_from_slice(b"II");
            v.extend_from_slice(&42u16.to_le_bytes());
            v.extend_from_slice(&8u32.to_le_bytes());
            v.extend_from_slice(&1u16.to_le_bytes());
            v.extend_from_slice(&tag.to_le_bytes());
            v.extend_from_slice(&3u16.to_le_bytes());
            v.extend_from_slice(&1u32.to_le_bytes());
            v.extend_from_slice(&value.to_le_bytes());
            v.extend_from_slice(&[0, 0]);
            v.extend_from_slice(&0u32.to_le_bytes());
        } else {
            v.extend_from_slice(b"MM");
            v.extend_from_slice(&42u16.to_be_bytes());
            v.extend_from_slice(&8u32.to_be_bytes());
            v.extend_from_slice(&1u16.to_be_bytes());
            v.extend_from_slice(&tag.to_be_bytes());
            v.extend_from_slice(&3u16.to_be_bytes());
            v.extend_from_slice(&1u32.to_be_bytes());
            v.extend_from_slice(&value.to_be_bytes());
            v.extend_from_slice(&[0, 0]);
            v.extend_from_slice(&0u32.to_be_bytes());
        }
        v
    }

    #[test]
    fn composite_white_rounds_on_white() {
        let mut img = RgbaImage::new(4, 1);
        img.put_pixel(0, 0, Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, Rgba([255, 0, 0, 0]));
        img.put_pixel(2, 0, Rgba([0, 0, 0, 128]));
        img.put_pixel(3, 0, Rgba([200, 100, 50, 64]));
        let out = composite_white(&img);
        assert_eq!(*out.get_pixel(0, 0), image::Rgb([255, 0, 0]));
        assert_eq!(*out.get_pixel(1, 0), image::Rgb([255, 255, 255]));
        // (0*128 + 255*127 + 127) / 255 = 127
        assert_eq!(*out.get_pixel(2, 0), image::Rgb([127, 127, 127]));
        // r: (200*64 + 255*191 + 127)/255 = (12800+48705+127)/255 = 241
        // g: (100*64 + 48705 + 127)/255 = 216 ; b: (50*64+48705+127)/255 = 204
        assert_eq!(*out.get_pixel(3, 0), image::Rgb([241, 216, 204]));
    }

    #[test]
    fn tiff_and_jpeg_exif_orientation_parsing() {
        let le = tiff_with_orientation(true, 6, 0x0112);
        assert_eq!(exif_orientation_from_bytes(&le), 6);
        let be = tiff_with_orientation(false, 8, 0x0112);
        assert_eq!(exif_orientation_from_bytes(&be), 8);
        // TIFF parser reads IFD tag 0x0112 only.
        let no_tag = tiff_with_orientation(true, 6, 0x0111);
        assert_eq!(exif_orientation_from_bytes(&no_tag), 1);
        // Out-of-range value falls back to 1.
        let bad_val = tiff_with_orientation(true, 9, 0x0112);
        assert_eq!(exif_orientation_from_bytes(&bad_val), 1);

        // JPEG: SOI + APP0 (JFIF) + APP1 (Exif) + SOS.
        let mut jpg = vec![0xFF, 0xD8];
        jpg.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10]);
        jpg.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        let payload_len = 6 + le.len();
        let seg_len = (payload_len + 2) as u16;
        jpg.extend_from_slice(&[0xFF, 0xE1]);
        jpg.extend_from_slice(&seg_len.to_be_bytes());
        jpg.extend_from_slice(b"Exif\0\0");
        jpg.extend_from_slice(&le);
        jpg.extend_from_slice(&[0xFF, 0xDA, 0x00, 0x02]);
        assert_eq!(exif_orientation_from_bytes(&jpg), 6);
        // No APP1 -> 1.
        assert_eq!(exif_orientation_from_bytes(&[0xFF, 0xD8, 0xFF, 0xDA]), 1);
        // Junk -> 1.
        assert_eq!(exif_orientation_from_bytes(b"not an image"), 1);
        assert_eq!(exif_orientation_from_bytes(b""), 1);
    }

    #[test]
    fn every_supported_format_decodes_to_rgb8() {
        let reference = decode_rgb8(&fixtures().join("card.png")).unwrap();
        assert_eq!(reference.dimensions(), (320, 240));

        // Lossless containers must decode identically.
        for name in ["card.png", "card.bmp", "card.tif"] {
            let got = decode_rgb8(&fixtures().join(name)).unwrap();
            assert_eq!(got, reference, "{name}");
        }
        // Lossy / palette formats decode to the same picture within tolerance.
        for name in ["card.jpg", "card.webp", "card.gif"] {
            let got = decode_rgb8(&fixtures().join(name)).unwrap();
            assert_eq!(got.dimensions(), (320, 240), "{name}");
            let err = mae(&got, &reference);
            assert!(err < 6.0, "{name}: MAE {err}");
        }
        let photo = decode_rgb8(&fixtures().join("photo.jpg")).unwrap();
        assert_eq!(photo.dimensions(), (600, 400));
    }

    #[test]
    fn animated_gif_uses_first_frame() {
        let got = decode_rgb8(&fixtures().join("card_anim.gif")).unwrap();
        let frame0 = load_rgb("card_anim_frame0.png");
        assert_eq!(got.dimensions(), (320, 240));
        let err = mae(&got, &frame0);
        assert!(err < 2.0, "first frame MAE {err}");
        // Sanity: the second frame is solid green, so the first frame is not green.
        let mean_g = got.pixels().map(|p| u32::from(p[1])).sum::<u32>() / (320 * 240);
        let mean_r = got.pixels().map(|p| u32::from(p[0])).sum::<u32>() / (320 * 240);
        assert!(mean_r > 80 && mean_g > 60, "first frame looks wrong");
    }

    #[test]
    fn alpha_png_is_composited_on_white_exactly() {
        let got = decode_rgb8(&fixtures().join("alpha.png")).unwrap();
        let expected = load_rgb("alpha_flat.png");
        assert_eq!(got, expected);
        // Fully transparent strip becomes white; opaque strip keeps its colour.
        let top = got.get_pixel(100, 5);
        assert_eq!(*top, image::Rgb([255, 255, 255]));
    }

    #[test]
    fn exif_jpeg_orientations_match_pillow() {
        for n in 1..=8u8 {
            let got = decode_rgb8(&fixtures().join(format!("orient{n}.jpg"))).unwrap();
            let expected = load_rgb(&format!("orient{n}_expected.png"));
            assert_eq!(got.dimensions(), expected.dimensions(), "orientation {n}");
            match n {
                5..=8 => assert_eq!(got.dimensions(), (24, 40), "orientation {n}"),
                _ => assert_eq!(got.dimensions(), (40, 24), "orientation {n}"),
            }
            let p = psnr(&got, &expected);
            assert!(p > 30.0, "orientation {n}: PSNR {p:.2} dB");
        }
    }

    #[test]
    fn exif_tiff_orientation_matches_pillow_exactly() {
        let got = decode_rgb8(&fixtures().join("orient6.tif")).unwrap();
        let expected = load_rgb("orient6_tif_expected.png");
        assert_eq!(got.dimensions(), (24, 40));
        assert_eq!(got, expected);
    }

    #[test]
    fn bad_inputs_return_errors_without_panicking() {
        for name in ["bad.jpg", "truncated.png", "does-not-exist.png"] {
            let path = fixtures().join(name);
            let err = decode_rgb8(&path).unwrap_err();
            let text = err.to_string();
            assert!(!text.is_empty(), "{name}");
            assert!(text.contains(name), "{name}: {text}");
            assert!(!text.contains('\u{fffd}'));
        }
        assert_eq!(exif_orientation_from_bytes(b"garbage"), 1);
        assert_eq!(read_exif_orientation(&fixtures().join("missing.jpg")), 1);
        assert_eq!(read_exif_orientation(&fixtures().join("card.png")), 1);
    }
}
