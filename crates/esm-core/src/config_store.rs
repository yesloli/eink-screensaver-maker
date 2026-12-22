//! 配置读写、路径选择与旧版迁移（N04）。
//!
//! 路径规则（对齐旧版 `crop_studio.py::cfg_path`）：
//! - exe 同目录可写（用探测文件实测）→ `<exe 目录>\screen-maker.json`；
//! - 否则 → `%APPDATA%\EinkScreenMaker\settings.json`。
//!
//! 旧版迁移（方案 §2.4）：
//! - 旧 `screen-maker.json` 没有 `brand` 字段，读取时走跨品牌规范名/别名
//!   查找，找不到退回默认机型；
//! - 迁移结果立即用新 schema（含 `brand`）原子写回当前配置路径；
//! - 当前路径没有可用配置时，依次检查旧版两个落点（exe 同目录
//!   `screen-maker.json`、`%APPDATA%\EinkScreenMaker\settings.json`）；
//! - 坏 JSON / 非对象 / 缺失均按默认配置处理，不让启动失败。
//!
//! 写盘一律「同目录临时文件 + rename」：失败清临时文件、保留旧配置。

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

use crate::config::{sanitize_config, Config};

const EXE_CONFIG_NAME: &str = "screen-maker.json";
const APPDATA_DIR: &str = "EinkScreenMaker";
const APPDATA_CONFIG_NAME: &str = "settings.json";

/// 应用私有目录（`%APPDATA%\EinkScreenMaker`）。
pub fn appdata_dir(appdata: &Path) -> PathBuf {
    appdata.join(APPDATA_DIR)
}

/// 给定 exe 目录与 APPDATA，选出配置路径（`writable` 由调用方实测或注入）。
pub fn config_path_for(exe_dir: &Path, appdata: &Path, exe_dir_writable: bool) -> PathBuf {
    if exe_dir_writable {
        exe_dir.join(EXE_CONFIG_NAME)
    } else {
        appdata_dir(appdata).join(APPDATA_CONFIG_NAME)
    }
}

/// 旧版可能落盘的两个位置（也是迁移候选，按优先级排序）。
pub fn legacy_candidates_for(exe_dir: &Path, appdata: &Path) -> Vec<PathBuf> {
    vec![
        exe_dir.join(EXE_CONFIG_NAME),
        appdata_dir(appdata).join(APPDATA_CONFIG_NAME),
    ]
}

/// 当前 exe 所在目录。
pub fn default_exe_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// `%APPDATA%`（为空时退回 `%USERPROFILE%`，再退回当前目录）。
pub fn default_appdata() -> PathBuf {
    std::env::var_os("APPDATA")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from("."))
}

static PROBE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 实测目录是否可写：尝试创建一个探测文件后立即删除（比只读属性更准）。
pub fn dir_is_writable(dir: &Path) -> bool {
    let n = PROBE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let probe = dir.join(format!(".esm_probe_{}_{}", std::process::id(), n));
    match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// 运行期配置路径（实测 exe 目录可写性）。
pub fn config_path() -> PathBuf {
    let exe_dir = default_exe_dir();
    let appdata = default_appdata();
    let writable = dir_is_writable(&exe_dir);
    config_path_for(&exe_dir, &appdata, writable)
}

/// 运行期旧版迁移候选路径。
pub fn legacy_candidates() -> Vec<PathBuf> {
    legacy_candidates_for(&default_exe_dir(), &default_appdata())
}

fn read_object(path: &Path) -> Option<serde_json::Map<String, Value>> {
    let text = fs::read_to_string(path).ok()?;
    match serde_json::from_str::<Value>(&text).ok()? {
        Value::Object(map) => Some(map),
        _ => None,
    }
}

/// 读取并清洗配置（缺失 / 坏 JSON / 非对象 → 默认配置；不写盘）。
pub fn load_config(path: &Path) -> Config {
    match read_object(path) {
        Some(map) => sanitize_config(&Value::Object(map)),
        None => Config::default(),
    }
}

/// 一次加载的结果。
#[derive(Debug, Clone, PartialEq)]
pub struct LoadResult {
    pub config: Config,
    /// 实际读到配置的来源（`None` = 全新默认）。
    pub source: Option<PathBuf>,
    /// 旧版配置被迁移并写回当前路径时的原文件路径。
    pub migrated_from: Option<PathBuf>,
}

/// 启动加载：读当前配置；是旧版结构（缺 `brand`）就清洗并写回新 schema；
/// 当前路径没有可用配置时，从旧版候选位置迁移并写到当前路径。
pub fn load_or_migrate(
    current: &Path,
    legacy_candidates: &[PathBuf],
) -> Result<LoadResult, ConfigError> {
    if let Some(map) = read_object(current) {
        let legacy_shape = !map.contains_key("brand");
        let config = sanitize_config(&Value::Object(map));
        if legacy_shape {
            save_config(current, &config)?;
            return Ok(LoadResult {
                config,
                source: Some(current.to_path_buf()),
                migrated_from: Some(current.to_path_buf()),
            });
        }
        return Ok(LoadResult {
            config,
            source: Some(current.to_path_buf()),
            migrated_from: None,
        });
    }

    for candidate in legacy_candidates {
        if candidate == current {
            continue;
        }
        let Some(map) = read_object(candidate) else {
            continue;
        };
        let config = sanitize_config(&Value::Object(map));
        save_config(current, &config)?;
        return Ok(LoadResult {
            config,
            source: Some(candidate.clone()),
            migrated_from: Some(candidate.clone()),
        });
    }

    Ok(LoadResult {
        config: Config::default(),
        source: None,
        migrated_from: None,
    })
}

/// 配置写入错误（保留旧文件，临时文件已清理）。
#[derive(Debug)]
pub enum ConfigError {
    Io { path: PathBuf, source: io::Error },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Io { path, source } => {
                write!(f, "无法写入配置「{}」：{source}", path.display())
            }
        }
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConfigError::Io { source, .. } => Some(source),
        }
    }
}

static SAVE_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 原子写配置：先建父目录，再写同目录临时文件，最后 rename 覆盖。
/// 任一步失败都删除临时文件并返回错误（旧配置文件保持原样）。
pub fn save_config(path: &Path, config: &Config) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|source| ConfigError::Io {
                path: path.to_path_buf(),
                source,
            })?;
        }
    }
    let n = SAVE_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "settings.json".to_owned());
    let tmp = path.with_file_name(format!(
        ".{}.{}.{}.esm_tmp",
        file_name,
        std::process::id(),
        n
    ));
    let text = config.to_json_string();
    if let Err(source) = fs::write(&tmp, text.as_bytes()) {
        let _ = fs::remove_file(&tmp);
        return Err(ConfigError::Io {
            path: path.to_path_buf(),
            source,
        });
    }
    if let Err(source) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(ConfigError::Io {
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    static DIR_SEQ: AtomicU32 = AtomicU32::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let n = DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!(
                "esm_core_n04_{}_{}_{}",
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

    #[test]
    fn config_path_follows_writability() {
        let td = TempDir::new("paths");
        let exe = td.path().join("app");
        let appdata = td.path().join("appdata");
        fs::create_dir_all(&exe).unwrap();
        assert_eq!(
            config_path_for(&exe, &appdata, true),
            exe.join("screen-maker.json")
        );
        assert_eq!(
            config_path_for(&exe, &appdata, false),
            appdata.join("EinkScreenMaker").join("settings.json")
        );
        let cands = legacy_candidates_for(&exe, &appdata);
        assert_eq!(cands.len(), 2);
        assert_eq!(cands[0], exe.join("screen-maker.json"));
        assert_eq!(
            cands[1],
            appdata.join("EinkScreenMaker").join("settings.json")
        );
        assert!(dir_is_writable(&exe));
        assert!(!dir_is_writable(&td.path().join("missing")));
        // Probe files are cleaned up.
        assert_eq!(names_in(&exe), Vec::<String>::new());
    }

    #[test]
    fn save_then_load_roundtrip_is_atomic_without_leftovers() {
        let td = TempDir::new("roundtrip");
        let path = td.path().join("nested").join("screen-maker.json");
        let cfg = Config {
            brand: "Kobo".to_owned(),
            model: "Libra H2O / Libra 2 / Libra Colour".to_owned(),
            orient: "landscape".to_owned(),
            custom: Some((1072, 1448)),
            gray: false,
            tone: false,
            expand: 88,
            fmt: "jpg".to_owned(),
            out_dir: "D:/exports".to_owned(),
            geometry: "1360x900".to_owned(),
        };

        save_config(&path, &cfg).unwrap();
        assert_eq!(load_config(&path), cfg);
        // Only the final file remains (no temp files).
        let dir = path.parent().unwrap();
        assert_eq!(names_in(dir), vec!["screen-maker.json".to_owned()]);
        // File content is the canonical pretty JSON with trailing newline.
        let text = fs::read_to_string(&path).unwrap();
        assert_eq!(text, cfg.to_json_string());
    }

    #[test]
    fn failed_rename_cleans_temp_and_keeps_old_target() {
        let td = TempDir::new("failwrite");
        // A directory occupies the target path -> rename fails.
        let target_dir = td.path().join("screen-maker.json");
        fs::create_dir_all(&target_dir).unwrap();
        let err = save_config(&target_dir, &Config::default()).unwrap_err();
        assert!(matches!(err, ConfigError::Io { .. }));
        assert!(!err.to_string().is_empty());
        // Temp file was removed; the directory is untouched.
        assert_eq!(names_in(td.path()), vec!["screen-maker.json".to_owned()]);
        assert!(target_dir.is_dir());
    }

    #[test]
    fn legacy_in_place_file_is_migrated_and_rewritten() {
        let td = TempDir::new("migrate_inplace");
        let path = td.path().join("screen-maker.json");
        let legacy = r#"{
 "geometry": "1320x930+100+50",
 "model": "Ocean 5",
 "orient": "landscape",
 "custom": null,
 "gray": false,
 "tone": false,
 "expand": 150,
 "fmt": "jpg",
 "out_dir": "",
 "filter": ""
}"#;
        fs::write(&path, legacy).unwrap();
        let res = load_or_migrate(&path, &[]).unwrap();
        assert_eq!(res.source.as_deref(), Some(path.as_path()));
        assert_eq!(res.migrated_from.as_deref(), Some(path.as_path()));
        assert_eq!(res.config.brand, "掌阅 iReader");
        assert_eq!(
            res.config.model,
            "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo"
        );
        assert_eq!(res.config.orient, "landscape");
        assert_eq!(res.config.expand, 100);
        assert_eq!(res.config.fmt, "jpg");
        assert_eq!(res.config.geometry, "1320x930");

        // Rewritten in the new schema: brand present, legacy filter dropped.
        let written: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written["brand"], "掌阅 iReader");
        assert!(written.get("filter").is_none());

        // Second launch: plain load, no migration.
        let again = load_or_migrate(&path, &[]).unwrap();
        assert_eq!(again.config, res.config);
        assert_eq!(again.migrated_from, None);
        assert_eq!(names_in(td.path()), vec!["screen-maker.json".to_owned()]);
    }

    #[test]
    fn legacy_candidate_is_migrated_into_new_path() {
        let td = TempDir::new("migrate_move");
        let exe = td.path().join("app");
        let appdata = td.path().join("appdata");
        fs::create_dir_all(appdata.join("EinkScreenMaker")).unwrap();
        let old = appdata.join("EinkScreenMaker").join("settings.json");
        fs::write(
            &old,
            r#"{"model": "Light 2", "orient": "portrait", "expand": 25, "fmt": "png"}"#,
        )
        .unwrap();
        // New path is not writable (simulated) -> appdata path; remove old and
        // put it under exe dir instead to prove cross-location migration.
        fs::remove_file(&old).unwrap();
        fs::create_dir_all(&exe).unwrap();
        let old_exe = exe.join("screen-maker.json");
        fs::write(
            &old_exe,
            r#"{"model": "Light 2", "orient": "portrait", "expand": 25, "fmt": "png"}"#,
        )
        .unwrap();

        let new_path = appdata.join("EinkScreenMaker").join("settings.json");
        let cands = legacy_candidates_for(&exe, &appdata);
        let res = load_or_migrate(&new_path, &cands).unwrap();
        assert_eq!(res.source.as_deref(), Some(old_exe.as_path()));
        assert_eq!(res.migrated_from.as_deref(), Some(old_exe.as_path()));
        // Unknown legacy model falls back to the default merged row.
        assert_eq!(res.config.brand, "掌阅 iReader");
        assert_eq!(res.config.model, "Ocean 3 Plus / Ocean 4 Plus 典藏版");
        assert_eq!(res.config.expand, 25);
        assert_eq!(res.config.geometry, "1280x860");
        // New path now exists with the migrated content; old file untouched.
        assert_eq!(load_config(&new_path), res.config);
        assert!(old_exe.is_file());

        // Subsequent launch reads the new path directly.
        let again = load_or_migrate(&new_path, &cands).unwrap();
        assert_eq!(again.source.as_deref(), Some(new_path.as_path()));
        assert_eq!(again.migrated_from, None);
    }

    #[test]
    fn real_desktop_legacy_config_fixture_migrates() {
        let raw: Value = serde_json::from_str(include_str!(
            "../../../fixtures/config/legacy-screen-maker.json"
        ))
        .unwrap();
        let cfg = sanitize_config(&raw);
        assert_eq!(cfg.brand, "掌阅 iReader");
        assert_eq!(cfg.model, "Ocean 3 Plus / Ocean 4 Plus 典藏版");
        assert_eq!(cfg.orient, "portrait");
        assert_eq!(cfg.custom, None);
        assert!(cfg.gray && cfg.tone);
        assert_eq!(cfg.expand, 40);
        assert_eq!(cfg.fmt, "png");
        assert!(cfg.out_dir.contains("headless2-ocuhivxr"));
        assert_eq!(cfg.geometry, "1320x890");
    }

    #[test]
    fn corrupt_or_missing_files_fall_back_to_defaults() {
        let td = TempDir::new("corrupt");
        let path = td.path().join("screen-maker.json");
        // Missing -> defaults.
        let res = load_or_migrate(&path, &[]).unwrap();
        assert_eq!(res.config, Config::default());
        assert_eq!(res.source, None);
        assert_eq!(res.migrated_from, None);
        assert!(!path.exists());

        // Corrupt JSON -> defaults.
        fs::write(&path, "{not json").unwrap();
        let res = load_or_migrate(&path, &[]).unwrap();
        assert_eq!(res.config, Config::default());
        assert_eq!(res.source, None);

        // JSON array (non-object) -> defaults, and load_config too.
        fs::write(&path, "[1, 2, 3]").unwrap();
        assert_eq!(load_config(&path), Config::default());
        assert_eq!(load_or_migrate(&path, &[]).unwrap().source, None);
    }
}
