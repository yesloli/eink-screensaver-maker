//! N09: headless `--selftest` report and CLI exit codes.
//!
//! The library-level check runs the whole selftest in-process; the CLI checks
//! drive the real binary (`--selftest`, `--version`, `--help`, bad arg).

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

static SEQ: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("esm_gui_n09_{}_{}_{}", std::process::id(), tag, n));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn selftest_library_passes_and_covers_all_sections() {
    let outcome = esm_gui::selftest::run();
    assert!(outcome.ok, "selftest failed:\n{}", outcome.text);
    let text = &outcome.text;
    assert!(
        text.starts_with("墨水屏阅读器屏保制作 2.0.0 · selftest"),
        "{text}"
    );
    assert!(text.contains("PASS  图标资源已内嵌"), "{text}");
    assert!(text.contains("ICO 7 张"), "{text}");
    assert!(
        text.contains("机型库数量（10 品牌 / 94 机型 / 74 别名"),
        "{text}"
    );
    assert!(
        text.contains("默认机型：掌阅 iReader / Ocean 3 Plus / Ocean 4 Plus 典藏版"),
        "{text}"
    );
    assert!(text.contains("PNG 落盘回读一致"), "{text}");
    assert!(text.contains("JPG q93 落盘回读"), "{text}");
    assert!(text.contains("重复渲染幂等"), "{text}");
    assert!(text.ends_with("结果：通过（0 项失败）"), "{text}");
    assert!(!text.contains("FAIL"), "{text}");
    assert!(text.lines().filter(|l| l.starts_with("PASS  ")).count() >= 50);
}

#[test]
fn cli_selftest_writes_report_and_exits_zero() {
    let td = TempDir::new("cli");
    let report = td.path().join("report.txt");
    let out = Command::new(env!("CARGO_BIN_EXE_esm-gui"))
        .arg("--selftest")
        .arg(&report)
        .output()
        .expect("run esm-gui --selftest");
    assert!(out.status.success(), "rc={:?}", out.status.code());
    let file = fs::read_to_string(&report).expect("report written");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(file.starts_with("墨水屏阅读器屏保制作 2.0.0 · selftest"));
    assert!(file.ends_with("结果：通过（0 项失败）\n"), "{file}");
    assert!(!file.contains("FAIL"));
    assert!(stdout.contains("PASS  图标资源已内嵌"), "{stdout}");
    assert!(stdout.trim_end() == file.trim_end());
    // Only the report file exists in the temp dir (selftest cleans its own temp files).
    let names: Vec<String> = fs::read_dir(td.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec!["report.txt".to_owned()]);
}

#[test]
fn cli_version_help_and_unknown_argument() {
    let version = Command::new(env!("CARGO_BIN_EXE_esm-gui"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(version.status.success());
    let v = String::from_utf8_lossy(&version.stdout);
    assert!(v.contains("esm-gui 2.0.0"), "{v}");
    assert!(v.contains("墨水屏阅读器屏保制作"), "{v}");

    let help = Command::new(env!("CARGO_BIN_EXE_esm-gui"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    let h = String::from_utf8_lossy(&help.stdout);
    assert!(h.contains("--selftest [报告文件]"), "{h}");
    assert!(h.contains("--gallery"), "{h}");

    let bad = Command::new(env!("CARGO_BIN_EXE_esm-gui"))
        .arg("--nope")
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
    let err = String::from_utf8_lossy(&bad.stderr);
    assert!(err.contains("未知参数：--nope"), "{err}");
}
