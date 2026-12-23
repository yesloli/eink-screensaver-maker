#!/usr/bin/env python3
"""N18 打包脚本：构建单文件 GUI EXE → dist/ ASCII 命名 + SHA256 + 隔离验收报告。

产物：
    dist/eink-screensaver-maker-<version>-win64.exe   单文件（静态 CRT，图标+版本资源）
    dist/SHA256SUMS.txt
    dist/package-manifest.json
    reports/package-node18.md / .json

用法：
    ...python tools/package_release.py            # 构建 release 并验收
    ...python tools/package_release.py --skip-build
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DIST = ROOT / "dist"
REPORTS = ROOT / "reports"
BUILD_JOBS = "2"

def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()

def read_version() -> str:
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    m = re.search(r'\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"', text, re.M)
    if not m:
        raise SystemExit("cannot read [workspace.package] version from Cargo.toml")
    return m.group(1)

def build_env() -> dict[str, str]:
    env = dict(os.environ)
    cargo_bin = str(Path.home() / ".cargo" / "bin")
    env["PATH"] = cargo_bin + os.pathsep + env.get("PATH", "")
    env["CARGO_BUILD_JOBS"] = BUILD_JOBS
    env["RUST_TEST_THREADS"] = BUILD_JOBS
    env["RAYON_NUM_THREADS"] = BUILD_JOBS
    env["RUSTFLAGS"] = (
        "-C target-feature=+crt-static"
        f" --remap-path-prefix={ROOT}=repo"
        f" --remap-path-prefix={Path.home()}=user"
    )
    return env

def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--skip-build", action="store_true")
    args = ap.parse_args()

    sys.path.insert(0, str(ROOT / "tools"))
    import verify_package  # type: ignore

    version = read_version()
    env = build_env()
    cargo = shutil.which("cargo", path=env["PATH"])
    if not cargo:
        raise SystemExit("cargo not found")
    t0 = time.time()
    build_cmd = [cargo, "build", "--release", "-p", "esm-gui", "--bin", "esm-gui", "-j", BUILD_JOBS]
    if not args.skip_build:
        print("building:", " ".join(build_cmd))
        r = subprocess.run(build_cmd, cwd=str(ROOT), env=env)
        if r.returncode != 0:
            raise SystemExit(f"cargo build failed rc={r.returncode}")
    build_s = round(time.time() - t0, 1)
    built = ROOT / "target" / "release" / "esm-gui.exe"
    if not built.is_file():
        raise SystemExit(f"built EXE missing: {built}")

    rustc_v = subprocess.run([shutil.which("rustc", path=env["PATH"]) or "rustc", "--version"],
                             capture_output=True, text=True).stdout.strip()

    DIST.mkdir(parents=True, exist_ok=True)
    REPORTS.mkdir(parents=True, exist_ok=True)
    name = f"eink-screensaver-maker-{version}-win64.exe"
    dest = DIST / name
    shutil.copyfile(built, dest)
    sha = sha256_file(dest)
    size = dest.stat().st_size
    (DIST / "SHA256SUMS.txt").write_text(f"{sha}  {name}\n", encoding="utf-8", newline="\n")

    print("verifying bundled EXE in an isolated empty directory ...")
    verify = verify_package.verify_exe(dest, version=version)

    manifest = {
        "node": "N18",
        "version": version,
        "artifact": name,
        "artifact_path": str(dest),
        "size_bytes": size,
        "sha256": sha,
        "built_at": time.strftime("%Y-%m-%d %H:%M:%S"),
        "build_seconds": build_s,
        "rustc": rustc_v,
        "cargo_command": " ".join(build_cmd[1:]),
        "rustflags": env["RUSTFLAGS"],
        "verify": verify,
    }
    (DIST / "package-manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n"
    )
    (REPORTS / "package-node18.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n"
    )

    lines = [
        "# N18 打包与隔离验收报告",
        "",
        f"- 生成时间：{manifest['built_at']}（构建 {build_s} s，rustc `{rustc_v}`）",
        f"- 产物：`dist/{name}`（**{size:,} B**）",
        f"- SHA256：`{sha}`",
        f"- 构建命令：`cargo {manifest['cargo_command']}`；`RUSTFLAGS=\"{env['RUSTFLAGS']}\"`",
        "- 构建环境：`CARGO_BUILD_JOBS=2`、`-j 2`",
        "",
        "## 隔离验收（空目录只放这一个 EXE）",
        "",
        "| 检查项 | 结果 | 详情 |",
        "|---|---|---|",
    ]
    for c in verify["checks"]:
        d = c["detail"].replace("|", "\\|")
        lines.append(f"| {c['name']} | {'PASS' if c['ok'] else 'FAIL'} | {d} |")
    lines.append("")
    lines.append(f"- 导入表（{len(verify['imports'])} 个 DLL）：" + "、".join(verify["imports"]))
    lines.append("- 版本资源：" + "；".join(f"{k}={v}" for k, v in verify["version_info"].items()))
    lines.append(f"- 验收结论：**{'通过' if verify['ok'] else '未通过'}**（{sum(1 for c in verify['checks'] if c['ok'])}/{len(verify['checks'])}）")
    lines.append("")
    (REPORTS / "package-node18.md").write_text("\n".join(lines), encoding="utf-8", newline="\n")
    print(f"artifact: {dest} ({size} bytes) sha256={sha}")
    print(f"verify: {'OK' if verify['ok'] else 'FAILED'}")
    print(f"wrote {REPORTS / 'package-node18.md'}")
    return 0 if verify["ok"] else 1

if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    raise SystemExit(main())
