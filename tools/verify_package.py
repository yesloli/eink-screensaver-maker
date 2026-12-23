#!/usr/bin/env python3
"""N18 隔离验收：空目录里验证打包后的单文件 GUI EXE。

检查项：
  1. `--version` 输出 `esm-gui <version>（墨水屏阅读器屏保制作）` 且退出码 0
  2. `--selftest report.txt` 在空目录运行退出码 0，报告含 ≥50 条 PASS 与
     `结果：通过（0 项失败）`，目录只多出报告文件
  3. PE 导入表不含 VCRUNTIME / MSVCP / UCRT（静态 CRT），只依赖系统 DLL
  4. 版本资源：FileVersion/ProductVersion 2.0.0、ProductName、OriginalFilename
  5. 内嵌图标（ExtractIconEx 计数 > 0）

用法：
    python tools/verify_package.py [exe]
    （无参数时检查 dist/eink-screensaver-maker-<version>-win64.exe）
"""
from __future__ import annotations

import ctypes
import ctypes.wintypes as wt
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
APP_NAME = "墨水屏阅读器屏保制作"
EXPECTED_PASS_MIN = 50
FORBIDDEN_IMPORT_HINTS = ("vcruntime", "msvcp", "ucrtbase", "api-ms-win-crt")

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
        raise SystemExit("cannot read [workspace.package] version")
    return m.group(1)

def cstr_at(data: bytes, off: int) -> str:
    end = data.index(b"\0", off)
    return data[off:end].decode("ascii", "replace")

def pe_imports(path: Path) -> list[str]:
    """Minimal PE32+ import directory parser (DLL names only)."""
    data = path.read_bytes()
    e_lfanew = int.from_bytes(data[0x3C:0x40], "little")
    if data[e_lfanew:e_lfanew + 4] != b"PE\0\0":
        raise ValueError("not a PE file")
    coff = e_lfanew + 4
    num_sect = int.from_bytes(data[coff + 2:coff + 4], "little")
    opt_size = int.from_bytes(data[coff + 16:coff + 18], "little")
    opt = coff + 20
    magic = int.from_bytes(data[opt:opt + 2], "little")
    if magic != 0x20B:
        raise ValueError(f"unsupported optional header magic {magic:#x}")
    dir_off = opt + 112
    imp_rva = int.from_bytes(data[dir_off + 8:dir_off + 12], "little")
    sec_off = opt + opt_size
    sections = []
    for i in range(num_sect):
        o = sec_off + i * 40
        vsize = int.from_bytes(data[o + 8:o + 12], "little")
        va = int.from_bytes(data[o + 12:o + 16], "little")
        rsize = int.from_bytes(data[o + 16:o + 20], "little")
        rptr = int.from_bytes(data[o + 20:o + 24], "little")
        sections.append((va, max(vsize, rsize), rptr))

    def rva_to_off(rva: int) -> int | None:
        for va, size, rptr in sections:
            if va <= rva < va + size:
                return rptr + (rva - va)
        return None

    dlls: list[str] = []
    off = rva_to_off(imp_rva) if imp_rva else None
    if off is None:
        return dlls
    while True:
        desc = data[off:off + 20]
        if len(desc) < 20 or desc == b"\0" * 20:
            break
        name_rva = int.from_bytes(desc[12:16], "little")
        if name_rva == 0:
            break
        noff = rva_to_off(name_rva)
        if noff is None:
            break
        dlls.append(cstr_at(data, noff))
        off += 20
    return dlls

def file_version_info(path: Path) -> dict[str, str]:
    ver = ctypes.WinDLL("version", use_last_error=True)
    ver.GetFileVersionInfoSizeW.argtypes = [wt.LPCWSTR, ctypes.POINTER(wt.DWORD)]
    ver.GetFileVersionInfoSizeW.restype = wt.DWORD
    ver.GetFileVersionInfoW.argtypes = [wt.LPCWSTR, wt.DWORD, wt.DWORD, ctypes.c_void_p]
    ver.GetFileVersionInfoW.restype = wt.BOOL
    ver.VerQueryValueW.argtypes = [
        ctypes.c_void_p, wt.LPCWSTR, ctypes.POINTER(ctypes.c_void_p), ctypes.POINTER(wt.UINT)
    ]
    ver.VerQueryValueW.restype = wt.BOOL
    handle = wt.DWORD(0)
    size = ver.GetFileVersionInfoSizeW(str(path), ctypes.byref(handle))
    if not size:
        return {}
    buf = ctypes.create_string_buffer(size)
    if not ver.GetFileVersionInfoW(str(path), 0, size, ctypes.cast(buf, ctypes.c_void_p)):
        return {}
    ptr = ctypes.c_void_p()
    ln = wt.UINT(0)
    translations: list[tuple[int, int]] = []
    if ver.VerQueryValueW(
        ctypes.cast(buf, ctypes.c_void_p), "\\VarFileInfo\\Translation",
        ctypes.byref(ptr), ctypes.byref(ln),
    ):
        count = ln.value // 2
        arr = (wt.WORD * count).from_address(ptr.value)
        for i in range(0, count - 1, 2):
            translations.append((arr[i], arr[i + 1]))
    keys = (
        "CompanyName", "FileDescription", "FileVersion", "InternalName",
        "OriginalFilename", "ProductName", "ProductVersion",
    )
    out: dict[str, str] = {}
    for lang, cp in (translations or [(0x0409, 1200)]):
        local: dict[str, str] = {}
        for key in keys:
            q = f"\\StringFileInfo\\{lang:04x}{cp:04x}\\{key}"
            ptr2 = ctypes.c_void_p()
            ln2 = wt.UINT(0)
            if ver.VerQueryValueW(
                ctypes.cast(buf, ctypes.c_void_p), q, ctypes.byref(ptr2), ctypes.byref(ln2)
            ) and ln2.value:
                local[key] = ctypes.wstring_at(ptr2.value, ln2.value).rstrip("\0")
        if local:
            out = local
            break
    return out

def icon_count(path: Path) -> int:
    shell32 = ctypes.WinDLL("shell32", use_last_error=True)
    shell32.ExtractIconExW.argtypes = [
        wt.LPCWSTR, ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p, wt.UINT
    ]
    shell32.ExtractIconExW.restype = wt.UINT
    return int(shell32.ExtractIconExW(str(path), -1, None, None, 0))

def verify_exe(exe: Path, version: str | None = None, quiet: bool = False) -> dict:
    exe = Path(exe).resolve()
    version = version or read_version()
    checks: list[dict] = []

    def check(name: str, ok: bool, detail: str) -> None:
        checks.append({"name": name, "ok": bool(ok), "detail": detail})
        if not quiet:
            print(f"{'PASS' if ok else 'FAIL'}  {name}  | {detail}")

    sha = sha256_file(exe)
    size = exe.stat().st_size
    work = Path(tempfile.mkdtemp(prefix="esm_pkg_verify_"))
    try:
        # Empty directory with only the EXE.
        copy = work / "esm-gui.exe"
        shutil.copy2(exe, copy)
        try:
            r = subprocess.run([str(copy), "--version"], cwd=str(work),
                               capture_output=True, timeout=60)
            out = r.stdout.decode("utf-8", "replace").strip()
            expect = f"esm-gui {version}（{APP_NAME}）"
            check("--version", r.returncode == 0 and out == expect,
                  f"rc={r.returncode} out={out!r}")
        except Exception as e:  # noqa: BLE001
            check("--version", False, f"exception {e}")

        try:
            r = subprocess.run([str(copy), "--selftest", "report.txt"], cwd=str(work),
                               capture_output=True, timeout=180)
            rep = work / "report.txt"
            text = rep.read_text(encoding="utf-8", errors="replace") if rep.is_file() else ""
            passes = sum(1 for ln in text.splitlines() if ln.startswith("PASS"))
            ok = (
                r.returncode == 0
                and rep.is_file()
                and passes >= EXPECTED_PASS_MIN
                and "结果：通过（0 项失败）" in text
                and "FAIL" not in text
            )
            check("--selftest (empty dir)", ok,
                  f"rc={r.returncode} PASS={passes} report_bytes={len(text.encode('utf-8'))}")
            extra = sorted(p.name for p in work.iterdir())
            check("empty-dir footprint", extra == ["esm-gui.exe", "report.txt"],
                  f"files={extra}")
        except Exception as e:  # noqa: BLE001
            check("--selftest (empty dir)", False, f"exception {e}")
    finally:
        shutil.rmtree(work, ignore_errors=True)

    try:
        imports = pe_imports(exe)
        bad = [d for d in imports if any(h in d.lower() for h in FORBIDDEN_IMPORT_HINTS)]
        check("static CRT (imports)", bool(imports) and not bad,
              f"dlls={len(imports)} forbidden={bad}")
    except Exception as e:  # noqa: BLE001
        imports = []
        check("static CRT (imports)", False, f"parse error {e}")

    try:
        vi = file_version_info(exe)
        ok = (
            vi.get("FileVersion") == version
            and vi.get("ProductVersion") == version
            and vi.get("ProductName") == APP_NAME
            and vi.get("OriginalFilename") == "esm-gui.exe"
        )
        check("version resource", ok,
              f"FileVersion={vi.get('FileVersion')} ProductVersion={vi.get('ProductVersion')} "
              f"ProductName={vi.get('ProductName')} OriginalFilename={vi.get('OriginalFilename')}")
    except Exception as e:  # noqa: BLE001
        vi = {}
        check("version resource", False, f"exception {e}")

    try:
        icons = icon_count(exe)
        check("embedded icon", icons > 0, f"icons={icons}")
    except Exception as e:  # noqa: BLE001
        icons = 0
        check("embedded icon", False, f"exception {e}")

    ok_all = all(c["ok"] for c in checks)
    return {
        "exe": str(exe),
        "size_bytes": size,
        "sha256": sha,
        "version": version,
        "imports": imports,
        "version_info": vi,
        "icon_count": icons,
        "checks": checks,
        "ok": ok_all,
    }

def main() -> int:
    if len(sys.argv) > 1:
        exe = Path(sys.argv[1])
    else:
        exe = ROOT / "dist" / f"eink-screensaver-maker-{read_version()}-win64.exe"
    if not exe.is_file():
        print(f"EXE not found: {exe}")
        return 2
    res = verify_exe(exe)
    print(f"size={res['size_bytes']} sha256={res['sha256']}")
    npass = sum(1 for c in res["checks"] if c["ok"])
    print(f"checks: {npass}/{len(res['checks'])} passed -> {'OK' if res['ok'] else 'FAILED'}")
    return 0 if res["ok"] else 1

if __name__ == "__main__":
    raise SystemExit(main())
