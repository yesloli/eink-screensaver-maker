//! N10: QA headless renderer (`--render-cases`) smoke test.
//!
//! Drives the real binary on a tiny two-case spec (PNG gray + JPG colour) and
//! checks the documented output naming and failure exit code.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::json;

static SEQ: AtomicU32 = AtomicU32::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("esm_gui_n10_{}_{}_{}", std::process::id(), tag, n));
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

fn fixtures() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("fixtures")
        .join("images")
}

#[test]
fn render_cases_writes_documented_outputs() {
    let td = TempDir::new("ok");
    let spec = td.path().join("spec.json");
    let cases = json!([
        {
            "id": "q001", "source": fixtures().join("card.png"), "out_dir": td.path(),
            "ow": 758, "oh": 1024, "zoom": 1.0, "tx": -303.666667, "ty": 0.0,
            "expand": 40, "tone": true, "gray": true, "fmt": "png"
        },
        {
            "id": "q002", "source": fixtures().join("photo.png"), "out_dir": td.path(),
            "ow": 800, "oh": 600, "zoom": 1.5, "tx": -50.0, "ty": 10.0,
            "expand": 0, "tone": false, "gray": false, "fmt": "jpg"
        },
        {
            "id": "q003", "source": fixtures().join("photo.png"), "out_dir": td.path(),
            "ow": 200, "oh": 150, "zoom": 1.0, "tx": -20.0, "ty": 0.0,
            "expand": 40, "tone": true, "gray": false, "fmt": "raw_rgb"
        }
    ]);
    fs::write(&spec, serde_json::to_string_pretty(&cases).unwrap()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_esm-gui"))
        .arg("--render-cases")
        .arg(&spec)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("render-cases: ok=3 fail=0"), "{stdout}");
    let png = td.path().join("q001_758x1024.png");
    let jpg = td.path().join("q002_800x600.jpg");
    let raw = td.path().join("q003_200x150.rgb8");
    assert!(png.is_file() && jpg.is_file() && raw.is_file());
    let a = esm_core::decode::decode_rgb8(&png).unwrap();
    assert_eq!(a.dimensions(), (758, 1024));
    let b = esm_core::decode::decode_rgb8(&jpg).unwrap();
    assert_eq!(b.dimensions(), (800, 600));
    assert_eq!(fs::read(&raw).unwrap().len(), 200 * 150 * 3);
}

#[test]
fn render_cases_reports_failures_and_bad_spec() {
    let td = TempDir::new("fail");
    let spec = td.path().join("spec.json");
    let cases = json!([{
        "id": "bad", "source": fixtures().join("missing.png"), "out_dir": td.path(),
        "ow": 100, "oh": 100, "zoom": 1.0, "tx": 0.0, "ty": 0.0,
        "expand": 40, "tone": true, "gray": true, "fmt": "png"
    }]);
    fs::write(&spec, serde_json::to_string(&cases).unwrap()).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_esm-gui"))
        .arg("--render-cases")
        .arg(&spec)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("FAIL bad"), "{err}");

    let bad_spec = td.path().join("bad.json");
    fs::write(&bad_spec, "{not json").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_esm-gui"))
        .arg("--render-cases")
        .arg(&bad_spec)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("解析失败"));
}
