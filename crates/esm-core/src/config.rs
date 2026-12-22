//! 应用配置模型（N04）。
//!
//! 字段与旧 Python `screen-maker.json` 对齐并补上 `brand`：
//! `brand`、`model`、`orient`、`custom`、`gray`、`tone`、`expand`、`fmt`、
//! `out_dir`、`geometry`。旧版的 `filter` 键忽略不读取、不写出；其它未知键
//! 一律忽略。

use serde::Serialize;
use serde_json::Value;

use crate::catalog::{self, Catalog, CUSTOM_MAX, CUSTOM_MIN};

/// 配置文件里的已知键，顺序即写出顺序。
pub const CONFIG_KEYS: [&str; 10] = [
    "brand", "model", "orient", "custom", "gray", "tone", "expand", "fmt", "out_dir", "geometry",
];

pub const ORIENT_PORTRAIT: &str = "portrait";
pub const ORIENT_LANDSCAPE: &str = "landscape";

pub const FORMAT_PNG: &str = "png";
pub const FORMAT_JPG: &str = "jpg";

/// 默认窗口尺寸（与界面 `WIN_W`/`WIN_H` 一致）。
pub const DEFAULT_GEOMETRY: &str = "1280x860";
/// 最小窗口尺寸（与界面 `MIN_W`/`MIN_H` 一致）。
pub const MIN_WIN_W: u32 = 1040;
pub const MIN_WIN_H: u32 = 720;
/// 窗口尺寸上限，防止损坏配置把窗口撑到不可用。
pub const MAX_WIN_W: u32 = 10000;
pub const MAX_WIN_H: u32 = 10000;

/// 默认扩展黑白点强度（旧版 `cfg.get("expand", 40)`）。
pub const DEFAULT_EXPAND: i64 = 40;

/// 持久化配置（字段顺序与 [`CONFIG_KEYS`] 一致）。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Config {
    pub brand: String,
    pub model: String,
    /// `portrait` 或 `landscape`。
    pub orient: String,
    /// 自定义输出尺寸 `[宽, 高]`；`None` 表示按机型与方向。
    pub custom: Option<(u32, u32)>,
    /// 转 8 位灰度。
    pub gray: bool,
    /// 轻微提对比 / tone LUT。
    pub tone: bool,
    /// 扩展黑白点强度 0–100。
    pub expand: i64,
    /// `png` 或 `jpg`。
    pub fmt: String,
    /// 输出目录；空串 = 同原目录。
    pub out_dir: String,
    /// 窗口尺寸，规范形式 `宽x高`。
    pub geometry: String,
}

impl Default for Config {
    fn default() -> Self {
        let (brand, model) = Catalog::builtin().default_choice();
        Self {
            brand,
            model,
            orient: ORIENT_PORTRAIT.to_owned(),
            custom: None,
            gray: true,
            tone: true,
            expand: DEFAULT_EXPAND,
            fmt: FORMAT_PNG.to_owned(),
            out_dir: String::new(),
            geometry: DEFAULT_GEOMETRY.to_owned(),
        }
    }
}

impl Config {
    /// 规范 JSON 文本（2 空格缩进、保留中文、结尾换行）。
    pub fn to_json_string(&self) -> String {
        let mut text =
            serde_json::to_string_pretty(self).expect("config serialization cannot fail");
        text.push('\n');
        text
    }

    /// 当前配置对应的输出尺寸（像素）：
    /// 自定义尺寸优先；否则按机型 × 方向（横屏交换宽高）。
    pub fn target_size(&self, catalog: &Catalog) -> (u32, u32) {
        if let Some((w, h)) = self.custom {
            return (w, h);
        }
        let device = catalog
            .device(&self.brand, &self.model)
            .or_else(|| catalog.default_device());
        match device {
            Some(d) => {
                if self.orient == ORIENT_LANDSCAPE {
                    (d.h, d.w)
                } else {
                    (d.w, d.h)
                }
            }
            None => (1440, 1920),
        }
    }
}

/// Python `_as_int(v, default)` 风格的安全取整（字符串数字也接受）。
pub fn as_int(value: &Value, default: i64) -> i64 {
    match value {
        Value::Bool(b) => i64::from(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).unwrap_or(i64::MAX)
            } else {
                match n.as_f64() {
                    Some(f) if f.is_finite() => f as i64,
                    _ => default,
                }
            }
        }
        Value::String(s) => match s.trim().parse::<f64>() {
            Ok(f) if f.is_finite() => f as i64,
            _ => default,
        },
        _ => default,
    }
}

/// 解析窗口尺寸文本：`宽x高`，也接受 Tk 的 `宽x高+X+Y` / `宽x高-X-Y`
/// （旧 `geometry` 可能带位置）。只做语法解析，不夹取。
pub fn parse_geometry(text: &str) -> Option<(u32, u32)> {
    let text = text.trim().trim_start_matches('=');
    let size_part = text.split(['+', '-']).next()?.trim();
    let mut parts = size_part.split(['x', 'X']);
    let w = parts.next()?.trim().parse::<u32>().ok()?;
    let h = parts.next()?.trim().parse::<u32>().ok()?;
    if parts.next().is_some() || w == 0 || h == 0 {
        return None;
    }
    Some((w, h))
}

/// 规范化 `geometry`：可解析则夹到 `[MIN, MAX]` 并写成 `宽x高`，否则用默认值。
pub fn normalize_geometry(text: &str) -> String {
    match parse_geometry(text) {
        Some((w, h)) => format!(
            "{}x{}",
            w.clamp(MIN_WIN_W, MAX_WIN_W),
            h.clamp(MIN_WIN_H, MAX_WIN_H)
        ),
        None => DEFAULT_GEOMETRY.to_owned(),
    }
}

/// 解析旧版/新版配置的原始 JSON 值并清洗成合法 [`Config`]。
///
/// 设备迁移规则（对齐方案 §2.4）：
/// - 有合法 `brand`：在该品牌内走 [`Catalog::canonical_model`]；未知/空型号
///   退回该品牌第一个机型（与点对点项目 `normalize_device_cfg` 一致）。
/// - 没有 `brand`（旧 Python `screen-maker.json`）或品牌不在机型库：跨品牌
///   按规范名/别名查找；找不到退回 [`Catalog::default_choice`]。
/// - 其余字段：`orient` 只认 `portrait`/`landscape`；`custom` 需是合法
///   `[宽, 高]`（100–8000）；`expand` 夹取 0–100；`fmt` 只认 `png`/`jpg`；
///   `geometry` 规范化；未知键（含旧版 `filter`）忽略。
pub fn sanitize_config(raw: &Value) -> Config {
    let cat = Catalog::builtin();
    let mut cfg = Config::default();
    let Some(obj) = raw.as_object() else {
        return cfg;
    };

    let raw_brand = obj
        .get("brand")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let raw_model = obj
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let (brand, model) = resolve_device(&cat, raw_brand, raw_model);
    cfg.brand = brand;
    cfg.model = model;

    if let Some(v) = obj.get("orient").and_then(Value::as_str) {
        cfg.orient = if v.trim().eq_ignore_ascii_case(ORIENT_LANDSCAPE) {
            ORIENT_LANDSCAPE.to_owned()
        } else {
            ORIENT_PORTRAIT.to_owned()
        };
    }

    if let Some(v) = obj.get("custom") {
        cfg.custom = match v.as_array() {
            Some(arr) if arr.len() == 2 => {
                let w = as_int(&arr[0], -1);
                let h = as_int(&arr[1], -1);
                catalog::validate_custom_size(w, h)
            }
            _ => None,
        };
    }

    if let Some(v) = obj.get("gray").and_then(Value::as_bool) {
        cfg.gray = v;
    }
    if let Some(v) = obj.get("tone").and_then(Value::as_bool) {
        cfg.tone = v;
    }
    if let Some(v) = obj.get("expand") {
        cfg.expand = as_int(v, DEFAULT_EXPAND).clamp(0, 100);
    }
    if let Some(v) = obj.get("fmt").and_then(Value::as_str) {
        cfg.fmt = if v.trim().eq_ignore_ascii_case(FORMAT_JPG) {
            FORMAT_JPG.to_owned()
        } else {
            FORMAT_PNG.to_owned()
        };
    }
    if let Some(v) = obj.get("out_dir").and_then(Value::as_str) {
        cfg.out_dir = v.to_owned();
    }
    if let Some(v) = obj.get("geometry").and_then(Value::as_str) {
        cfg.geometry = normalize_geometry(v);
    }
    cfg
}

fn resolve_device(cat: &Catalog, raw_brand: &str, raw_model: &str) -> (String, String) {
    if !raw_brand.is_empty() && cat.devices(raw_brand).is_some() {
        let canonical = cat.canonical_model(raw_brand, raw_model);
        if cat.models(raw_brand).iter().any(|m| *m == canonical) {
            return (raw_brand.to_owned(), canonical);
        }
        if let Some(first) = cat.models(raw_brand).first() {
            return (raw_brand.to_owned(), (*first).to_owned());
        }
    }
    if !raw_model.is_empty() {
        if let Some(hit) = cat.resolve_model_across_brands(raw_model) {
            return hit;
        }
    }
    cat.default_choice()
}

/// 自定义尺寸范围常量复导出（供界面提示文案使用）。
pub const CUSTOM_MIN_SIDE: u32 = CUSTOM_MIN;
pub const CUSTOM_MAX_SIDE: u32 = CUSTOM_MAX;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_uses_catalog_default_choice() {
        let cfg = Config::default();
        assert_eq!(cfg.brand, "掌阅 iReader");
        assert_eq!(cfg.model, "Ocean 3 Plus / Ocean 4 Plus 典藏版");
        assert_eq!(cfg.orient, "portrait");
        assert_eq!(cfg.custom, None);
        assert!(cfg.gray && cfg.tone);
        assert_eq!(cfg.expand, 40);
        assert_eq!(cfg.fmt, "png");
        assert_eq!(cfg.out_dir, "");
        assert_eq!(cfg.geometry, "1280x860");
    }

    #[test]
    fn json_key_order_round_trips_through_sanitize() {
        let cfg = Config::default();
        let text = cfg.to_json_string();
        assert!(text.ends_with('\n'));
        let value: Value = serde_json::from_str(&text).unwrap();
        let keys: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, CONFIG_KEYS);
        assert_eq!(sanitize_config(&value), cfg);
        // Chinese is not escaped.
        assert!(text.contains("掌阅 iReader"));
    }

    #[test]
    fn target_size_prefers_custom_then_orientation() {
        let cat = Catalog::builtin();
        let mut cfg = Config::default();
        assert_eq!(cfg.target_size(&cat), (1440, 1920));
        cfg.orient = "landscape".to_owned();
        assert_eq!(cfg.target_size(&cat), (1920, 1440));
        cfg.custom = Some((800, 600));
        assert_eq!(cfg.target_size(&cat), (800, 600));
        // Unknown model falls back to the default device.
        cfg.custom = None;
        cfg.brand = "No Such".to_owned();
        cfg.model = "Nope".to_owned();
        assert_eq!(cfg.target_size(&cat), (1920, 1440));
    }

    #[test]
    fn geometry_parsing_and_normalizing() {
        assert_eq!(parse_geometry("1320x930+100+50"), Some((1320, 930)));
        assert_eq!(parse_geometry("1320x930"), Some((1320, 930)));
        assert_eq!(parse_geometry("=1320x930-5-10"), Some((1320, 930)));
        assert_eq!(parse_geometry(" 1280 X 860 "), Some((1280, 860)));
        assert_eq!(parse_geometry("1320x930x2"), None);
        assert_eq!(parse_geometry("0x930"), None);
        assert_eq!(parse_geometry("bogus"), None);
        assert_eq!(parse_geometry(""), None);

        assert_eq!(normalize_geometry("1320x930+100+50"), "1320x930");
        assert_eq!(normalize_geometry("800x600"), "1040x720");
        assert_eq!(normalize_geometry("99999x99999"), "10000x10000");
        assert_eq!(normalize_geometry("bogus"), "1280x860");
    }

    #[test]
    fn sanitize_new_format_keeps_valid_brand_and_canonicalizes() {
        let raw = serde_json::json!({
            "brand": "文石 BOOX",
            "model": "Poke 2 / 3",
            "orient": "landscape",
            "custom": [800, 1200],
            "gray": false,
            "tone": false,
            "expand": 77,
            "fmt": "jpg",
            "out_dir": "D:/out",
            "geometry": "1400x900+10+20",
        });
        let cfg = sanitize_config(&raw);
        assert_eq!(cfg.brand, "文石 BOOX");
        assert_eq!(
            cfg.model,
            "Poke 2 / Poke 3 / Poke 4 / Poke 5 / Poke 6 / Poke 7"
        );
        assert_eq!(cfg.orient, "landscape");
        assert_eq!(cfg.custom, Some((800, 1200)));
        assert!(!cfg.gray && !cfg.tone);
        assert_eq!(cfg.expand, 77);
        assert_eq!(cfg.fmt, "jpg");
        assert_eq!(cfg.out_dir, "D:/out");
        assert_eq!(cfg.geometry, "1400x900");
    }

    #[test]
    fn sanitize_clamps_and_rejects_bad_values() {
        let raw = serde_json::json!({
            "brand": "Kobo",
            "model": "Bogus",
            "orient": "sideways",
            "custom": [50, 60],
            "gray": "yes",
            "tone": 0,
            "expand": 250,
            "fmt": "webp",
            "out_dir": 123,
            "geometry": "oops",
            "filter": "spline",
            "unknown_key": true,
        });
        let cfg = sanitize_config(&raw);
        // Known brand + unknown model -> first model of that brand.
        assert_eq!(cfg.brand, "Kobo");
        assert_eq!(cfg.model, Catalog::builtin().models("Kobo")[0]);
        assert_eq!(cfg.orient, "portrait");
        assert_eq!(cfg.custom, None);
        // Non-bool type is ignored -> defaults survive.
        assert!(cfg.gray && cfg.tone);
        assert_eq!(cfg.expand, 100);
        assert_eq!(cfg.fmt, "png");
        assert_eq!(cfg.out_dir, "");
        assert_eq!(cfg.geometry, "1280x860");
        // Unknown keys are simply not part of the model.
        let json: Value = serde_json::from_str(&cfg.to_json_string()).unwrap();
        assert!(json.get("filter").is_none());
        assert!(json.get("unknown_key").is_none());
    }

    #[test]
    fn sanitize_legacy_screen_maker_json() {
        let raw = serde_json::json!({
            "geometry": "1320x930+100+50",
            "model": "Ocean 5",
            "orient": "landscape",
            "custom": null,
            "gray": false,
            "tone": false,
            "expand": 150,
            "fmt": "jpg",
            "out_dir": "",
            "filter": "",
        });
        let cfg = sanitize_config(&raw);
        assert_eq!(cfg.brand, "掌阅 iReader");
        assert_eq!(
            cfg.model,
            "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo"
        );
        assert_eq!(cfg.orient, "landscape");
        assert_eq!(cfg.custom, None);
        assert!(!cfg.gray && !cfg.tone);
        assert_eq!(cfg.expand, 100);
        assert_eq!(cfg.fmt, "jpg");
        assert_eq!(cfg.geometry, "1320x930");
    }

    #[test]
    fn legacy_unknown_model_falls_back_to_default_model() {
        // Old iReader names not covered by the merged catalogue (e.g. Light 2).
        let raw = serde_json::json!({"model": "Light 2"});
        let cfg = sanitize_config(&raw);
        assert_eq!(cfg.brand, "掌阅 iReader");
        assert_eq!(cfg.model, "Ocean 3 Plus / Ocean 4 Plus 典藏版");

        // Missing brand but a merged/aliased name: cross-brand lookup works.
        let raw = serde_json::json!({"model": "Ocean 3 Plus"});
        assert_eq!(
            sanitize_config(&raw).model,
            "Ocean 3 Plus / Ocean 4 Plus 典藏版"
        );

        // Unknown brand with a resolvable model still finds the right brand.
        let raw = serde_json::json!({"brand": "Amazon Kindle", "model": "Ocean 5"});
        let cfg = sanitize_config(&raw);
        assert_eq!(cfg.brand, "掌阅 iReader");
        assert_eq!(
            cfg.model,
            "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo"
        );

        // Legacy valid custom size survives; out-of-range is dropped.
        let raw = serde_json::json!({"model": "Ocean 3 Plus", "custom": [800, 1200]});
        assert_eq!(sanitize_config(&raw).custom, Some((800, 1200)));
        let raw = serde_json::json!({"model": "Ocean 3 Plus", "custom": ["800", "1200"]});
        assert_eq!(sanitize_config(&raw).custom, Some((800, 1200)));
    }
}
