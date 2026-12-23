#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Generate the N10 quality-comparison sample set under `fixtures/quality/`.

Deterministic (fixed RNG seeds). 14 samples (12-16 required) covering:
natural photo, hard-edge text/UI screenshot, smooth gradient sky, thin-line /
halftone texture, high-frequency noise, low-contrast fog, transparent RGBA,
EXIF orientation JPEGs (1/3/6/8), square, ultrawide banner (>2600 side) and
ultra-tall strip (>2600 side). Also writes `manifest.json`.
"""
from __future__ import annotations

import json
import math
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "fixtures" / "quality"
FONT_DIR = Path(r"C:\Windows\Fonts")


def font(size: int, bold: bool = False):
    names = ["msyhbd.ttc" if bold else "msyh.ttc", "simhei.ttf", "segoeui.ttf"]
    for name in names:
        p = FONT_DIR / name
        if p.is_file():
            try:
                return ImageFont.truetype(str(p), size)
            except Exception:
                pass
    return ImageFont.load_default()


def photo_like(w: int, h: int, seed: int) -> Image.Image:
    rng = np.random.default_rng(seed)
    y, x = np.mgrid[0:h, 0:w].astype(np.float32)
    u = x / max(1, w - 1)
    v = y / max(1, h - 1)
    # Smooth low-frequency clouds + landscape-like bands + fine grain.
    clouds = (
        np.sin(u * 6.3 + v * 2.1)
        + 0.6 * np.cos(u * 11.0 - v * 7.3)
        + 0.4 * np.sin((u + v) * 17.0)
    )
    grain = rng.normal(0.0, 7.0, (h, w, 1)).astype(np.float32)
    r = 118 + 58 * clouds + 42 * (1.0 - v) + grain[..., 0]
    g = 126 + 48 * np.cos(v * 5.0 + u * 1.3) + 30 * v + grain[..., 0]
    b = 140 + 45 * np.sin((u - v) * 4.2) + 24 * (1.0 - v) + grain[..., 0]
    arr = np.stack([r, g, b], axis=-1)
    # A few crisp shapes (buildings / horizon).
    arr[int(h * 0.62) : int(h * 0.63), :, :] *= 0.55
    for k in range(6):
        x0 = int(w * (0.08 + 0.15 * k))
        x1 = x0 + int(w * 0.09)
        y0 = int(h * (0.48 + 0.03 * (k % 3)))
        arr[y0 : int(h * 0.62), x0:x1, :] *= 0.5 + 0.08 * k
    return Image.fromarray(np.clip(arr, 0, 255).astype(np.uint8), "RGB")


def text_screenshot(w: int = 1400, h: int = 900) -> Image.Image:
    im = Image.new("RGB", (w, h), (250, 249, 246))
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, w, 64], fill=(28, 32, 40))
    d.rectangle([18, 16, 124, 48], fill=(180, 64, 42))
    d.text((134, 18), "墨水屏阅读器屏保制作 v2.0 · 质量对比样本", font=font(22, True), fill=(245, 245, 247))
    # left sidebar cards
    for row in range(5):
        y0 = 92 + row * 54
        d.rounded_rectangle([24, y0, 340, y0 + 42], radius=10, fill=(255, 255, 255), outline=(210, 205, 196), width=1)
        d.ellipse([36, y0 + 9, 60, y0 + 33], fill=(220, 226, 236) if row % 2 else (236, 222, 214))
        d.text((72, y0 + 7), f"第 {row + 1} 项 · 标题文字 ABC 0123", font=font(15, row == 0), fill=(40, 44, 52))
        d.text((72, y0 + 25), "small secondary caption, 12px text", font=font(11), fill=(120, 124, 132))
    # main text block (Chinese + Latin + digits)
    lines = [
        "水墨屏颗粒与网点的还原，决定了这张图看上去是否干净。",
        "The quick brown fox jumps over the lazy dog. 0123456789",
        "硬边文字、细线、按钮边缘最容易暴露重采样带来的振铃与发虚。",
        "1234567890 · 甲乙丙丁戊己庚辛壬癸 · !?.,:;()[]{}",
    ]
    for i, line in enumerate(lines):
        d.text((372, 96 + i * 40), line, font=font(20, i == 0), fill=(24, 24, 28))
    # dense small text block
    for i in range(14):
        d.text(
            (372, 270 + i * 24),
            f"{i + 1:02d} 这是正文小字：保持清晰锐利比花哨滤镜更重要。" * 1,
            font=font(13),
            fill=(60, 62, 68),
        )
    # buttons / colour chips
    colors = [(0, 122, 255), (36, 138, 61), (201, 41, 31), (154, 91, 0), (52, 199, 89), (255, 59, 48)]
    for i, c in enumerate(colors):
        x0 = 372 + i * 128
        d.rounded_rectangle([x0, 700, x0 + 108, 748], radius=24, fill=c)
        d.text((x0 + 22, 714), "按钮", font=font(16, True), fill=(255, 255, 255))
    # thin grid lines
    for i in range(1, 12):
        d.line([(372, 780 + i * 8), (w - 28, 780 + i * 8)], fill=(180, 182, 188), width=1)
    d.rectangle([28, 392, 336, 860], outline=(190, 196, 206), width=1)
    for i in range(20):
        d.line([(40, 410 + i * 22), (324, 410 + i * 22)], fill=(212, 216, 222), width=1)
    return im


def gradient_sky(w: int = 1600, h: int = 1000) -> Image.Image:
    y, x = np.mgrid[0:h, 0:w].astype(np.float32)
    u = x / (w - 1)
    v = y / (h - 1)
    # Smooth vertical sky gradient (light at horizon) + very slight horizontal hue drift.
    r = 48 + 158 * (v ** 1.25) + 22 * u
    g = 78 + 132 * (v ** 1.1) + 12 * np.sin(u * 3.1)
    b = 132 + 90 * (v ** 0.85) - 18 * u
    arr = np.stack([r, g, b], axis=-1)
    return Image.fromarray(np.clip(arr, 0, 255).astype(np.uint8), "RGB")


def manga_texture(w: int = 1200, h: int = 1600) -> Image.Image:
    y, x = np.mgrid[0:h, 0:w].astype(np.float32)
    # Halftone dots with spatially varying density + thin 1px lines/diagonals.
    freq = 10.0 + 4.0 * np.sin(x / 190.0) + 3.0 * np.cos(y / 230.0)
    dots = np.sin(x * freq / 12.0) * np.sin(y * freq / 12.0)
    level = np.where(dots > 0.35 - 0.25 * np.sin((x + y) / 310.0), 20.0, 245.0)
    # thin vertical / horizontal / diagonal strokes
    level[:, ::37] = 10
    level[::53, :] = 10
    d = np.abs(x - y * 1.1)
    level[d < 0.9] = 12
    d2 = np.abs(x + y - 1500)
    level[(d2 > 20) & (d2 < 21)] = 30
    # solid speech bubble with white text area
    level[180:420, 160:640] = 250
    level[760:1180, 520:1080] = 18
    # small repeating hatch blocks
    hat = ((x % 14) < 2) & ((y % 14) < 8)
    level[1250:1500, 80:460] = np.where(hat[1250:1500, 80:460], 15.0, 240.0)
    return Image.fromarray(np.clip(level, 0, 255).astype(np.uint8), "L").convert("RGB")


def noise_image(w: int = 900, h: int = 900, seed: int = 404) -> Image.Image:
    rng = np.random.default_rng(seed)
    arr = rng.integers(0, 256, size=(h, w, 3), dtype=np.uint8)
    return Image.fromarray(arr, "RGB")


def lowcontrast_fog(w: int = 1200, h: int = 900) -> Image.Image:
    y, x = np.mgrid[0:h, 0:w].astype(np.float32)
    u = x / (w - 1)
    v = y / (h - 1)
    base = 126.0 + 11.0 * np.sin(u * 5.0 + v * 2.5) + 6.0 * (v - 0.5)
    r = base + 1.5
    g = base + 0.5
    b = base - 1.0
    arr = np.stack([r, g, b], axis=-1)
    # faint darker shapes inside the narrow band
    arr[200:420, 260:560, :] -= 5.0
    arr[520:780, 640:1020, :] += 4.5
    return Image.fromarray(np.clip(arr, 0, 255).astype(np.uint8), "RGB")


def alpha_rgba(w: int = 900, h: int = 1200) -> Image.Image:
    y, x = np.mgrid[0:h, 0:w].astype(np.float32)
    u = x / (w - 1)
    v = y / (h - 1)
    r = 40 + 190 * u
    g = 60 + 150 * v
    b = 200 - 120 * (u + v) / 2.0
    a = np.clip(255.0 * (u * 1.1 - 0.05), 0, 255)
    a[: int(h * 0.12), :] = 0
    a[int(h * 0.88) :, :] = 255
    # opaque badge in the transparent zone
    a[60:150, 80:420] = 255
    arr = np.stack([r, g, b, a], axis=-1)
    im = Image.fromarray(np.clip(arr, 0, 255).astype(np.uint8), "RGBA")
    d = ImageDraw.Draw(im)
    d.rounded_rectangle([80, 60, 420, 150], radius=16, fill=(196, 46, 36, 255))
    d.text((104, 84), "透明底样例 alpha / RGBA", font=font(22, True), fill=(255, 255, 255, 255))
    d.ellipse([620, 880, 820, 1080], fill=(12, 120, 220, 180))
    return im


def phone_base(w: int = 1000, h: int = 750, seed: int = 77) -> Image.Image:
    """Phone-screenshot-like base for the EXIF orientation samples."""
    im = photo_like(w, h, seed)
    d = ImageDraw.Draw(im)
    d.rectangle([0, 0, w, 52], fill=(24, 26, 30))
    d.text((20, 14), "9:41  相册 · 手机直出示例 (EXIF Orientation)", font=font(20, True), fill=(240, 240, 244))
    d.rounded_rectangle([w - 300, h - 92, w - 24, h - 28], radius=22, fill=(0, 122, 255))
    d.text((w - 272, h - 80), "分享  123", font=font(20, True), fill=(255, 255, 255))
    d.line([(40, 90), (w - 40, 90)], fill=(248, 248, 250), width=2)
    return im


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    entries = []

    def add(name: str, cls: str, note: str) -> None:
        entries.append({"file": name, "class": cls, "note": note})

    photo_like(1200, 1600, seed=11).save(OUT / "01_photo_wallpaper.jpg", quality=88)
    add("01_photo_wallpaper.jpg", "photo", "natural photo-like wallpaper, vertical")
    text_screenshot().save(OUT / "02_text_screenshot.png")
    add("02_text_screenshot.png", "text", "hard-edge UI / Chinese+Latin text screenshot")
    gradient_sky().save(OUT / "03_gradient_sky.jpg", quality=90)
    add("03_gradient_sky.jpg", "gradient", "smooth gradient sky")
    manga_texture().save(OUT / "04_manga_dots.png")
    add("04_manga_dots.png", "texture", "halftone dots + thin 1px lines")
    noise_image().save(OUT / "05_noise.png")
    add("05_noise.png", "noise", "high-frequency RGB noise")
    lowcontrast_fog().save(OUT / "06_lowcontrast_fog.png")
    add("06_lowcontrast_fog.png", "lowcontrast", "low-contrast fog band")
    alpha_rgba().save(OUT / "07_alpha_rgba.png")
    add("07_alpha_rgba.png", "alpha", "RGBA transparent background (white composited)")

    base = phone_base()
    for n, fname in [
        (1, "08_orient1.jpg"),
        (3, "09_orient3.jpg"),
        (6, "10_orient6.jpg"),
        (8, "11_orient8.jpg"),
    ]:
        exif = Image.Exif()
        exif[274] = n
        base.save(OUT / fname, quality=88, subsampling=0, exif=exif.tobytes())
        add(fname, "orient", f"phone JPEG with EXIF Orientation={n}")

    photo_like(1200, 1200, seed=23).save(OUT / "12_square.jpg", quality=88)
    add("12_square.jpg", "square", "1:1 photo-like")

    wide = photo_like(3000, 600, seed=31)
    dw = ImageDraw.Draw(wide)
    dw.rectangle([60, 60, 820, 140], fill=(24, 28, 34))
    dw.text((84, 78), "超宽横幅 3000x600 · banner", font=font(34, True), fill=(245, 245, 247))
    wide.save(OUT / "13_wide_banner.jpg", quality=85)
    add("13_wide_banner.jpg", "wide", "ultrawide 3000x600 (>2600 long side)")

    tall = photo_like(600, 3600, seed=37)
    dt = ImageDraw.Draw(tall)
    dt.rectangle([40, 1800, 560, 1880], fill=(24, 28, 34))
    dt.text((60, 1818), "超长条 600x3600 · tall strip", font=font(30, True), fill=(245, 245, 247))
    tall.save(OUT / "14_tall_strip.jpg", quality=85)
    add("14_tall_strip.jpg", "tall", "ultra-tall 600x3600 (>2600 long side)")

    manifest = {"samples": entries}
    (OUT / "manifest.json").write_text(
        json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    total = 0
    for e in entries:
        p = OUT / e["file"]
        sz = p.stat().st_size
        total += sz
        with Image.open(p) as im:
            print(f"{e['file']}: {im.size} {im.mode} {sz / 1024:.0f} KB [{e['class']}]")
    print(f"samples: {len(entries)}, total {total / 1024 / 1024:.2f} MB")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())


