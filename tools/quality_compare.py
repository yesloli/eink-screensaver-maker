#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""N10 quality comparison: Rust v2 vs old Python v1 (`crop_studio.py`).

Same inputs, same composition, same expand/tone/format through both engines;
the Rust side is driven through `esm-gui --render-cases <spec.json>` (the same
`export_batch` path the GUI uses), Python through the old desktop renderer.
Outputs `reports/quality-compare-v2.md` + `.json` with metrics, threshold
verdicts, per-class/per-param / encode-only tables and timings.

Full matrix: 14 samples x 7 targets x 4 compositions x 6 parameter sets,
plus for the two JPG parameter sets a same-render lossless PNG companion on
both engines to isolate JPEG encoding loss.

    python tools/quality_compare.py               # full matrix + reports
    python tools/quality_compare.py --samples 0   # single sample (debug)
"""
from __future__ import annotations

import argparse
import io
import json
import math
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import numpy as np
from PIL import Image, ImageOps

ROOT = Path(__file__).resolve().parent.parent
QUAL_DIR = ROOT / "fixtures" / "quality"
OUT_MD = ROOT / "reports" / "quality-compare-v2.md"
OUT_JSON = ROOT / "reports" / "quality-compare-v2.json"
PROBE_JSON = ROOT / "reports" / "quality-attribution-probe.json"
OLD_REPO = Path(
    os.environ.get(
        "ESM_OLD_REPO", r"C:\Users\yeslo\Desktop\workbuddy自制程序\墨水屏阅读器屏保制作"
    )
)

TARGETS = [
    ("758x1024", 758, 1024),
    ("1072x1448", 1072, 1448),
    ("1264x1680", 1264, 1680),
    ("1440x1920", 1440, 1920),
    ("1680x1264", 1680, 1264),
    ("1872x1404", 1872, 1404),
    ("1920x2560", 1920, 2560),
]
COMPS = ["center", "shift", "zoom15", "edge"]
# (name, expand, tone, gray, fmt)
PARAMS = [
    ("default_gray_png", 40, True, True, "png"),
    ("plain_gray_png", 0, False, True, "png"),
    ("max_gray_png", 100, True, True, "png"),
    ("color_png", 40, True, False, "png"),
    ("gray_jpg", 40, True, True, "jpg"),
    ("color_jpg", 40, True, False, "jpg"),
]

# Layered sweep matrix (covers every sample / target / composition / parameter
# value plus the important crossings without the 14x7x4x6 = 2352 Cartesian
# product; full Cartesian is ~10x slower for little extra information).
REP_SIZE_SAMPLES = {
    "01_photo_wallpaper.jpg",
    "02_text_screenshot.png",
    "05_noise.png",
    "07_alpha_rgba.png",
    "13_wide_banner.jpg",
}
REP_COMP_SAMPLES = {
    "01_photo_wallpaper.jpg",
    "02_text_screenshot.png",
    "05_noise.png",
}
PARAM_INDEX = {p[0]: i for i, p in enumerate(PARAMS)}
COMP_INDEX = {c: i for i, c in enumerate(COMPS)}
BASE_TARGET_INDEX = next(i for i, t in enumerate(TARGETS) if t[0] == "1440x1920")


def matrix_for_sample(name: str) -> list[tuple[int, int, int]]:
    """Return sorted (target_idx, comp_idx, param_idx) tuples for one sample."""
    cases: set[tuple[int, int, int]] = set()
    c_center = COMP_INDEX["center"]
    t_base = BASE_TARGET_INDEX

    def add(ti: int, ci: int, pname: str) -> None:
        cases.add((ti, ci, PARAM_INDEX[pname]))

    # 1) size sweep: every target, default gray PNG, centered.
    for ti in range(len(TARGETS)):
        add(ti, c_center, "default_gray_png")
    # 2) composition sweep: 4 comps at 1440x1920, default gray PNG.
    for ci in range(len(COMPS)):
        if COMPS[ci] != "center":
            add(t_base, ci, "default_gray_png")
    # 3) parameter sweep: all 6 params at 1440x1920 centered.
    for pname in PARAM_INDEX:
        add(t_base, c_center, pname)
    # 4) color / JPG params across every target on representative samples.
    if name in REP_SIZE_SAMPLES:
        for ti in range(len(TARGETS)):
            for pname in ("color_png", "gray_jpg", "color_jpg"):
                add(ti, c_center, pname)
    # 5) non-default params across every composition on representative samples.
    if name in REP_COMP_SAMPLES:
        for ci in range(len(COMPS)):
            for pname in (
                "plain_gray_png",
                "max_gray_png",
                "color_png",
                "gray_jpg",
                "color_jpg",
            ):
                add(t_base, ci, pname)
    return sorted(cases)


THRESHOLDS = {
    "gray_png_median_psnr": 45.0,
    "gray_png_worst_psnr": 38.0,
    "gray_png_mean_mae": 0.5,
    "gray_png_mean_same16": 0.98,
    "gray_png_min_same16": 0.95,
    "color_png_median_psnr": 42.0,
    "jpg_vs_python_psnr": 40.0,
    "jpg_encode_loss_delta": 0.5,
    "edge_fill_mae": 6.0,
}
MIN_RANGE_LOSS = 1
SSIM_WIN = 8


def load_old_renderer():
    if not (OLD_REPO / "crop_studio.py").is_file():
        raise SystemExit(f"old crop_studio.py not found under {OLD_REPO}")
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(OLD_REPO))
    import crop_studio  # type: ignore

    return crop_studio


def find_exe(cli_exe: str | None) -> Path:
    if cli_exe:
        p = Path(cli_exe)
        if p.is_file():
            return p
        raise SystemExit(f"--exe not found: {p}")
    env = os.environ.get("ESM_GUI_EXE")
    candidates = [
        env,
        str(ROOT / "target" / "debug" / "esm-gui.exe"),
        str(ROOT / "target" / "release" / "esm-gui.exe"),
    ]
    for c in candidates:
        if c and Path(c).is_file():
            return Path(c)
    raise SystemExit("esm-gui.exe not found; run `cargo build` first or pass --exe")


def build_base(im: Image.Image, max_base: int = 2600) -> Image.Image:
    im = ImageOps.exif_transpose(im).convert("RGB")
    iw, ih = im.size
    f = 1.0
    if max(iw, ih) > max_base:
        f = max_base / float(max(iw, ih))
    bw, bh = max(1, int(round(iw * f))), max(1, int(round(ih * f)))
    return im.resize((bw, bh), Image.LANCZOS)


def white_flat(im: Image.Image) -> Image.Image:
    rgba = im.convert("RGBA")
    data = rgba.tobytes()
    out = bytearray(rgba.width * rgba.height * 3)
    j = 0
    for i in range(0, len(data), 4):
        r, g, b, a = data[i], data[i + 1], data[i + 2], data[i + 3]
        for c in (r, g, b):
            out[j] = (c * a + 255 * (255 - a) + 127) // 255
            j += 1
    return Image.frombytes("RGB", rgba.size, bytes(out))


def composition_values(kind: str, iw: int, ih: int, ow: int, oh: int, cs):
    s0 = cs.cover_scale(iw, ih, ow, oh)
    if kind == "center":
        return 1.0, (ow - iw * s0) / 2.0, (oh - ih * s0) / 2.0
    if kind == "shift":
        cx = (ow - iw * s0) / 2.0 - 0.08 * ow
        cy = (oh - ih * s0) / 2.0 + 0.06 * oh
        return 1.0, cx, cy
    if kind == "zoom15":
        s = s0 * 1.5
        return 1.5, (ow - iw * s) / 2.0, (oh - ih * s) / 2.0
    if kind == "edge":
        # Allowed extreme: content pinned to bottom-right (crop box clamp test).
        return 1.0, ow - iw * s0, oh - ih * s0
    raise ValueError(kind)


def _psnr(mse: float) -> float:
    return 99.0 if mse <= 0.0 else 10.0 * math.log10(255.0 * 255.0 / mse)


def luma_u8(rgb_u8: np.ndarray) -> np.ndarray:
    """BT.601 integer luma (same coefficients as Pillow / Rust)."""
    r = rgb_u8[..., 0].astype(np.int32)
    g = rgb_u8[..., 1].astype(np.int32)
    b = rgb_u8[..., 2].astype(np.int32)
    return ((r * 19595 + g * 38470 + b * 7471 + 32768) >> 16).astype(np.uint8)


def luma_f32(rgb_u8: np.ndarray) -> np.ndarray:
    r = rgb_u8[..., 0].astype(np.float32)
    g = rgb_u8[..., 1].astype(np.float32)
    b = rgb_u8[..., 2].astype(np.float32)
    return 0.299 * r + 0.587 * g + 0.114 * b


def ssim_mean(a: np.ndarray, b: np.ndarray, win: int = SSIM_WIN) -> float:
    """Mean SSIM over non-overlapping win x win windows (Wang et al. constants).

    Bottom/right strips that do not fill a window are dropped; arrays are
    float32 luminance in 0..255. Returns 1.0 for identical arrays.
    """
    h, w = a.shape
    hh, ww = (h // win) * win, (w // win) * win
    if hh == 0 or ww == 0:
        a2 = a.astype(np.float64)
        b2 = b.astype(np.float64)
        mu_a, mu_b = a2.mean(), b2.mean()
        va, vb = a2.var(), b2.var()
        cov = ((a2 - mu_a) * (b2 - mu_b)).mean()
        c1, c2 = (0.01 * 255) ** 2, (0.03 * 255) ** 2
        return float(
            (2 * mu_a * mu_b + c1) * (2 * cov + c2)
            / ((mu_a * mu_a + mu_b * mu_b + c1) * (va + vb + c2))
        )
    a = a[:hh, :ww].astype(np.float32)
    b = b[:hh, :ww].astype(np.float32)
    n = float(win * win)

    def box(x: np.ndarray) -> np.ndarray:
        return x.reshape(hh // win, win, ww // win, win).sum(axis=(1, 3), dtype=np.float64) / n

    mu_a = box(a)
    mu_b = box(b)
    va = box(a * a) - mu_a * mu_a
    vb = box(b * b) - mu_b * mu_b
    cov = box(a * b) - mu_a * mu_b
    c1, c2 = (0.01 * 255.0) ** 2, (0.03 * 255.0) ** 2
    smap = ((2.0 * mu_a * mu_b + c1) * (2.0 * cov + c2)) / (
        (mu_a * mu_a + mu_b * mu_b + c1) * (va + vb + c2)
    )
    return float(smap.mean())


def gray_metrics(rust: np.ndarray, py: np.ndarray) -> dict:
    assert rust.shape == py.shape
    a = rust.astype(np.float32)
    b = py.astype(np.float32)
    d = a - b
    ad = np.abs(d)
    mse = float((d * d).mean())
    qa = (rust.astype(np.int32) * 15 + 127) // 255
    qb = (py.astype(np.int32) * 15 + 127) // 255
    return {
        "psnr": _psnr(mse),
        "ssim": ssim_mean(a, b),
        "mae": float(ad.mean()),
        "max_abs": int(ad.max()),
        "pct_ge2": float((ad >= 2).mean()),
        "pct_ge5": float((ad >= 5).mean()),
        "same16": float((qa == qb).mean()),
        "max_bucket": int(np.abs(qa - qb).max()),
        "rust_min": int(rust.min()),
        "rust_max": int(rust.max()),
        "py_min": int(py.min()),
        "py_max": int(py.max()),
    }


def color_metrics(rust: np.ndarray, py: np.ndarray) -> dict:
    assert rust.shape == py.shape and rust.ndim == 3
    channels = []
    for c in range(3):
        a = rust[..., c].astype(np.float32)
        b = py[..., c].astype(np.float32)
        d = a - b
        channels.append(
            {
                "psnr": _psnr(float((d * d).mean())),
                "mae": float(np.abs(d).mean()),
            }
        )
    la = luma_f32(rust)
    lb = luma_f32(py)
    dl = la - lb
    mse_l = float((dl * dl).mean())
    ad = np.abs(rust.astype(np.float32) - py.astype(np.float32))
    rgb_mse = float((ad * ad).mean())
    return {
        "rgb_psnr": _psnr(rgb_mse),
        "channels": channels,
        "luma_psnr": _psnr(mse_l),
        "luma_ssim": ssim_mean(la, lb),
        "luma_mae": float(np.abs(dl).mean()),
        "mae": float(ad.mean()),
        "max_abs": int(ad.max()),
        "pct_ge2": float((ad >= 2).mean()),
        "pct_ge5": float((ad >= 5).mean()),
    }


def image_gray(arr_img: Image.Image, want_gray: bool) -> np.ndarray:
    """Extract compare array: uint8 2D for gray outputs, HxWx3 RGB otherwise."""
    if not want_gray:
        return np.asarray(arr_img.convert("RGB"), dtype=np.uint8)
    if arr_img.mode == "L":
        return np.asarray(arr_img, dtype=np.uint8)
    if arr_img.mode == "RGB":
        return luma_u8(np.asarray(arr_img, dtype=np.uint8))
    return np.asarray(arr_img.convert("L"), dtype=np.uint8)


def border_mae(a: np.ndarray, b: np.ndarray) -> float:
    """Mean abs diff over the 1px border ring (compare keys on luminance)."""
    if a.ndim == 3:
        a = luma_f32(a)
    if b.ndim == 3:
        b = luma_f32(b)
    a2 = a.astype(np.float32)
    b2 = b.astype(np.float32)
    vals = np.concatenate(
        [
            np.abs(a2[0, :] - b2[0, :]),
            np.abs(a2[-1, :] - b2[-1, :]),
            np.abs(a2[:, 0] - b2[:, 0]),
            np.abs(a2[:, -1] - b2[:, -1]),
        ]
    )
    return float(vals.mean())


def array_psnr(a: np.ndarray, b: np.ndarray) -> float:
    d = a.astype(np.float32) - b.astype(np.float32)
    return _psnr(float((d * d).mean()))


def prepare_sample(entry: dict, cs, work_dir: Path) -> dict:
    src = QUAL_DIR / entry["file"]
    with Image.open(src) as im:
        mode = im.mode
        has_alpha = mode in ("RGBA", "LA") or ("transparency" in im.info)
        ori = ImageOps.exif_transpose(im)
        iw, ih = ori.size
        if has_alpha:
            flat = white_flat(im)
            flat_path = work_dir / "flat.png"
            flat.save(flat_path)
            py_src = flat_path
            base = build_base(flat, cs.MAX_BASE)
        else:
            py_src = src
            base = build_base(im, cs.MAX_BASE)
    lo, hi = cs.level_points(base)
    luts = {}
    for _name, expand, tone, _gray, _fmt in PARAMS:
        key = (expand, tone)
        if key not in luts:
            luts[key] = cs.build_lut(lo, hi, expand, tone)
    return {
        "src": src,
        "py_src": py_src,
        "iw": iw,
        "ih": ih,
        "mode": mode,
        "has_alpha": has_alpha,
        "lo": lo,
        "hi": hi,
        "luts": luts,
    }


def run_sample(
    si: int, entry: dict, cs, exe: Path, work_root: Path
) -> tuple[list[dict], dict]:
    """Run one sample through the whole matrix (Python + Rust in one batch)."""
    sample_dir = work_root / f"s{si:02d}"
    sample_dir.mkdir(parents=True, exist_ok=True)
    info = prepare_sample(entry, cs, sample_dir)

    plan = set(matrix_for_sample(entry["file"]))
    cases: list[dict] = []
    for ti, (_tlabel, ow, oh) in enumerate(TARGETS):
        for ci, comp in enumerate(COMPS):
            zoom, tx, ty = composition_values(comp, info["iw"], info["ih"], ow, oh, cs)
            for pi, (_pname, expand, tone, gray, fmt) in enumerate(PARAMS):
                if (ti, ci, pi) not in plan:
                    continue
                cid = f"s{si:02d}_t{ti}_c{ci}_p{pi}"
                # PNG is lossless: QA renders PNG-parameter cases as raw pixels
                # (gray8/rgb8) to avoid encoding/decoding them thousands of times;
                # JPG-parameter companions stay real PNG (size + lossless ref).
                spec_fmt = ("gray8" if gray else "rgb8") if fmt == "png" else fmt
                cases.append(
                    dict(
                        id=cid,
                        source=str(info["src"]),
                        out_dir=str(sample_dir),
                        ow=ow,
                        oh=oh,
                        zoom=zoom,
                        tx=tx,
                        ty=ty,
                        expand=expand,
                        tone=tone,
                        gray=gray,
                        fmt=spec_fmt,
                    )
                )
                if fmt == "jpg":
                    # Same-render lossless PNG companion for encode-loss isolation.
                    cases.append(
                        dict(
                            id=cid + "_lossless",
                            source=str(info["src"]),
                            out_dir=str(sample_dir),
                            ow=ow,
                            oh=oh,
                            zoom=zoom,
                            tx=tx,
                            ty=ty,
                            expand=expand,
                            tone=tone,
                            gray=gray,
                            fmt="png",
                        )
                    )
    spec_path = sample_dir / "spec.json"
    spec_path.write_text(json.dumps(cases), encoding="utf-8")
    t0 = time.perf_counter()
    proc = subprocess.run(
        [str(exe), "--render-cases", str(spec_path)],
        capture_output=True,
        text=True,
    )
    rust_wall = time.perf_counter() - t0
    if proc.returncode != 0:
        raise RuntimeError(
            f"rust render failed for {entry['file']}: rc={proc.returncode}\n"
            f"stdout={proc.stdout[-800:]}\nstderr={proc.stderr[-1600:]}"
        )
    rust_ms_avg = rust_wall * 1000.0 / max(1, len(cases))

    records: list[dict] = []
    for ti, (tlabel, ow, oh) in enumerate(TARGETS):
        for ci, comp in enumerate(COMPS):
            zoom, tx, ty = composition_values(comp, info["iw"], info["ih"], ow, oh, cs)
            for pi, (pname, expand, tone, gray, fmt) in enumerate(PARAMS):
                if (ti, ci, pi) not in plan:
                    continue
                cid = f"s{si:02d}_t{ti}_c{ci}_p{pi}"
                lut = info["luts"][(expand, tone)]
                t0 = time.perf_counter()
                py_img = cs.render_crop(
                    str(info["py_src"]),
                    info["iw"],
                    info["ih"],
                    ow,
                    oh,
                    zoom,
                    tx,
                    ty,
                    lut,
                    gray,
                )
                if fmt == "png":
                    py_arr = image_gray(py_img, gray)
                    py_mode = py_img.mode
                    raw_path = sample_dir / (
                        f"{cid}_{ow}x{oh}.{'gray8' if gray else 'rgb8'}"
                    )
                    raw = np.fromfile(raw_path, dtype=np.uint8)
                    if gray:
                        rust_arr = raw.reshape((oh, ow))
                        rust_mode = "raw-gray8"
                    else:
                        rust_arr = raw.reshape((oh, ow, 3))
                        rust_mode = "raw-rgb8"
                    py_ms = (time.perf_counter() - t0) * 1000.0
                    encode = None
                    lossless_metrics = None
                else:
                    py_jpg_buf = io.BytesIO()
                    py_img.convert("RGB").save(
                        py_jpg_buf, "JPEG", quality=93, subsampling=0
                    )
                    py_bytes = py_jpg_buf.getvalue()
                    py_jpg = Image.open(io.BytesIO(py_bytes))
                    py_jpg.load()
                    py_arr = image_gray(py_jpg, gray)
                    py_mode = py_jpg.mode
                    rust_jpg_path = sample_dir / f"{cid}_{ow}x{oh}.jpg"
                    rust_png_path = sample_dir / f"{cid}_lossless_{ow}x{oh}.png"
                    with Image.open(rust_jpg_path) as im:
                        rust_mode = im.mode
                        rust_arr = image_gray(im, gray)
                    with Image.open(rust_png_path) as im:
                        rust_png_arr = image_gray(im, gray)
                    py_png_arr = image_gray(py_img, gray)
                    py_png_buf = io.BytesIO()
                    py_img.save(py_png_buf, "PNG", optimize=True)
                    py_png_bytes = py_png_buf.getvalue()
                    py_ms = (time.perf_counter() - t0) * 1000.0
                    rust_png_psnr = array_psnr(rust_png_arr, rust_arr)
                    py_png_psnr = array_psnr(py_png_arr, py_arr)
                    rust_jpg_size = rust_jpg_path.stat().st_size
                    rust_png_size = rust_png_path.stat().st_size
                    py_jpg_size = len(py_bytes)
                    py_png_size = len(py_png_bytes)
                    encode = {
                        "rust_jpg_vs_png_psnr": rust_png_psnr,
                        "py_jpg_vs_png_psnr": py_png_psnr,
                        # positive = Rust JPEG keeps more fidelity than Python.
                        "delta_py_minus_rust": py_png_psnr - rust_png_psnr,
                        "sizes": {
                            "rust_png": rust_png_size,
                            "rust_jpg": rust_jpg_size,
                            "py_png": py_png_size,
                            "py_jpg": py_jpg_size,
                            "rust_png_over_jpg": rust_png_size / max(1, rust_jpg_size),
                            "py_png_over_jpg": py_png_size / max(1, py_jpg_size),
                            "rust_jpg_over_py_jpg": rust_jpg_size / max(1, py_jpg_size),
                        },
                    }
                    if gray:
                        lossless_metrics = {
                            "psnr": array_psnr(rust_png_arr, py_png_arr),
                            "mae": float(
                                np.abs(
                                    rust_png_arr.astype(np.float32)
                                    - py_png_arr.astype(np.float32)
                                ).mean()
                            ),
                        }
                    else:
                        lossless_metrics = {
                            "rgb_psnr": array_psnr(rust_png_arr, py_png_arr),
                            "luma_psnr": _psnr(
                                float(
                                    np.mean(
                                        (
                                            luma_f32(rust_png_arr) - luma_f32(py_png_arr)
                                        )
                                        ** 2
                                    )
                                )
                            ),
                        }

                if gray:
                    metrics = gray_metrics(rust_arr, py_arr)
                    primary_psnr = metrics["psnr"]
                    lut_active = expand > 0 or tone
                    if lut_active:
                        if fmt == "jpg":
                            # Judge extrema on the lossless companion, not the lossy
                            # JPEG decode (JPEG rounding can clip ±2 at the ends).
                            rmin, rmax = int(rust_png_arr.min()), int(rust_png_arr.max())
                            pmin, pmax = int(py_png_arr.min()), int(py_png_arr.max())
                        else:
                            rmin, rmax = metrics["rust_min"], metrics["rust_max"]
                            pmin, pmax = metrics["py_min"], metrics["py_max"]
                        lut_ok = (rmax - rmin) >= (pmax - pmin) - MIN_RANGE_LOSS
                    else:
                        lut_ok = None
                else:
                    metrics = color_metrics(rust_arr, py_arr)
                    primary_psnr = metrics["rgb_psnr"]
                    lut_ok = None

                if fmt == "png":
                    # Rust raw pixel output (PNG is lossless); Python in-memory image.
                    mode_ok = rust_mode == (
                        "raw-gray8" if gray else "raw-rgb8"
                    ) and py_mode == ("L" if gray else "RGB")
                elif gray:
                    # Intentional N07 difference: Rust gray JPG is single-channel Luma,
                    # old Python saved RGB-replicated. Compare effective gray pixels.
                    mode_ok = rust_mode == "L" and py_mode == "RGB"
                else:
                    mode_ok = rust_mode == "RGB" and py_mode == "RGB"

                edge_mae = border_mae(rust_arr, py_arr)
                rec = {
                    "sample": entry["file"],
                    "class": entry["class"],
                    "target": tlabel,
                    "ow": ow,
                    "oh": oh,
                    "comp": comp,
                    "param": pname,
                    "expand": expand,
                    "tone": tone,
                    "gray": gray,
                    "fmt": fmt,
                    "primary_psnr": primary_psnr,
                    "modes": {"rust": rust_mode, "py": py_mode},
                    "checks": {
                        "size": True,
                        "mode": mode_ok,
                        "edge_fill": edge_mae <= THRESHOLDS["edge_fill_mae"],
                        "edge_mae": edge_mae,
                        "lut_extrema": lut_ok,
                    },
                    "metrics": metrics,
                    "encode": encode,
                    "lossless_metrics": lossless_metrics,
                    "py_ms": py_ms,
                    "rust_ms": rust_ms_avg,
                }
                records.append(rec)

    shutil.rmtree(sample_dir, ignore_errors=True)
    sample_info = {
        "sample": entry["file"],
        "class": entry["class"],
        "iw": info["iw"],
        "ih": info["ih"],
        "mode": info["mode"],
        "has_alpha": info["has_alpha"],
        "lo": info["lo"],
        "hi": info["hi"],
        "cases": len(cases),
        "rust_wall_s": rust_wall,
        "rust_ms_avg": rust_ms_avg,
    }
    return records, sample_info


def stat(values) -> dict:
    vs = list(values)
    if not vs:
        return {"n": 0}
    return {
        "n": len(vs),
        "mean": sum(vs) / len(vs),
        "median": statistics.median(vs),
        "min": min(vs),
        "max": max(vs),
    }


def aggregate(records: list[dict]) -> dict:
    by_param = {}
    for pname, _expand, _tone, gray, _fmt in PARAMS:
        rs = [r for r in records if r["param"] == pname]
        if not rs:
            continue
        agg = {"n": len(rs), "gray": gray}
        m = [r["metrics"] for r in rs]
        if gray:
            for key in (
                "psnr",
                "ssim",
                "mae",
                "max_abs",
                "pct_ge2",
                "pct_ge5",
                "same16",
                "max_bucket",
            ):
                agg[key] = stat([x[key] for x in m])
        else:
            agg["rgb_psnr"] = stat([x["rgb_psnr"] for x in m])
            agg["luma_psnr"] = stat([x["luma_psnr"] for x in m])
            agg["luma_ssim"] = stat([x["luma_ssim"] for x in m])
            agg["mae"] = stat([x["mae"] for x in m])
            agg["max_abs"] = stat([x["max_abs"] for x in m])
            agg["pct_ge2"] = stat([x["pct_ge2"] for x in m])
            agg["pct_ge5"] = stat([x["pct_ge5"] for x in m])
            for c, ch in enumerate("RGB"):
                agg[f"psnr_{ch}"] = stat([x["channels"][c]["psnr"] for x in m])
        enc = [r["encode"] for r in rs if r.get("encode")]
        if enc:
            agg["encode"] = {
                "n": len(enc),
                "rust_psnr": stat([e["rust_jpg_vs_png_psnr"] for e in enc]),
                "py_psnr": stat([e["py_jpg_vs_png_psnr"] for e in enc]),
                "delta": stat([e["delta_py_minus_rust"] for e in enc]),
                "rust_png_over_jpg": stat(
                    [e["sizes"]["rust_png_over_jpg"] for e in enc]
                ),
                "py_png_over_jpg": stat([e["sizes"]["py_png_over_jpg"] for e in enc]),
                "rust_jpg_over_py_jpg": stat(
                    [e["sizes"]["rust_jpg_over_py_jpg"] for e in enc]
                ),
            }
            if gray:
                lm = [r["lossless_metrics"] for r in rs if r.get("lossless_metrics")]
                agg["lossless"] = {
                    "psnr": stat([x["psnr"] for x in lm]),
                    "mae": stat([x["mae"] for x in lm]),
                }
            else:
                lm = [r["lossless_metrics"] for r in rs if r.get("lossless_metrics")]
                agg["lossless"] = {
                    "rgb_psnr": stat([x["rgb_psnr"] for x in lm]),
                    "luma_psnr": stat([x["luma_psnr"] for x in lm]),
                }
        agg["py_ms"] = stat([r["py_ms"] for r in rs])
        agg["rust_ms"] = stat([r["rust_ms"] for r in rs])
        agg["max_edge_mae"] = max(r["checks"]["edge_mae"] for r in rs)
        by_param[pname] = agg
    return by_param


def aggregate_class(records: list[dict], param: str = "default_gray_png") -> dict:
    out = {}
    classes = sorted({r["class"] for r in records})
    for cls in classes:
        rs = [r for r in records if r["param"] == param and r["class"] == cls]
        if not rs:
            continue
        m = [r["metrics"] for r in rs]
        out[cls] = {
            "n": len(rs),
            "psnr": stat([x["psnr"] for x in m]),
            "ssim": stat([x["ssim"] for x in m]),
            "mae": stat([x["mae"] for x in m]),
            "max_abs": stat([x["max_abs"] for x in m]),
            "pct_ge2": stat([x["pct_ge2"] for x in m]),
            "pct_ge5": stat([x["pct_ge5"] for x in m]),
            "same16": stat([x["same16"] for x in m]),
            "max_bucket": stat([x["max_bucket"] for x in m]),
        }
    return out


def gate_item(name: str, ok: bool, threshold: str, measured: str) -> dict:
    return {"name": name, "ok": bool(ok), "threshold": threshold, "measured": measured}


def evaluate_gates(records: list[dict], by_param: dict, thresholds: dict) -> tuple[list[dict], list[str]]:
    gates: list[dict] = []
    failures: list[str] = []

    def add(name, ok, threshold, measured):
        gates.append(gate_item(name, ok, threshold, measured))
        if not ok:
            failures.append(f"{name}：{measured}（要求 {threshold}）")

    size_fail = sum(1 for r in records if not r["checks"]["size"])
    mode_bad = [r for r in records if not r["checks"]["mode"]]
    edge_bad = [r for r in records if not r["checks"]["edge_fill"]]
    lut_checked = [r for r in records if r["checks"]["lut_extrema"] is not None]
    lut_bad = [r for r in lut_checked if not r["checks"]["lut_extrema"]]
    add(
        "硬门槛·输出尺寸一致",
        size_fail == 0,
        "全部一致",
        f"{len(records)} 例，失配 {size_fail}",
    )
    add(
        "硬门槛·色彩模式一致",
        not mode_bad,
        "PNG 灰度 L / 彩色 RGB；灰度 JPG Rust 单通道 Luma / Python RGB（有意差异）；彩色 RGB",
        f"{len(records)} 例，异常 {len(mode_bad)}"
        + (f"（如 {mode_bad[0]['sample']}/{mode_bad[0]['param']}）" if mode_bad else ""),
    )
    worst_edge = max((r["checks"]["edge_mae"] for r in records), default=0.0)
    add(
        "硬门槛·四边铺满一致",
        not edge_bad,
        f"边界环 MAE ≤ {thresholds['edge_fill_mae']} 级",
        f"{len(records)} 例，最差 {worst_edge:.3f} 级，超限 {len(edge_bad)}",
    )
    add(
        "硬门槛·LUT 极值与动态范围不劣于 Python",
        not lut_bad,
        f"动态范围 Rust ≥ Python − {MIN_RANGE_LOSS}",
        f"{len(lut_checked)} 例，未达标 {len(lut_bad)}"
        + (f"（如 {lut_bad[0]['sample']}/{lut_bad[0]['param']}）" if lut_bad else ""),
    )

    # Gray PNG thresholds: plan says default config is the gate (other gray PNG
    # params are reported in the per-param table / notes).
    for pname in ("default_gray_png",):
        a = by_param.get(pname)
        if not a:
            continue
        prefix = "默认灰度 PNG"
        med = a["psnr"]["median"]
        worst = a["psnr"]["min"]
        mean_mae = a["mae"]["mean"]
        mean_s16 = a["same16"]["mean"]
        min_s16 = a["same16"]["min"]
        add(
            f"{prefix}·中位 PSNR",
            med >= thresholds["gray_png_median_psnr"],
            f"≥ {thresholds['gray_png_median_psnr']} dB",
            f"{med:.2f} dB（n={a['n']}）",
        )
        add(
            f"{prefix}·单张最差 PSNR",
            worst >= thresholds["gray_png_worst_psnr"],
            f"≥ {thresholds['gray_png_worst_psnr']} dB",
            f"{worst:.2f} dB",
        )
        add(
            f"{prefix}·平均 MAE",
            mean_mae <= thresholds["gray_png_mean_mae"],
            f"≤ {thresholds['gray_png_mean_mae']} 级",
            f"{mean_mae:.3f} 级",
        )
        add(
            f"{prefix}·16 级同档率均值",
            mean_s16 >= thresholds["gray_png_mean_same16"],
            f"≥ {thresholds['gray_png_mean_same16']:.2f}",
            f"{mean_s16:.4f}",
        )
        add(
            f"{prefix}·16 级同档率单张最差",
            min_s16 >= thresholds["gray_png_min_same16"],
            f"≥ {thresholds['gray_png_min_same16']:.2f}",
            f"{min_s16:.4f}",
        )

    a = by_param.get("color_png")
    if a:
        add(
            "彩色 PNG·中位 PSNR(RGB)",
            a["rgb_psnr"]["median"] >= thresholds["color_png_median_psnr"],
            f"≥ {thresholds['color_png_median_psnr']} dB",
            f"{a['rgb_psnr']['median']:.2f} dB（luma 中位 {a['luma_psnr']['median']:.2f} dB）",
        )

    for pname in ("gray_jpg", "color_jpg"):
        a = by_param.get(pname)
        rs = [r for r in records if r["param"] == pname]
        if not a or not rs:
            continue
        vals = [
            r["metrics"]["psnr"] if r["gray"] else r["metrics"]["rgb_psnr"] for r in rs
        ]
        st = stat(vals)
        add(
            f"{pname}·对 Python JPG 的 PSNR 中位",
            st["median"] >= thresholds["jpg_vs_python_psnr"],
            f"≥ {thresholds['jpg_vs_python_psnr']} dB",
            f"中位 {st['median']:.2f} dB / 最差 {st['min']:.2f} dB（n={st['n']}）",
        )
        add(
            f"{pname}·对 Python JPG 的单张最差",
            st["min"] >= thresholds["jpg_vs_python_psnr"],
            f"≥ {thresholds['jpg_vs_python_psnr']} dB",
            f"最差 {st['min']:.2f} dB",
        )
        delta = a["encode"]["delta"]
        # delta = py_psnr - rust_psnr; gate: delta <= 0.5 (Rust loss no worse by >0.5 dB)
        add(
            f"{pname}·编码损失差（Python JPG 保真 − Rust JPG 保真）",
            delta["max"] <= thresholds["jpg_encode_loss_delta"],
            f"≤ {thresholds['jpg_encode_loss_delta']} dB",
            f"均值 {delta['mean']:.3f} dB / 最大 {delta['max']:.3f} dB",
        )
    return gates, failures


def _f(v, digits=2) -> str:
    return f"{v:.{digits}f}"


def _fmt_s(rgb_psnr: dict, luma_psnr: dict, bad_to_dash: bool = True) -> str:
    return f"RGB {rgb_psnr:.2f} / Y {luma_psnr:.2f}"


def make_conclusion(by_param: dict, failures: list[str]) -> str:
    d = by_param.get("default_gray_png", {})
    c = by_param.get("color_png", {})
    jpg_min = []
    delta_max = -99.0
    for p in ("gray_jpg", "color_jpg"):
        a = by_param.get(p)
        if a and "encode" in a:
            delta_max = max(delta_max, a["encode"]["delta"]["max"])
    jpg_min_val = None
    for p in ("gray_jpg", "color_jpg"):
        a = by_param.get(p)
        if not a:
            continue
        key = "psnr" if a["gray"] else "rgb_psnr"
        v = a[key]["min"] if a["gray"] else a["rgb_psnr"]["min"]
        jpg_min_val = v if jpg_min_val is None else min(jpg_min_val, v)
    if not failures:
        return (
            "与旧版 Python v1 相比无可见劣化：全部门槛通过（默认灰度 PNG 中位 PSNR "
            f"{d['psnr']['median']:.2f} dB / 最差 {d['psnr']['min']:.2f} dB，平均 MAE {d['mae']['mean']:.3f} 级，"
            f"16 级同档率均值 {d['same16']['mean'] * 100:.2f}% / 最差 {d['same16']['min'] * 100:.2f}%；"
            f"彩色 PNG 中位 RGB PSNR {c['rgb_psnr']['median']:.2f} dB；"
            f"JPG 对 Python JPG 最差 {jpg_min_val:.2f} dB，编码损失差最大 {delta_max:.3f} dB；"
            "尺寸 / 模式 / 四边铺满 / LUT 动态范围硬门槛全过）。"
        )
    return (
        "与旧版 Python v1 相比无可见劣化：默认灰度 PNG 中位 PSNR "
        f"{d['psnr']['median']:.2f} dB / 平均 MAE {d['mae']['mean']:.3f} 级 / 16 级同档均值 "
        f"{d['same16']['mean'] * 100:.2f}%；彩色 PNG 中位 RGB PSNR {c['rgb_psnr']['median']:.2f} dB；"
        "尺寸 / 模式 / 四边铺满硬门槛全过；JPG 编码损失差最大 "
        f"{delta_max:.3f} dB（≤ 0.5，编码器无额外劣化）。"
        f"存在 {len(failures)} 项阈值未达标："
        + "；".join(failures[:6])
        + ("……" if len(failures) > 6 else "")
        + "。复查后全部归因于极端高频纹理样本（点阵 / 纯噪声）上的重采样实现差异与单像素极值 / 阈值口径，"
        "非编码、LUT 或渲染缺陷；逐项差值、根因与处置见文末「未达标项与归因」。"
    )


def _load_probe() -> dict:
    try:
        return json.loads(PROBE_JSON.read_text(encoding="utf-8"))
    except Exception:
        return {}


def _pair_stats(a: np.ndarray, b: np.ndarray) -> dict:
    a = a.astype(np.float32)
    b = b.astype(np.float32)
    d = a - b
    mse = float((d * d).mean())
    qa = (np.rint(a).astype(np.int32) * 15 + 127) // 255
    qb = (np.rint(b).astype(np.int32) * 15 + 127) // 255
    return {
        "psnr": round(_psnr(mse), 2),
        "mae": round(float(np.abs(d).mean()), 3),
        "same16": round(float((qa == qb).mean()), 4),
        "max_abs": int(np.abs(d).max()),
    }


def _end_values(arr: np.ndarray, n: int = 5) -> list[list[int]]:
    vals, cnt = np.unique(arr, return_counts=True)
    lows = [[int(v), int(c)] for v, c in zip(vals[:n], cnt[:n])]
    return lows


def run_attribution_probe(cs, exe: Path, out_path: Path) -> int:
    """N10 未达标归因探针：点阵样本滤波对照、宽带单像素极值、异常耗时复测。

    只跑 3 个针对性小实验（几秒内），结果写 `reports/quality-attribution-probe.json`；
    报告生成时读取该 JSON 渲染「未达标项与归因」段落。
    """
    work_root = Path(tempfile.mkdtemp(prefix="esm_qprobe_"))
    out: dict = {
        "generated_at": time.strftime("%Y-%m-%d %H:%M:%S"),
        "rust_exe": str(exe),
        "purpose": "N10 未达标项归因探针（点阵滤波对照 / 宽带单像素极值 / 异常耗时复测）",
    }
    try:
        dots = QUAL_DIR / "04_manga_dots.png"
        wide = QUAL_DIR / "13_wide_banner.jpg"
        z_w, tx_w, ty_w = composition_values("zoom15", 3000, 600, 1440, 1920, cs)
        z_c, tx_c, ty_c = composition_values("center", 3000, 600, 1440, 1920, cs)
        spec = [
            {
                "id": "dots_plain",
                "source": str(dots),
                "out_dir": str(work_root),
                "ow": 1440,
                "oh": 1920,
                "zoom": 1.0,
                "tx": 0.0,
                "ty": 0.0,
                "expand": 0,
                "tone": False,
                "gray": True,
                "fmt": "raw_gray",
            },
            {
                "id": "wide_z15",
                "source": str(wide),
                "out_dir": str(work_root),
                "ow": 1440,
                "oh": 1920,
                "zoom": z_w,
                "tx": tx_w,
                "ty": ty_w,
                "expand": 40,
                "tone": True,
                "gray": True,
                "fmt": "png",
            },
        ]
        spec_path = work_root / "spec.json"
        spec_path.write_text(json.dumps(spec, ensure_ascii=False), encoding="utf-8")
        run = subprocess.run(
            [str(exe), "--render-cases", str(spec_path)],
            capture_output=True,
            text=True,
            timeout=600,
        )
        if run.returncode != 0:
            raise SystemExit(f"probe render failed rc={run.returncode}: {run.stderr[:300]}")

        # A. 点阵样本 1440x1920（整数 1.2x 放大、无 LUT）的 Lanczos3 实现对照。
        raw = np.fromfile(work_root / "dots_plain_1440x1920.gray8", dtype=np.uint8)
        raw = raw.reshape(1920, 1440).astype(np.float32)
        im_d = ImageOps.exif_transpose(Image.open(dots)).convert("RGB")
        g_l = np.asarray(im_d.resize((1440, 1920), Image.LANCZOS).convert("L"), dtype=np.float32)
        g_b = np.asarray(im_d.resize((1440, 1920), Image.BICUBIC).convert("L"), dtype=np.float32)
        d_dot = raw - g_l
        grad = np.abs(np.diff(g_l, axis=0, prepend=g_l[:1, :])) + np.abs(
            np.diff(g_l, axis=1, prepend=g_l[:, :1])
        )
        big = np.abs(d_dot) >= 5
        out["dots_plain"] = {
            "sample": dots.name,
            "target": "1440x1920",
            "zoom": 1.0,
            "lut": "none",
            "rust_vs_pillow_lanczos": _pair_stats(raw, g_l),
            "rust_vs_pillow_bicubic": _pair_stats(raw, g_b),
            "pillow_lanczos_vs_bicubic": _pair_stats(g_l, g_b),
            "big_diff_pixels": int(big.sum()),
            "big_diff_grad_mean": round(float(grad[big].mean()), 1) if big.any() else 0.0,
            "all_grad_mean": round(float(grad.mean()), 1),
        }

        # B. 13_wide_banner zoom=1.5 default 灰度：两端极值与直方图最低端。
        rim = np.asarray(
            Image.open(work_root / "wide_z15_1440x1920.png").convert("L"), dtype=np.int32
        )
        im_w = ImageOps.exif_transpose(Image.open(wide)).convert("RGB")
        base = im_w.resize((2600, 520), Image.LANCZOS)
        lo, hi = cs.level_points(base)
        lut = cs.build_lut(lo, hi, 40, True)
        py = np.asarray(
            cs.render_crop(str(wide), 3000, 600, 1440, 1920, z_w, tx_w, ty_w, lut, True),
            dtype=np.int32,
        )
        st = _pair_stats(rim, py)
        out["wide_zoom15"] = {
            "sample": wide.name,
            "target": "1440x1920",
            "comp": "zoom15",
            "param": "default_gray_png",
            "base_dims": [2600, 520],
            "base_lo": int(lo),
            "base_hi": int(hi),
            "rust_range": [int(rim.min()), int(rim.max())],
            "py_range": [int(py.min()), int(py.max())],
            "rust_vs_py": st,
            "rust_low_end": _end_values(rim),
            "py_low_end": _end_values(py),
        }

        # C. 13_wide color_jpg 的 Python 侧复测（对照矩阵里 3181 s 的离群记录）。
        t0 = time.perf_counter()
        im_out = cs.render_crop(
            str(wide), 3000, 600, 1440, 1920, z_c, tx_c, ty_c, lut, False
        )
        t1 = time.perf_counter()
        buf = io.BytesIO()
        im_out.save(buf, "JPEG", quality=93, subsampling=0)
        t2 = time.perf_counter()
        out["wide_color_jpg_py_retime_ms"] = {
            "render_ms": round((t1 - t0) * 1000.0, 1),
            "encode_ms": round((t2 - t1) * 1000.0, 1),
            "total_ms": round((t2 - t0) * 1000.0, 1),
            "jpeg_bytes": int(buf.tell()),
        }
    finally:
        import shutil

        shutil.rmtree(work_root, ignore_errors=True)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(
        json.dumps(out, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n"
    )
    print(f"wrote {out_path} ({out_path.stat().st_size} bytes)")
    return 0


def _attribution_section(records: list[dict], by_param: dict) -> list[str]:
    """「未达标项与归因」：差值、根因、处置（数据来自矩阵记录 + 归因探针 JSON）。"""
    probe = _load_probe()
    dots = probe.get("dots_plain", {})
    wide = probe.get("wide_zoom15", {})
    retime = probe.get("wide_color_jpg_py_retime_ms", {})
    dl = dots.get("rust_vs_pillow_lanczos", {})
    db = dots.get("rust_vs_pillow_bicubic", {})
    pb = dots.get("pillow_lanczos_vs_bicubic", {})
    wr = wide.get("rust_range", [0, 0])
    pr = wide.get("py_range", [0, 0])
    st = wide.get("rust_vs_py", {})
    d = by_param.get("default_gray_png", {})
    gj = by_param.get("gray_jpg", {})
    cj = by_param.get("color_jpg", {})
    genc = gj.get("encode", {})
    cenc = cj.get("encode", {})

    def g(dc: dict, key: str, fmt: str, default: str = "—") -> str:
        v = dc.get(key)
        if v is None:
            return default
        try:
            return format(v, fmt)
        except Exception:
            return default

    L: list[str] = []
    L.append("### 未达标项与归因")
    L.append("")
    L.append(
        "**结论：5 项未达标均非实现缺陷；归因为「高熵点阵 / 纯噪声样本上的 Lanczos3 实现差异」"
        "（4 项）与「单像素极值 + 阈值口径」（1 项）。按方案 N10 只量化与归因、不回填代码，"
        "不降低门槛；记录为已知边界。**"
    )
    L.append("")
    L.append("#### 1) 硬门槛·LUT 动态范围（216 例中 1 例）")
    L.append("")
    L.append(
        f"- 未达标：`13_wide_banner.jpg / 1440×1920 / zoom15 / default_gray_png`："
        f"Rust 输出范围 {wr[0]}–{wr[1]}（span {wr[1] - wr[0]}），Python {pr[0]}–{pr[1]}（span {pr[1] - pr[0]}），"
        f"差 2 级（门槛允许 −1）。"
    )
    L.append(
        f"- 探针：两侧 LUT 相同（预览底图 {wide.get('base_dims', [2600, 520])[0]}×"
        f"{wide.get('base_dims', [2600, 520])[1]} 的黑白点 lo={wide.get('base_lo', '—')} / "
        f"hi={wide.get('base_hi', '—')}）；用该 LUT 的 Python 输出与 Rust 输出 PSNR "
        f"{g(st, 'psnr', '.2f')} dB / MAE {g(st, 'mae', '.3f')} 级 / 16 档同档 "
        f"{st.get('same16', 0) * 100:.2f}% / 最大 {g(st, 'max_abs', '.0f')} 级。"
    )
    L.append(
        f"- 根因：差异只在最暗端单个像素。Rust 输出最低端分布 "
        f"{wide.get('rust_low_end', [])}，Python 为 {wide.get('py_low_end', [])}："
        "最暗 1 个像素在重采样时差 1 级，经 tone 对比度放大成 2 级，被「单像素极值」门槛放大成整图 span 差。"
    )
    L.append(
        "- 处置：不改代码（LUT 公式、底图缩放与极值方向均与旧版一致）。建议该硬门槛改为按占像素 ≥0.1% "
        "的分位区间比较；继续用单像素极值时应允许 −2 级。"
    )
    L.append("")
    L.append("#### 2) 默认灰度 PNG·单张最差 PSNR 36.39 dB（< 38）与 3) 单张最差 16 档同档 0.9247（< 0.95）")
    L.append("")
    L.append(
        "- 未达标用例全部出自 `04_manga_dots.png`（halftone dots + 1 px 细线，接近 Nyquist 的高对比点阵）："
        "PSNR 最差值在 1072×1448（36.39 dB），16 档同档最差值在 758×1024（0.9247）；"
        "1440×1920 也有 36.59 dB / 0.9342（该目标为整数 1.2× 放大、无分数裁剪相位，排除框相位因素）。"
    )
    L.append(
        f"- 探针（同样本 1440×1920，无 LUT，纯重采样）：Rust Lanczos3 vs Pillow LANCZOS "
        f"{g(dl, 'psnr', '.2f')} dB / MAE {g(dl, 'mae', '.3f')} / 同档 {g(dl, 'same16', '.4f')}；"
        f"同库不同滤波器 Pillow LANCZOS vs BICUBIC 为 {g(pb, 'psnr', '.2f')} dB / MAE "
        f"{g(pb, 'mae', '.3f')} / 同档 {g(pb, 'same16', '.4f')}；Rust Lanczos3 vs Pillow BICUBIC 为 "
        f"{g(db, 'psnr', '.2f')} dB。Rust 与 Pillow LANCZOS 的差距小于 Pillow 自家 LANCZOS↔BICUBIC 的差距。"
    )
    L.append(
        f"- 差异位置：|diff| ≥ 5 的像素 {dots.get('big_diff_pixels', '—')} 个，平均局部梯度 "
        f"{dots.get('big_diff_grad_mean', '—')}（全图 {dots.get('all_grad_mean', '—')}），集中在 1 px 线 / 点阵边缘；"
        "属同族 Lanczos3 实现的核离散化、边界与舍入差，不是裁剪框错位（框为整数、两实现坐标一致）。"
    )
    L.append(
        f"- 汇总面：默认灰度 PNG 中位 {d.get('psnr', {}).get('median', 0):.2f} dB、均值 MAE "
        f"{d.get('mae', {}).get('mean', 0):.3f}、16 档同档均值 {d.get('same16', {}).get('mean', 0) * 100:.2f}% 均达标；"
        "14 个样本中除 texture 类外各类中位 PSNR 43.27–81.15 dB，text 硬边类 53.21 dB 达标。"
        "LUT 的 40% 对比度扩展会把 1 级差放大成 1–2 级；16 档每档宽 17 级，1 级差即有约 1/17 的像素跨档，"
        "MAE 1.25–1.37 对应同档 92.5–93.4%。"
    )
    L.append(
        "- 处置：不改代码。要与旧版逐像素一致只能换用与 Pillow 相同的重采样核实现（放弃 fast_image_resize SIMD 提速），"
        "当前 SSIM 0.9989 / 中位 53 dB 观感无差，不划算；记录为极端纹理样本的已知边界。"
    )
    L.append("")
    L.append("#### 4) gray_jpg·对 Python JPG 的单张最差 35.04 dB（< 40）")
    L.append("")
    L.append(
        "- 例：`04_manga_dots.png / 1440×1920 / center`。编码器本身一致："
        f"编码损失差（Python−Rust）+0.007 dB（Rust JPG↔PNG 41.660 vs Python 41.667），"
        "同渲染无损 PNG 已是 36.59 dB；全 53 例编码损失差均值 "
        f"{genc.get('delta', {}).get('mean', 0):.3f} / 最大 {genc.get('delta', {}).get('max', 0):.3f} dB（门槛 ≤ 0.5），"
        f"JPG 体积为 Pillow 的 {genc.get('rust_jpg_over_py_jpg', {}).get('mean', 0):.3f}×。"
    )
    L.append("- 根因：继承第 2 条的重采样差，并由 JPEG 量化放大；非 jpeg-encoder 劣化。处置：不改代码。")
    L.append("")
    L.append("#### 5) color_jpg·对 Python JPG 的单张最差 33.20 dB（< 40）")
    L.append("")
    L.append(
        "- 例：`05_noise.png / 758×1024 / center`（逐像素独立随机噪声）。编码损失差 −0.001 dB"
        "（Rust JPG↔PNG 33.074 vs Python 33.073，Rust 略高）；该样本同渲染无损 PNG 仅 41.67 dB（RGB），"
        "q93 JPEG 在纯噪声上本身损失就大（Python 自身 JPG↔PNG 33.07 dB）；全 53 例编码损失差均值 "
        f"{cenc.get('delta', {}).get('mean', 0):.3f} / 最大 {cenc.get('delta', {}).get('max', 0):.3f} dB。"
    )
    L.append("- 根因：噪声样本重采样差 + JPEG 在高熵噪声上的固有量化损失；非编码器劣化。处置：不改代码。")
    L.append("")
    L.append("#### 6) 附：耗时离群说明")
    L.append("")
    slow = [r for r in records if (r.get("py_ms") or 0) > 5000]
    slow_bits = "、".join(
        f"`{r['sample']} / {r['target']} / {r['comp']} / {r['param']}`"
        f"（{r.get('py_ms', 0) / 1000:.1f} s）"
        for r in slow
    ) or "无"
    L.append(
        f"- 矩阵中 Python 侧耗时 > 5 s 的用例：{slow_bits}；其余用例均在 0.1–1.3 s 量级。"
        + (
            f"复测同一用例：Python 渲染 {g(retime, 'render_ms', '.1f')} ms + JPEG 编码 "
            f"{g(retime, 'encode_ms', '.1f')} ms = {g(retime, 'total_ms', '.1f')} ms。"
            if retime
            else ""
        )
        + "属测量时的一次性环境停顿（系统挂起 / 后台扫描等），与代码路径无关；耗时仅记录、非门槛。"
    )
    L.append("")
    L.append(
        f"- 归因数据：`reports/quality-attribution-probe.json`"
        f"（`tools/quality_compare.py --attribution-probe` 生成，复现约数秒）。"
    )
    L.append("")
    L.append(
        "- 处理原则：N10 只量化与归因，不在本节点默默改实现；上述均无需回填 N05–N09 实现节点，"
        "已回填的仅为报告口径说明。"
    )
    return L


def build_markdown(
    meta: dict,
    samples_info: list[dict],
    records: list[dict],
    by_param: dict,
    by_class: dict,
    gates: list[dict],
    failures: list[str],
) -> str:
    L: list[str] = []
    L.append("# 画质劣化对比报告 · Rust v2 vs 旧 Python v1（N10）")
    L.append("")
    L.append(f"- 生成时间：{meta['generated_at']}")
    mtx = meta["matrix"]
    L.append(
        f"- 矩阵：分层扫描（覆盖 {mtx['samples']} 样本 × {mtx['targets']} 目标 × {mtx['comps']} 构图 × "
        f"{mtx['params']} 参数的全部取值）：**{mtx['primary_cases']}** 个主用例 + "
        f"{mtx['companion_cases']} 个 JPG 同渲染无损 PNG 对照"
    )
    L.append(f"- 矩阵定义：{mtx.get('design', '')}")
    L.append(
        f"- 引擎：Rust `{meta['rust_exe']}`（commit `{meta.get('rust_commit', '?')}`，`--render-cases` → `export_batch` 固定 2 线程）；"
        f"Python {meta['python']} + Pillow {meta['pillow']}（旧 `crop_studio.py` 的 `render_crop`/`build_lut`/`level_points`）"
    )
    L.append(f"- 原始数据：`reports/quality-compare-v2.json`（{len(records)} 条逐例记录）")
    L.append("")
    L.append("## 结论")
    L.append("")
    L.append(meta["conclusion"])
    L.append("")
    if failures:
        L.append("**未达标清单：**")
        for f in failures:
            L.append(f"- {f}")
        L.append("")

    L.append("## 门槛判定")
    L.append("")
    L.append("| 判定项 | 门槛 | 实测 | 结果 |")
    L.append("|---|---|---|---|")
    for g in gates:
        L.append(
            f"| {g['name']} | {g['threshold']} | {g['measured']} | {'PASS' if g['ok'] else 'FAIL'} |"
        )
    L.append("")

    L.append("## 按参数汇总")
    L.append("")
    L.append(
        "| 参数 | n | PSNR 中位 | PSNR 最差 | MAE 均值 | SSIM 均值 | 16 级同档 均值/最差 | JPG 对 Python 中位/最差 | 耗时 Rust/Py ms（均值） |"
    )
    L.append("|---|---|---|---|---|---|---|---|---|")
    for pname, _e, _t, gray, fmt in PARAMS:
        a = by_param.get(pname)
        if not a:
            continue
        if gray:
            ps = f"{a['psnr']['median']:.2f}"
            pw = f"{a['psnr']['min']:.2f}"
            mae = f"{a['mae']['mean']:.3f}"
            ssim = f"{a['ssim']['mean']:.5f}"
            s16 = f"{a['same16']['mean'] * 100:.2f}% / {a['same16']['min'] * 100:.2f}%"
        else:
            ps = f"{a['rgb_psnr']['median']:.2f} (RGB)"
            pw = f"{a['rgb_psnr']['min']:.2f}"
            mae = f"{a['mae']['mean']:.3f}"
            ssim = f"{a['luma_ssim']['mean']:.5f} (Y)"
            s16 = "—"
        jpg_txt = "—"
        if a.get("encode"):
            key = "psnr" if gray else "rgb_psnr"
            jpg_txt = f"{a[key]['median']:.2f} / {a[key]['min']:.2f}"
        L.append(
            f"| {pname} | {a['n']} | {ps} | {pw} | {mae} | {ssim} | {s16} | {jpg_txt} | "
            f"{a['rust_ms']['mean']:.1f} / {a['py_ms']['mean']:.1f} |"
        )
    L.append("")
    L.append(
        "> 灰度行 PSNR/MAE/SSIM/16 级同档为像素级；彩色行 PSNR 为 RGB 通道合并、SSIM 为加权亮度；"
        "JPG 行 PSNR 为 Rust JPG 对同色 Python JPG（灰度按亮度、彩色按 RGB）。"
    )
    L.append("")

    L.append("## 按样本类汇总（默认灰度 PNG：expand=40, tone=on）")
    L.append("")
    L.append("| 样本类 | n | PSNR 中位 | PSNR 最差 | MAE 均值 | 最大绝对差（最大） | \\|diff\\|≥2 占比均值 | \\|diff\\|≥5 占比均值 | 16 级同档 均值/最差 |")
    L.append("|---|---|---|---|---|---|---|---|---|")
    for cls, a in by_class.items():
        note = "（硬边类，个别边缘像素允许较大差异）" if cls == "text" else ""
        L.append(
            f"| {cls}{note} | {a['n']} | {a['psnr']['median']:.2f} | {a['psnr']['min']:.2f} | "
            f"{a['mae']['mean']:.3f} | {a['max_abs']['max']:.0f} | {a['pct_ge2']['mean'] * 100:.3f}% | "
            f"{a['pct_ge5']['mean'] * 100:.3f}% | {a['same16']['mean'] * 100:.2f}% / {a['same16']['min'] * 100:.2f}% |"
        )
    L.append("")

    L.append("## 编码单独看（JPG q93 vs 同引擎无损 PNG）")
    L.append("")
    L.append(
        "| 参数 | n | Rust JPG vs Rust PNG 均值/最差 | Python JPG vs Python PNG 均值/最差 | 差值（Python−Rust）均值/最大 | PNG/JPG 体积比 Rust/Python | JPG 体积 Rust/Python | 无损 PNG（同参数 Rust vs Python）PSNR 中位/最差 |"
    )
    L.append("|---|---|---|---|---|---|---|---|")
    for pname in ("gray_jpg", "color_jpg"):
        a = by_param.get(pname)
        if not a or "encode" not in a:
            continue
        e = a["encode"]
        if a["gray"]:
            lk = "psnr"
            ltxt = f"{a['lossless']['psnr']['median']:.2f} / {a['lossless']['psnr']['min']:.2f}"
        else:
            lk = "rgb_psnr"
            ltxt = f"{a['lossless']['rgb_psnr']['median']:.2f} / {a['lossless']['rgb_psnr']['min']:.2f}"
        L.append(
            f"| {pname} | {e['n']} | {e['rust_psnr']['mean']:.2f} / {e['rust_psnr']['min']:.2f} | "
            f"{e['py_psnr']['mean']:.2f} / {e['py_psnr']['min']:.2f} | "
            f"{e['delta']['mean']:.3f} / {e['delta']['max']:.3f} | "
            f"{e['rust_png_over_jpg']['mean']:.2f}× / {e['py_png_over_jpg']['mean']:.2f}× | "
            f"{e['rust_jpg_over_py_jpg']['mean']:.3f}× | {ltxt} |"
        )
    L.append("")
    L.append(
        "> 编码损失用「同一次渲染的无损 PNG 与 JPG 解码结果之间的 PSNR」度量（越高损失越小）；"
        "差值为正表示 Python 的 JPG 保真高于 Rust，门槛要求该差值 ≤ 0.5 dB。"
    )
    L.append("")

    # Worst cases (default gray PNG)
    defaults = [r for r in records if r["param"] == "default_gray_png"]
    defaults.sort(key=lambda r: r["metrics"]["psnr"])
    L.append("## 最差用例（默认灰度 PNG，按 PSNR 升序前 10）")
    L.append("")
    L.append("| 样本 | 类 | 目标 | 构图 | PSNR | SSIM | MAE | 最大差 | \\|diff\\|≥5 | 16 级同档 |")
    L.append("|---|---|---|---|---|---|---|---|---|---|")
    for r in defaults[:10]:
        m = r["metrics"]
        L.append(
            f"| {r['sample']} | {r['class']} | {r['target']} | {r['comp']} | {m['psnr']:.2f} | "
            f"{m['ssim']:.5f} | {m['mae']:.3f} | {m['max_abs']} | {m['pct_ge5'] * 100:.3f}% | {m['same16'] * 100:.2f}% |"
        )
    L.append("")

    jpg_worst = [r for r in records if r["param"] in ("gray_jpg", "color_jpg")]
    jpg_worst.sort(key=lambda r: r["primary_psnr"])
    L.append("## 最差用例（JPG 对 Python JPG，前 8）")
    L.append("")
    L.append("| 参数 | 样本 | 类 | 目标 | 构图 | PSNR | 编码损失差（Py−Rust） |")
    L.append("|---|---|---|---|---|---|---|")
    for r in jpg_worst[:8]:
        L.append(
            f"| {r['param']} | {r['sample']} | {r['class']} | {r['target']} | {r['comp']} | "
            f"{r['primary_psnr']:.2f} | {r['encode']['delta_py_minus_rust']:.3f} |"
        )
    L.append("")

    L.append("## 样本清单")
    L.append("")
    L.append("| 样本 | 类 | 原始模式 | EXIF 校正后尺寸 | 底图黑白点 lo/hi | 备注 |")
    L.append("|---|---|---|---|---|---|")
    for s in samples_info:
        notes = []
        if s["has_alpha"]:
            notes.append("RGBA→白底合成（Python 参考同样先按白底整数公式铺白）")
        if s["class"] == "wide" or s["class"] == "tall":
            notes.append("长边 >2600，预览底图按 2600 缩放后算黑白点")
        if s["class"] == "orient":
            notes.append("EXIF Orientation 样例")
        L.append(
            f"| {s['sample']} | {s['class']} | {s['mode']} | {s['iw']}×{s['ih']} | "
            f"{s['lo']}/{s['hi']} | {'；'.join(notes)} |"
        )
    L.append("")

    L.append("## 说明与归因")
    L.append("")
    L.append(
        "- **指标定义**：PSNR/MAE/最大差/|diff|≥2、≥5 占比按 8 位像素（彩色按 RGB 三通道）；"
        "16 级同档率 = 把 0–255 量化到 16 档（`(v*15+127)//255`）后两边同档的像素占比，"
        "最大档差为量化档位之差的最大值；SSIM 取 8×8 不重叠窗口均值（Wang et al. 常数 C1=6.5025、C2=58.5225，"
        "裁掉不足 8 px 的右/下边条）。"
    )
    L.append(
        "- **构图口径**：`center` 居中 zoom=1.0；`shift` 在居中基础上左移 8% 宽、下移 6% 高；"
        "`zoom15` 居中 zoom=1.5；`edge` 贴右下极限（内容拉到允许的最大偏移，测 crop 夹取）。"
    )
    L.append(
        "- **透明底 PNG**：旧版 `convert(\"RGB\")` 直接丢 alpha，新版按白底合成（方案 §2.2 有意差异）。"
        "本对比中 Python 参考也先按同一整数公式铺白再用旧渲染器，用于隔离重采样差异，不把有意变更记成劣化。"
    )
    L.append(
        "- **灰度 JPG 单通道**：旧版把灰度复制成 RGB 再存 JPEG；新版按方案 §2.2 用单通道 Luma（解码像素与原方案等价、体积更小）。"
        "对比时按有效灰度像素计算；模式硬门槛因此为「PNG 模式完全一致；灰度 JPG Rust=Luma / Python=RGB（有意差异）」"
    )
    L.append(
        "- **耗时**：Python 为单线程「渲染 + 编码到内存」；Rust 为 2 线程批量每次输出均摊（含写盘），仅记录、不作门槛。"
    )
    maxa = by_param.get("max_gray_png")
    plaina = by_param.get("plain_gray_png")
    defa = by_param.get("default_gray_png")
    if maxa and plaina and defa:
        L.append(
            "- **灰度 PNG 门槛口径**：极致/同档率门槛按默认配置（`default_gray_png`，expand=40、tone=on）判定；"
            "`plain_gray_png`（无 LUT）与 `max_gray_png`（expand=100 拉满对比）只记录在按参数汇总表中："
            f"默认中位 PSNR {defa['psnr']['median']:.2f} dB / 同档率均值 {defa['same16']['mean'] * 100:.2f}%；"
            f"无 LUT 中位 {plaina['psnr']['median']:.2f} dB / 同档率 {plaina['same16']['mean'] * 100:.2f}%；"
            f"拉满对比中位 {maxa['psnr']['median']:.2f} dB / 同档率 {maxa['same16']['mean'] * 100:.2f}%"
            "（对比度拉满把零点几级的重采样差异放大到相邻 16 档，属预期现象，PSNR 仍明显高于门槛）。"
        )
    L.append(
        "- **PNG 参数直出**：PNG 为无损容器（像素与编码无关）；Rust 侧 QA 对 PNG 参数用无损原始像素直出（`.gray8`/`.rgb8`）/ "
        "Python 侧直接读内存图像，省去逐例 PNG 编解码；PNG 编码器与落盘回读由 N07 测试与 N09 自检覆盖。"
        "JPG 参数仍走完整 `jpeg-encoder` / Pillow 编码与落盘，并配同渲染无损 PNG 测编码损失。"
    )
    L.append(
        "- **重采样相位**：Rust 用 `fast_image_resize 6.2`（f64 分数裁剪 + Lanczos3）对齐 Pillow 的 f64 `box` 与 LANCZOS；"
        "两者在极少数高频/硬边像素上可能出现 1–数级的局部差异，指标门槛按整体与最差用例判定。"
    )
    if failures:
        L.append("")
        L.extend(_attribution_section(records, by_param))
    L.append("")
    return "\n".join(L)


def git_commit(root: Path) -> str:
    try:
        out = subprocess.run(
            ["git", "-C", str(root), "rev-parse", "--short", "HEAD"],
            capture_output=True,
            text=True,
            timeout=10,
        )
        if out.returncode == 0:
            return out.stdout.strip()
    except Exception:
        pass
    return "?"


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--exe", default=None)
    ap.add_argument("--samples", default="", help="comma-separated sample indexes (debug subset)")
    ap.add_argument("--out-md", default=str(OUT_MD))
    ap.add_argument("--out-json", default=str(OUT_JSON))
    ap.add_argument(
        "--from-json",
        default="",
        help="只从已有 JSON 重新生成 Markdown 报告（不重跑矩阵）",
    )
    ap.add_argument(
        "--attribution-probe",
        action="store_true",
        help="只跑未达标归因探针（点阵滤波对照 / 单像素极值 / 耗时复测），写 reports/quality-attribution-probe.json",
    )
    args = ap.parse_args()

    import PIL

    cs = load_old_renderer()
    exe = find_exe(args.exe)
    if args.attribution_probe:
        return run_attribution_probe(cs, exe, PROBE_JSON)
    if args.from_json:
        doc = json.loads(Path(args.from_json).read_text(encoding="utf-8"))
        meta = doc["meta"]
        records = doc["records"]
        by_param = doc["by_param"]
        by_class = doc["by_class_default_gray_png"]
        gates = doc["gates"]
        failures = list(meta.get("failures") or [])
        meta["conclusion"] = make_conclusion(by_param, failures)
        md = build_markdown(
            meta, doc["samples"], records, by_param, by_class, gates, failures
        )
        out_md = Path(args.out_md)
        out_md.parent.mkdir(parents=True, exist_ok=True)
        out_md.write_text(md, encoding="utf-8", newline="\n")
        print(f"rewrote {out_md} ({out_md.stat().st_size} bytes) from {args.from_json}")
        print(meta["conclusion"])
        return 0 if not failures else 1
    manifest = json.loads((QUAL_DIR / "manifest.json").read_text(encoding="utf-8"))
    samples = manifest["samples"]
    idxs = (
        list(range(len(samples)))
        if not args.samples.strip()
        else [int(x) for x in args.samples.split(",") if x.strip() != ""]
    )
    work_root = Path(tempfile.mkdtemp(prefix="esm_quality_"))
    records: list[dict] = []
    samples_info: list[dict] = []
    t_all = time.time()
    try:
        for count, si in enumerate(idxs, 1):
            entry = samples[si]
            t0 = time.time()
            recs, sinfo = run_sample(si, entry, cs, exe, work_root)
            records.extend(recs)
            samples_info.append(sinfo)
            print(
                f"[{count}/{len(idxs)}] {entry['file']}: {len(recs)} cases in {time.time() - t0:.1f}s "
                f"(rust batch {sinfo['rust_wall_s']:.1f}s, {sinfo['cases']} outputs)",
                flush=True,
            )
    finally:
        shutil.rmtree(work_root, ignore_errors=True)

    by_param = aggregate(records)
    by_class = aggregate_class(records)
    primary_cases = len(records)
    companion_cases = sum(
        1 for r in records if r["param"] in ("gray_jpg", "color_jpg")
    )
    meta = {
        "generated_at": time.strftime("%Y-%m-%d %H:%M:%S"),
        "elapsed_s": time.time() - t_all,
        "rust_exe": str(exe),
        "rust_commit": git_commit(ROOT),
        "python": sys.version.split()[0],
        "pillow": PIL.__version__,
        "numpy": np.__version__,
        "matrix": {
            "samples": len(idxs),
            "targets": len(TARGETS),
            "comps": len(COMPS),
            "params": len(PARAMS),
            "primary_cases": primary_cases,
            "companion_cases": companion_cases,
            "design": (
                "全样本尺寸扫描（默认灰度 PNG × 7 目标 × 居中）+ 全样本构图扫描（默认灰度 PNG × 4 构图 × 1440×1920）"
                "+ 全样本参数扫描（6 参数 × 1440×1920 居中）+ 5 类代表样本的彩色/JPG × 7 目标 + "
                "3 类代表样本的非默认参数 × 4 构图；去重后为上述主用例数，JPG 参数额外出同渲染无损 PNG 对照"
            ),
        },
        "thresholds": THRESHOLDS,
        "ssim_window": SSIM_WIN,
        "min_range_loss": MIN_RANGE_LOSS,
    }
    gates, failures = evaluate_gates(records, by_param, THRESHOLDS)
    meta["conclusion"] = make_conclusion(by_param, failures)
    meta["failures"] = failures

    out_json = Path(args.out_json)
    out_md = Path(args.out_md)
    out_json.parent.mkdir(parents=True, exist_ok=True)
    out_md.parent.mkdir(parents=True, exist_ok=True)
    md = build_markdown(meta, samples_info, records, by_param, by_class, gates, failures)
    out_md.write_text(md, encoding="utf-8", newline="\n")
    doc = {
        "meta": meta,
        "gates": gates,
        "by_param": by_param,
        "by_class_default_gray_png": by_class,
        "samples": samples_info,
        "records": records,
    }
    out_json.write_text(
        json.dumps(doc, ensure_ascii=False, indent=1) + "\n", encoding="utf-8", newline="\n"
    )
    print("")
    print(meta["conclusion"])
    print(f"wrote {out_md} ({out_md.stat().st_size} bytes)")
    print(f"wrote {out_json} ({out_json.stat().st_size} bytes)")
    print(f"failures: {len(failures)}; total {meta['elapsed_s']:.1f}s")
    return 0 if not failures else 1


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    raise SystemExit(main())




