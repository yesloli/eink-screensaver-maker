# -*- coding: utf-8 -*-
"""真实壁纸画质对比（N10 延伸）：用户提供的 8 张插画在 Rust v2 与旧 Python v1 下的差异。

用法：
    python tools/quality_real_wallpapers.py
输出：
    reports/quality-real-wallpapers.md / .json
    reports/quality-visual-check-real.png（最差用例的 4× 局部并排目检图）
"""
from __future__ import annotations

import io
import json
import math
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageOps

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
import quality_compare as qc  # noqa: E402

OUT_MD = ROOT / "reports" / "quality-real-wallpapers.md"
OUT_JSON = ROOT / "reports" / "quality-real-wallpapers.json"
OUT_VIS = ROOT / "reports" / "quality-visual-check-real.png"

BASE = r"E:/参考素材.library/images"
WALLPAPERS = [
    ("pink_bath", BASE + r"\MXLTUCD57GAPR.info\S7H4P$THJ`ISF(5W(4LJW.png"),
    ("claw_machine", BASE + r"\MXLTV4L2RMVSH.info\[S7O_~}GUJ29SB@L7`R$M5D_tmb.jpg"),
    ("santa_fox", BASE + r"\MXX2N748CDOJS.info\4035)Y$8)HQLG9BQ6B~R`BF.jpg"),
    ("night_city", BASE + r"\MOLL38PXTHNKW.info\QQ图片20260426233421.jpg"),
    ("sakura", BASE + r"\MO31YACR5678N.info\QQ图片20260417230249.jpg"),
    ("peach", BASE + r"\MNG6X22X89RRW.info\QQ图片20260401225229.png"),
    ("pink_armor", BASE + r"\MMI2J9T1GZ5UR.info\QQ图片20260226183549.jpg"),
    ("rabbit_girl", BASE + r"\MLZE7TQ3E2DBN.info\QQ图片20260220001216.jpg"),
]
EXTRA = [("color_png", False, "png"), ("gray_jpg", True, "jpg"), ("color_jpg", False, "jpg")]
EXTRA_TARGET = ("1440x1920", 1440, 1920)


def run_rust(exe: Path, cases: list[dict], work: Path) -> None:
    spec = work / "spec.json"
    spec.write_text(json.dumps(cases, ensure_ascii=False), encoding="utf-8")
    r = subprocess.run(
        [str(exe), "--render-cases", str(spec)], capture_output=True, text=True, timeout=3600
    )
    if r.returncode != 0:
        raise SystemExit(f"rust render-cases failed rc={r.returncode}: {r.stderr[:400]}")


def main() -> int:
    cs = qc.load_old_renderer()
    exe = qc.find_exe(None)
    work = Path(tempfile.mkdtemp(prefix="esm_realwp_"))
    t_all = time.time()
    try:
        images = []
        cases = []
        meta_img = []
        for i, (tag, src) in enumerate(WALLPAPERS):
            p = Path(src)
            if not p.is_file():
                raise SystemExit(f"missing wallpaper: {src}")
            im = ImageOps.exif_transpose(Image.open(p))
            mode = im.mode
            if im.mode not in ("RGB", "L"):
                raise SystemExit(f"unexpected mode {mode} for {src}")
            im = im.convert("RGB")
            iw, ih = im.size
            base = qc.build_base(im, 2600)
            lo, hi = cs.level_points(base)
            lut = cs.build_lut(lo, hi, 40, True)
            images.append(
                {"tag": tag, "path": str(p), "iw": iw, "ih": ih, "mode": mode,
                 "lo": int(lo), "hi": int(hi), "lut": lut, "name": p.name}
            )
            meta_img.append({"tag": tag, "file": p.name, "size": [iw, ih], "mode": mode,
                             "lo": int(lo), "hi": int(hi)})
            for ti, (tname, ow, oh) in enumerate(qc.TARGETS):
                z, tx, ty = qc.composition_values("center", iw, ih, ow, oh, cs)
                cid = f"{tag}_t{ti}_gray"
                cases.append(dict(id=cid, source=str(p), out_dir=str(work), ow=ow, oh=oh,
                                  zoom=z, tx=tx, ty=ty, expand=40, tone=True, gray=True,
                                  fmt="png", _tag=tag, _param="default_gray_png", _tname=tname))
            _, ow, oh = EXTRA_TARGET
            z, tx, ty = qc.composition_values("center", iw, ih, ow, oh, cs)
            for pname, gray, fmt in EXTRA:
                cid = f"{tag}_{pname}"
                cases.append(dict(id=cid, source=str(p), out_dir=str(work), ow=ow, oh=oh,
                                  zoom=z, tx=tx, ty=ty, expand=40, tone=True, gray=gray,
                                  fmt=fmt, _tag=tag, _param=pname, _tname="1440x1920"))

        spec_cases = [{k: v for k, v in c.items() if not k.startswith("_")} for c in cases]
        t_rust = time.time()
        run_rust(exe, spec_cases, work)
        rust_wall = time.time() - t_rust
        print(f"rust rendered {len(cases)} cases in {rust_wall:.1f}s", flush=True)

        img_by_tag = {im["tag"]: im for im in images}
        records = []
        lossless_arrays: dict[tuple[str, str], np.ndarray] = {}
        for ci, c in enumerate(cases):
            tag = c["_tag"]
            im = img_by_tag[tag]
            ow, oh = c["ow"], c["oh"]
            pyimg = cs.render_crop(
                im["path"], im["iw"], im["ih"], ow, oh, c["zoom"], c["tx"], c["ty"],
                im["lut"], c["gray"],
            )
            ext = "png" if c["fmt"] == "png" else "jpg"
            rust_path = work / f"{c['id']}_{ow}x{oh}.{ext}"
            rec = {"tag": tag, "file": im["name"], "target": c["_tname"], "ow": ow, "oh": oh,
                   "param": c["_param"], "gray": c["gray"], "fmt": c["fmt"]}
            if c["_param"] == "default_gray_png":
                rarr = qc.image_gray(Image.open(rust_path), True)
                parr = np.asarray(pyimg, dtype=np.uint8)
                rec["metrics"] = qc.gray_metrics(rarr, parr)
                if c["_tname"] == "1440x1920":
                    lossless_arrays[(tag, "gray")] = (rarr, parr)
            elif c["_param"] == "color_png":
                rarr = qc.image_gray(Image.open(rust_path), False)
                parr = np.asarray(pyimg.convert("RGB"), dtype=np.uint8)
                rec["metrics"] = qc.color_metrics(rarr, parr)
                lossless_arrays[(tag, "color")] = (rarr, parr)
            else:
                buf = io.BytesIO()
                pyimg.convert("RGB").save(buf, "JPEG", quality=93, subsampling=0)
                py_bytes = buf.getvalue()
                pyjpg = Image.open(io.BytesIO(py_bytes))
                pyjpg.load()
                want_gray = c["gray"]
                rarr = qc.image_gray(Image.open(rust_path), want_gray)
                parr = qc.image_gray(pyjpg, want_gray)
                if want_gray:
                    rec["metrics"] = qc.gray_metrics(rarr, parr)
                else:
                    rec["metrics"] = qc.color_metrics(rarr, parr)
                rl, pl = lossless_arrays[(tag, "gray" if want_gray else "color")]
                loss_r = qc.array_psnr(rarr, rl)
                loss_p = qc.array_psnr(parr, pl)
                size_r = rust_path.stat().st_size
                rec["encode"] = {
                    "rust_jpg_vs_png_psnr": loss_r,
                    "py_jpg_vs_png_psnr": loss_p,
                    "delta_py_minus_rust": loss_p - loss_r,
                    "rust_jpg_bytes": size_r,
                    "py_jpg_bytes": len(py_bytes),
                    "rust_jpg_over_py_jpg": size_r / max(1, len(py_bytes)),
                }
            records.append(rec)
    finally:
        shutil.rmtree(work, ignore_errors=True)

    meta = {
        "generated_at": time.strftime("%Y-%m-%d %H:%M:%S"),
        "elapsed_s": round(time.time() - t_all, 1),
        "rust_render_s": round(rust_wall, 1),
        "rust_exe": str(exe),
        "rust_commit": qc.git_commit(ROOT),
        "python": sys.version.split()[0],
        "pillow": Image.__version__,
        "images": meta_img,
        "params": "默认 expand=40, tone=on；灰度 PNG 测 7 个目标尺寸（居中），彩色 PNG / 灰度 JPG / 彩色 JPG 测 1440x1920",
        "tags": [t for t, _ in WALLPAPERS],
    }
    write_reports(cs, meta, records)
    return 0


def write_reports(cs, meta: dict, records: list[dict]) -> None:
    tags = meta["tags"]
    tag_names = {t["tag"]: t["file"] for t in meta["images"]}
    gray = [r for r in records if r["param"] == "default_gray_png"]

    def by_tag(rows):
        d = {}
        for r in rows:
            d.setdefault(r["tag"], []).append(r)
        return d

    gtag = by_tag(gray)
    lines = []
    lines.append("# 画质对比 · 真实壁纸 8 张（Rust v2 vs 旧 Python v1）")
    lines.append("")
    lines.append(f"- 生成时间：{meta['generated_at']}（总耗时 {meta['elapsed_s']} s，其中 Rust 批量渲染 {meta['rust_render_s']} s）")
    lines.append(f"- 引擎：Rust `{meta['rust_exe']}`（commit `{meta['rust_commit']}`） vs Python {meta['python']} + Pillow {meta['pillow']}（旧 `crop_studio.py`）")
    lines.append("- 口径：8 张真实插画；默认参数 `expand=40, tone=on`（灰度 + 轻微对比）；灰度 PNG 测 7 个目标尺寸（居中构图），另在 1440×1920 测彩色 PNG / 灰度 JPG(q93 单通道) / 彩色 JPG(q93 4:4:4)。")
    lines.append("")
    # summary
    ps = [r["metrics"]["psnr"] for r in gray]
    maes = [r["metrics"]["mae"] for r in gray]
    s16 = [r["metrics"]["same16"] for r in gray]
    ssims = [r["metrics"]["ssim"] for r in gray]
    lines.append("## 结论")
    lines.append("")
    lines.append(
        f"真实插画（柔和渐变 + 抗锯齿线稿 + 少量高光）上，默认灰度 PNG 56 例：PSNR 中位 **{sorted(ps)[len(ps)//2]:.2f} dB** / 最差 **{min(ps):.2f} dB**，"
        f"MAE 平均 **{sum(maes)/len(maes):.3f} 级** / 最大 {max(maes):.3f} 级，SSIM 平均 **{sum(ssims)/len(ssims):.5f}**（最差 {min(ssims):.5f}），"
        f"16 级同档率平均 **{sum(s16)/len(s16)*100:.2f}%** / 最差 {min(s16)*100:.2f}%。与旧版相比肉眼看不出差异。"
    )
    lines.append("")
    lines.append("## 按图片汇总（默认灰度 PNG，7 个目标）")
    lines.append("")
    lines.append("| 图片 | 源尺寸 | 黑白点 lo/hi | PSNR 中位 | PSNR 最差 | MAE 均值 | SSIM 均值 | 16 档同档 均值/最差 |")
    lines.append("|---|---|---|---|---|---|---|---|")
    for t in tags:
        rows = gtag[t]
        p_ = sorted(r["metrics"]["psnr"] for r in rows)
        med = p_[len(p_) // 2]
        worst = min(p_)
        mae = sum(r["metrics"]["mae"] for r in rows) / len(rows)
        ssim = sum(r["metrics"]["ssim"] for r in rows) / len(rows)
        s16a = sum(r["metrics"]["same16"] for r in rows) / len(rows)
        s16w = min(r["metrics"]["same16"] for r in rows)
        info = next(i for i in meta["images"] if i["tag"] == t)
        lines.append(f"| {t} | {info['size'][0]}×{info['size'][1]} | {info['lo']}/{info['hi']} | {med:.2f} | {worst:.2f} | {mae:.3f} | {ssim:.5f} | {s16a*100:.2f}% / {s16w*100:.2f}% |")
    lines.append("")
    # per target table
    lines.append("## 按目标尺寸汇总（默认灰度 PNG，8 张图片）")
    lines.append("")
    lines.append("| 目标 | PSNR 中位 | PSNR 最差 | MAE 均值 | 16 档同档 均值/最差 |")
    lines.append("|---|---|---|---|---|")
    for tname, _, _ in qc.TARGETS:
        rows = [r for r in gray if r["target"] == tname]
        p_ = sorted(r["metrics"]["psnr"] for r in rows)
        lines.append(
            f"| {tname} | {p_[len(p_)//2]:.2f} | {min(p_):.2f} | {sum(r['metrics']['mae'] for r in rows)/len(rows):.3f} | "
            f"{sum(r['metrics']['same16'] for r in rows)/len(rows)*100:.2f}% / {min(r['metrics']['same16'] for r in rows)*100:.2f}% |"
        )
    lines.append("")
    # extra params
    lines.append("## 彩色 PNG / JPG（1440×1920 居中）")
    lines.append("")
    lines.append("| 图片 | 彩色 PNG RGB PSNR | 彩色 PNG 亮度 PSNR | 灰度 JPG vs Python JPG | 彩色 JPG vs Python JPG (RGB) | 灰度编码损失差 | 彩色编码损失差 |")
    lines.append("|---|---|---|---|---|---|---|")
    for t in tags:
        cp = next(r for r in records if r["tag"] == t and r["param"] == "color_png")
        gj = next(r for r in records if r["tag"] == t and r["param"] == "gray_jpg")
        cj = next(r for r in records if r["tag"] == t and r["param"] == "color_jpg")
        lines.append(
            f"| {t} | {cp['metrics']['rgb_psnr']:.2f} | {cp['metrics']['luma_psnr']:.2f} | "
            f"{gj['metrics']['psnr']:.2f} | {cj['metrics']['rgb_psnr']:.2f} | "
            f"{gj['encode']['delta_py_minus_rust']:+.3f} | {cj['encode']['delta_py_minus_rust']:+.3f} |"
        )
    lines.append("")
    # worst cases
    lines.append("## 最差 10 例（默认灰度 PNG）")
    lines.append("")
    lines.append("| 图片 | 目标 | PSNR | SSIM | MAE | 最大差 | \\|diff\\|≥5 占比 | 16 档同档 |")
    lines.append("|---|---|---|---|---|---|---|---|")
    worst_rows = sorted(gray, key=lambda r: r["metrics"]["psnr"])[:10]
    for r in worst_rows:
        m = r["metrics"]
        lines.append(f"| {r['tag']} | {r['target']} | {m['psnr']:.2f} | {m['ssim']:.5f} | {m['mae']:.3f} | {m['max_abs']} | {m['pct_ge5']*100:.3f}% | {m['same16']*100:.2f}% |")
    lines.append("")
    lines.append(f"- 局部目检图（最差用例，4× 最近邻并排）：`{OUT_VIS.name}`")
    lines.append("")
    lines.append("- 说明：差异同样来自 `fast_image_resize` Lanczos3 与 Pillow LANCZOS 的实现差（1–2 级，在抗锯齿线稿/文字硬边上略大），无结构性差异。")
    lines.append("")
    OUT_MD.write_text("\n".join(lines), encoding="utf-8", newline="\n")
    OUT_JSON.write_text(
        json.dumps({"meta": meta, "records": records}, ensure_ascii=False, indent=1) + "\n",
        encoding="utf-8", newline="\n",
    )
    print(f"wrote {OUT_MD} ({OUT_MD.stat().st_size} bytes), {OUT_JSON} ({OUT_JSON.stat().st_size} bytes)")
    make_visual(meta, records, cs)


def make_visual(meta, records, cs) -> None:
    """Rebuild the worst default-gray case at 1440x1920 is too heavy; use 1072/1440 etc.
    Render that single case again with Rust + Python for the crop montage."""
    gray = [r for r in records if r["param"] == "default_gray_png"]
    worst = min(gray, key=lambda r: r["metrics"]["psnr"])
    tag = worst["tag"]
    info = next(i for i in meta["images"] if i["tag"] == tag)
    src = next(p for t, p in WALLPAPERS if t == tag)
    cs_mod = cs  # old renderer module
    im = ImageOps.exif_transpose(Image.open(src)).convert("RGB")
    iw, ih = im.size
    base = qc.build_base(im, 2600)
    lo, hi = cs_mod.level_points(base)
    lut = cs_mod.build_lut(lo, hi, 40, True)
    ow, oh = worst["ow"], worst["oh"]
    z, tx, ty = qc.composition_values("center", iw, ih, ow, oh, cs_mod)
    py = cs_mod.render_crop(src, iw, ih, ow, oh, z, tx, ty, lut, True).convert("L")
    work = Path(tempfile.mkdtemp(prefix="esm_realvis_"))
    try:
        cases = [dict(id="worst", source=src, out_dir=str(work), ow=ow, oh=oh, zoom=z, tx=tx, ty=ty,
                      expand=40, tone=True, gray=True, fmt="png")]
        run_rust(qc.find_exe(None), cases, work)
        rust = Image.open(work / f"worst_{ow}x{oh}.png").convert("L")
    finally:
        shutil.rmtree(work, ignore_errors=True)
    a = np.asarray(rust, dtype=np.int32)
    b = np.asarray(py, dtype=np.int32)
    d = np.abs(a - b)
    win = 64
    big = (d >= 5).astype(np.float32)
    integ = np.cumsum(np.cumsum(big, axis=0), axis=1)
    def boxsum(y, x):
        y0, x0 = y - win, x - win
        s = integ[y, x]
        if y0 > 0: s -= integ[y0, x]
        if x0 > 0: s -= integ[y, x0]
        if y0 > 0 and x0 > 0: s += integ[y0, x0]
        return s
    best = max(((boxsum(y, x), y, x) for y in range(win, oh, 8) for x in range(win, ow, 8)))
    _, by, bx = best
    half = 48
    cx, cy = bx - win // 2, by - win // 2
    x0 = max(0, min(ow - 2 * half, cx - half)); y0 = max(0, min(oh - 2 * half, cy - half))
    box = (x0, y0, x0 + 2 * half, y0 + 2 * half)
    Z = 4
    F = ImageFont.truetype(r"C:/Windows/Fonts/msyh.ttc", 22)
    Fs = ImageFont.truetype(r"C:/Windows/Fonts/msyh.ttc", 18)
    panels = []
    for label, pim in (
        ("旧版 Python（4× 最近邻）", py.crop(box).resize((2 * half * Z, 2 * half * Z), Image.NEAREST).convert("RGB")),
        ("新版 Rust（4× 最近邻）", rust.crop(box).resize((2 * half * Z, 2 * half * Z), Image.NEAREST).convert("RGB")),
        ("|差值| × 8（越亮差越大）", Image.fromarray(np.clip(d[y0:y0+2*half, x0:x0+2*half] * 8, 0, 255).astype(np.uint8), "L").resize((2 * half * Z, 2 * half * Z), Image.NEAREST).convert("RGB")),
    ):
        c = Image.new("RGB", (pim.width, pim.height + 34), (250, 250, 250))
        c.paste(pim, (0, 34))
        ImageDraw.Draw(c).text((6, 4), label, fill=(0, 0, 0), font=F)
        panels.append(c)
    gap = 14
    W = sum(p.width for p in panels) + gap * 2 + 24
    H = panels[0].height + 24 + 64
    sheet = Image.new("RGB", (W, H), (244, 244, 246))
    x = 12
    for p in panels:
        sheet.paste(p, (x, 12)); x += p.width + gap
    dr = ImageDraw.Draw(sheet)
    foot1 = f"{tag}（{info['file']}）× {worst['target']}，默认灰度，局部 {2*half}×{2*half} 像素（差异最密集区域；4× 最近邻）。"
    foot2 = (f"该用例：PSNR {worst['metrics']['psnr']:.2f} dB，MAE {worst['metrics']['mae']:.3f}，SSIM {worst['metrics']['ssim']:.5f}，"
             f"{(d==0).mean()*100:.1f}% 像素完全相同，{(d<=2).mean()*100:.1f}% 差 ≤2 级。")
    dr.text((12, panels[0].height + 20), foot1, fill=(40, 40, 40), font=Fs)
    dr.text((12, panels[0].height + 44), foot2, fill=(40, 40, 40), font=Fs)
    sheet.save(OUT_VIS)
    print(f"wrote {OUT_VIS} ({OUT_VIS.stat().st_size} bytes) worst={tag}/{worst['target']}")


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    raise SystemExit(main())
