//! 机型库目录（N03）：照搬 `MangaResize/readers_db.py` 的合并机型库与查询语义。
//!
//! 数据来自 `catalog_data.rs`，由 `tools/gen_catalog.py` 从
//! `MangaResize/readers_db.py` 生成（10 品牌 / 94 条合并机型 / 74 个旧名别名）。
//! 顺序与别名表逐字取自 Python，保证 Rust 与 Python 迭代顺序一致。
//!
//! 对应 Python 函数：
//! - `readers_db.name_key(name)`（zh-CN `LCMapStringEx` 排序键）
//! - `readers_db.canonical_model(brand, model)`
//! - `readers_db.default_choice(catalog)`
//!
//! 另一个文件 `catalog.json` 是生成基线（`--check` 防漂移）。

use serde::Serialize;

use crate::catalog_data;

pub use crate::catalog_data::{PREFERRED_BRAND, PREFERRED_MODEL};

/// 自定义尺寸合法范围（含端点），对齐旧版 `_apply_custom`：100–8000。
pub const CUSTOM_MIN: u32 = 100;
pub const CUSTOM_MAX: u32 = 8000;

/// Windows `LCMAP_SORTKEY | SORT_DIGITSASNUMBERS | LINGUISTIC_IGNORECASE`
/// （Python `readers_db._SORT_FLAGS`）。
const SORT_FLAGS: u32 = 0x0000_0400 | 0x0000_0008 | 0x0000_0010;

/// 名称排序键：中文按拼音、英文不区分大小写、数字按数值（系统 zh-CN 排序
/// 规则，与资源管理器一致）；非 Windows 退回小写字节键。
pub fn name_key(name: &str) -> Vec<u8> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        #[link(name = "kernel32")]
        extern "system" {
            fn LCMapStringEx(
                lp_locale_name: *const u16,
                dw_map_flags: u32,
                lp_src_str: *const u16,
                cch_src: i32,
                lp_dest_str: *mut c_void,
                cch_dest: i32,
                lp_version_information: *mut c_void,
                lp_reserved: *mut c_void,
                lp_sort_handle: *mut c_void,
            ) -> i32;
        }
        let locale: Vec<u16> = "zh-CN\0".encode_utf16().collect();
        let src: Vec<u16> = name.encode_utf16().collect();
        let cch = src.len() as i32;
        // SAFETY: locale/src live for the call; null dest queries the size first.
        unsafe {
            let need = LCMapStringEx(
                locale.as_ptr(),
                SORT_FLAGS,
                src.as_ptr(),
                cch,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
            if need > 0 {
                let mut buf = vec![0u8; need as usize];
                let got = LCMapStringEx(
                    locale.as_ptr(),
                    SORT_FLAGS,
                    src.as_ptr(),
                    cch,
                    buf.as_mut_ptr().cast::<c_void>(),
                    need,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if got > 0 {
                    return buf;
                }
            }
        }
    }
    name.to_lowercase().into_bytes()
}

/// 一条合并机型（竖屏分辨率 `w` × `h`；`certain=false` 表示参数把握较低）。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Device {
    pub model: &'static str,
    pub w: u32,
    pub h: u32,
    pub inch: f64,
    pub ppi: u32,
    pub certain: bool,
    pub note: &'static str,
}

/// 内置机型库视图（只读、零分配）。
#[derive(Debug, Clone, Copy, Default)]
pub struct Catalog;

impl Catalog {
    pub fn builtin() -> Self {
        Self
    }

    pub fn brand_names(&self) -> Vec<&'static str> {
        catalog_data::BRANDS.iter().map(|(b, _)| *b).collect()
    }

    pub fn devices(&self, brand: &str) -> Option<&'static [Device]> {
        catalog_data::BRANDS
            .iter()
            .find(|(b, _)| *b == brand)
            .map(|(_, devs)| *devs)
    }

    pub fn models(&self, brand: &str) -> Vec<&'static str> {
        match self.devices(brand) {
            Some(devs) => devs.iter().map(|d| d.model).collect(),
            None => Vec::new(),
        }
    }

    /// 品牌按 zh-CN 排序键排好序（数据本身已按 Python 顺序，结果应一致）。
    pub fn sorted_brands(&self) -> Vec<&'static str> {
        let mut names = self.brand_names();
        names.sort_by_key(|b| name_key(b));
        names
    }

    /// 某品牌的机型按 zh-CN 排序键排好序。
    pub fn sorted_models(&self, brand: &str) -> Vec<&'static str> {
        let mut names = self.models(brand);
        names.sort_by_key(|m| name_key(m));
        names
    }

    /// Python `readers_db.canonical_model`：旧配置里的型号名 → 合并后的型号
    /// 行；未合并过的原样返回，空串保持空串。
    pub fn canonical_model(&self, brand: &str, model: &str) -> String {
        if model.is_empty() {
            return String::new();
        }
        for (b, old, new) in catalog_data::ALIASES {
            if *b == brand && *old == model {
                return (*new).to_owned();
            }
        }
        model.to_owned()
    }

    /// 按品牌 + 型号取机型（型号先走 [`Catalog::canonical_model`]）。
    pub fn device(&self, brand: &str, model: &str) -> Option<&'static Device> {
        let canonical = self.canonical_model(brand, model);
        self.devices(brand)?.iter().find(|d| d.model == canonical)
    }

    /// 默认机型（`default_choice` 对应的设备行）。
    pub fn default_device(&self) -> Option<&'static Device> {
        let (brand, model) = self.default_choice();
        self.devices(&brand)?.iter().find(|d| d.model == model)
    }

    /// 跨品牌按规范名/别名查找（旧配置没有 `brand` 字段时使用）：返回
    /// `(品牌, 合并后型号)`；未命中给 `None`。
    pub fn resolve_model_across_brands(&self, model: &str) -> Option<(String, String)> {
        if model.is_empty() {
            return None;
        }
        for brand in self.brand_names() {
            let canonical = self.canonical_model(brand, model);
            if self.models(brand).iter().any(|m| *m == canonical) {
                return Some((brand.to_owned(), canonical));
            }
        }
        None
    }

    /// Python `readers_db.default_choice`：优先掌阅 Ocean 3 Plus（落到合并
    /// 行），缺失时退回第一个品牌/第一个机型。
    pub fn default_choice(&self) -> (String, String) {
        let brand = if self.devices(PREFERRED_BRAND).is_some() {
            PREFERRED_BRAND
        } else {
            catalog_data::BRANDS.first().map(|(b, _)| *b).unwrap_or("")
        };
        let models = self.models(brand);
        let mut model = self.canonical_model(brand, PREFERRED_MODEL);
        if !models.iter().any(|m| *m == model) {
            model = models.first().map(|s| (*s).to_owned()).unwrap_or_default();
        }
        (brand.to_owned(), model)
    }

    /// 规范基线 JSON（与 `tools/oracle/baselines/catalog.json` 逐字节一致）。
    pub fn to_baseline_json(&self) -> String {
        #[derive(Serialize)]
        struct BrandBaseline<'a> {
            name: &'a str,
            devices: &'a [Device],
        }
        #[derive(Serialize)]
        struct AliasBaseline<'a> {
            brand: &'a str,
            old: &'a str,
            new: &'a str,
        }
        #[derive(Serialize)]
        struct PreferredBaseline<'a> {
            brand: &'a str,
            model: &'a str,
        }
        #[derive(Serialize)]
        struct CatalogBaseline<'a> {
            brands: Vec<BrandBaseline<'a>>,
            aliases: Vec<AliasBaseline<'a>>,
            preferred: PreferredBaseline<'a>,
        }

        let baseline = CatalogBaseline {
            brands: catalog_data::BRANDS
                .iter()
                .map(|&(name, devices)| BrandBaseline { name, devices })
                .collect(),
            aliases: catalog_data::ALIASES
                .iter()
                .map(|&(brand, old, new)| AliasBaseline { brand, old, new })
                .collect(),
            preferred: PreferredBaseline {
                brand: PREFERRED_BRAND,
                model: PREFERRED_MODEL,
            },
        };
        let mut text =
            serde_json::to_string_pretty(&baseline).expect("catalog serialization cannot fail");
        text.push('\n');
        text
    }
}

/// 自由函数形式：`readers_db.canonical_model`。
pub fn canonical_model(brand: &str, model: &str) -> String {
    Catalog::builtin().canonical_model(brand, model)
}

/// 自由函数形式：`readers_db.default_choice(catalog)`。
pub fn default_choice(catalog: &Catalog) -> (String, String) {
    catalog.default_choice()
}

/// 校验一对自定义宽高（配置里的 `custom: [w, h]`），不合法给 `None`。
pub fn validate_custom_size(w: i64, h: i64) -> Option<(u32, u32)> {
    let lo = i64::from(CUSTOM_MIN);
    let hi = i64::from(CUSTOM_MAX);
    if (lo..=hi).contains(&w) && (lo..=hi).contains(&h) {
        Some((w as u32, h as u32))
    } else {
        None
    }
}

/// 解析自定义尺寸输入框文本，规则对齐旧版 `_apply_custom`：
/// 去首尾空白、转小写、`×` 和 `*` 当 `x`，按 `x` 切成两段整数，宽高都在
/// 100–8000（含端点）。失败给 `None`。
pub fn parse_custom_size(text: &str) -> Option<(u32, u32)> {
    let norm = text.trim().to_lowercase().replace(['\u{00d7}', '*'], "x");
    let mut parts = norm.split('x');
    let a = parts.next()?.trim().parse::<i64>().ok()?;
    let b = parts.next()?.trim().parse::<i64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    validate_custom_size(a, b)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASELINE: &str = include_str!("../../../tools/oracle/baselines/catalog.json");

    #[test]
    fn baseline_matches_python_export_byte_for_byte() {
        assert_eq!(Catalog::builtin().to_baseline_json(), BASELINE);
    }

    #[test]
    fn counts_match_python_snapshot() {
        let cat = Catalog::builtin();
        let brands = cat.brand_names();
        assert_eq!(brands.len(), 10);
        let mut devices = 0usize;
        let mut uncertain = 0usize;
        for brand in &brands {
            for d in cat.devices(brand).expect("brand listed") {
                devices += 1;
                if !d.certain {
                    uncertain += 1;
                }
            }
        }
        assert_eq!(devices, 94);
        assert_eq!(uncertain, 13);
        assert_eq!(catalog_data::ALIASES.len(), 74);
        assert_eq!(
            brands,
            vec![
                "Kobo",
                "大上 Dasung",
                "大我 BIGME",
                "海信 Hisense",
                "汉王 Hanvon",
                "科大讯飞",
                "墨案 moaan",
                "文石 BOOX",
                "小米 / 多看",
                "掌阅 iReader",
            ]
        );
    }

    #[test]
    fn every_alias_target_exists_in_catalog() {
        let cat = Catalog::builtin();
        for (brand, old, new) in catalog_data::ALIASES {
            let models = cat.models(brand);
            assert!(
                models.contains(new),
                "alias ({brand}, {old}) -> {new} has no target in catalog"
            );
        }
    }

    #[test]
    fn device_fields_are_physically_sane() {
        let cat = Catalog::builtin();
        for brand in cat.brand_names() {
            for d in cat.devices(brand).expect("brand listed") {
                assert!(d.w >= 400 && d.w <= 4000, "{} w={}", d.model, d.w);
                assert!(d.h >= 700 && d.h <= 4000, "{} h={}", d.model, d.h);
                assert!(d.ppi >= 100 && d.ppi <= 400, "{} ppi={}", d.model, d.ppi);
                assert!(
                    d.inch >= 3.0 && d.inch <= 32.0,
                    "{} inch={}",
                    d.model,
                    d.inch
                );
                // Diagonal implied by (w, h, ppi) must roughly match the nominal
                // inch. Worst known rows: 海信 A7 CC 5.9%, 文石 Mira Pro 3.3%.
                let diag = ((f64::from(d.w) / f64::from(d.ppi)).powi(2)
                    + (f64::from(d.h) / f64::from(d.ppi)).powi(2))
                .sqrt();
                let dev = (diag - d.inch).abs() / d.inch;
                assert!(
                    dev <= 0.08,
                    "{} diagonal {diag:.2}in vs nominal {}in ({:.1}%)",
                    d.model,
                    d.inch,
                    dev * 100.0
                );
                // Notes carry colour-screen / year remarks; no separate kind field.
                assert!(d.note.is_empty() || d.note.chars().count() <= 40);
            }
        }
    }

    #[test]
    fn zh_cn_name_key_reproduces_python_order() {
        let cat = Catalog::builtin();
        // Data is generated in Python `name_key` order; Rust's zh-CN
        // LCMapStringEx must reproduce it exactly, including latin/digit mixes.
        assert_eq!(cat.sorted_brands(), cat.brand_names());
        for brand in cat.brand_names() {
            assert_eq!(cat.sorted_models(brand), cat.models(brand), "{brand}");
        }
        // Reversed input sorts back into the same order.
        let mut rev = cat.brand_names();
        rev.reverse();
        rev.sort_by_key(|b| name_key(b));
        assert_eq!(rev, cat.brand_names());
    }

    #[test]
    fn default_choice_prefers_ocean_3_plus_merged_row() {
        let cat = Catalog::builtin();
        assert_eq!(
            default_choice(&cat),
            (
                "掌阅 iReader".to_owned(),
                "Ocean 3 Plus / Ocean 4 Plus 典藏版".to_owned()
            )
        );
    }

    #[test]
    fn canonical_model_cases() {
        let cat = Catalog::builtin();
        // 旧默认单机型并入合并行
        assert_eq!(
            cat.canonical_model("掌阅 iReader", "Ocean 3 Plus"),
            "Ocean 3 Plus / Ocean 4 Plus 典藏版"
        );
        // 旧 Ocean 5 → 合并 Ocean 行
        assert_eq!(
            cat.canonical_model("掌阅 iReader", "Ocean 5"),
            "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo"
        );
        // 旧 Poke 行
        assert_eq!(
            cat.canonical_model("文石 BOOX", "Poke 2 / 3"),
            "Poke 2 / Poke 3 / Poke 4 / Poke 5 / Poke 6 / Poke 7"
        );
        // 未知 / 空串原样返回
        assert_eq!(
            cat.canonical_model("Kobo", "No Such Model"),
            "No Such Model"
        );
        assert_eq!(cat.canonical_model("Kobo", ""), "");
        // 别名按品牌隔离
        assert_eq!(cat.canonical_model("Kobo", "Ocean 5"), "Ocean 5");
        // 自由函数与 Catalog 视图一致
        assert_eq!(
            canonical_model("掌阅 iReader", "Ocean 3 Plus"),
            cat.canonical_model("掌阅 iReader", "Ocean 3 Plus")
        );
    }

    #[test]
    fn custom_size_validation_and_text_parsing() {
        assert_eq!(validate_custom_size(1264, 1680), Some((1264, 1680)));
        assert_eq!(validate_custom_size(100, 8000), Some((100, 8000)));
        assert_eq!(validate_custom_size(99, 1680), None);
        assert_eq!(validate_custom_size(1264, 8001), None);
        assert_eq!(validate_custom_size(-1264, 1680), None);
        assert_eq!(validate_custom_size(0, 0), None);

        assert_eq!(parse_custom_size("1264x1680"), Some((1264, 1680)));
        assert_eq!(parse_custom_size(" 1264 X 1680 "), Some((1264, 1680)));
        assert_eq!(parse_custom_size("1264×1680"), Some((1264, 1680)));
        assert_eq!(parse_custom_size("1264*1680"), Some((1264, 1680)));
        assert_eq!(parse_custom_size("100x100"), Some((100, 100)));
        assert_eq!(parse_custom_size("8000x8000"), Some((8000, 8000)));
        assert_eq!(parse_custom_size("99x1680"), None);
        assert_eq!(parse_custom_size("1264x8001"), None);
        assert_eq!(parse_custom_size("1264x1680x3"), None);
        assert_eq!(parse_custom_size("1264"), None);
        assert_eq!(parse_custom_size("abc"), None);
        assert_eq!(parse_custom_size(""), None);
        assert_eq!(parse_custom_size("1264.5x1680"), None);
        assert_eq!(parse_custom_size("+1264x1680"), Some((1264, 1680)));
    }
}
