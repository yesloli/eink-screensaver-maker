#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Generate N05/N06 input image fixtures (golden baseline lives in gen_golden.py).

Run with the user's Python 3.14 (Pillow required):

    "C:/Users/yeslo/AppData/Local/Programs/Python/Python314/python.exe" tools/gen_fixtures.py

Outputs: fixtures/images/* (formats, orientations, alpha, big, bad).
Run tools/gen_golden.py afterwards for the reference outputs.
"""
from __future__ import annotations

import math
import random
from pathlib import Path

from PIL import Image, ImageOps

ROOT = Path(__file__).resolve().parent.parent
IMG = ROOT / "fixtures" / "images"


def rgb_card(w: int, h: int) -> Image.Image:
    buf = bytearray(w * h * 3)
    i = 0
    for y in range(h):
        gy = (y * 255) // max(1, h - 1)
        for x in range(w):
            gx = (x * 255) // max(1, w - 1)
            r, g = gx, gy
            b = ((x + y) * 255) // max(1, w + h - 2)
            if ((x // 40) + (y // 40)) % 2 == 0:
                r = 255 - r
            buf[i] = r
            buf[i + 1] = g
            buf[i + 2] = b
            i += 3
    return Image.frombytes("RGB", (w, h), bytes(buf))


def rgb_photo(w: int, h: int) -> Image.Image:
    rnd = random.Random(20261223)
    buf = bytearray(w * h * 3)
    i = 0
    for y in range(h):
        fy = y / max(1, h - 1)
        for x in range(w):
            fx = x / max(1, w - 1)
            r = 120 + 70 * math.sin(fx * 5.1 + fy * 1.7) + rnd.randint(-18, 18)
            g = 110 + 60 * math.cos(fx * 2.3 - fy * 4.1) + rnd.randint(-18, 18)
            b = 100 + 80 * math.sin((fx + fy) * 3.3) + rnd.randint(-18, 18)
            buf[i] = max(0, min(255, int(r)))
            buf[i + 1] = max(0, min(255, int(g)))
            buf[i + 2] = max(0, min(255, int(b)))
            i += 3
    return Image.frombytes("RGB", (w, h), bytes(buf))


def quad_card(w: int, h: int) -> Image.Image:
    im = Image.new("RGB", (w, h))
    px = im.load()
    red, green, blue, yellow = (230, 30, 30), (30, 200, 40), (30, 60, 230), (240, 220, 40)
    for y in range(h):
        for x in range(w):
            top = y < h // 2
            left = x < w // 2
            if top and left:
                px[x, y] = red
            elif top:
                px[x, y] = green
            elif left:
                px[x, y] = blue
            else:
                px[x, y] = yellow
    return im


def white_flat(im: Image.Image) -> Image.Image:
    """Same integer formula as Rust `composite_white`."""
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


def build_base(im: Image.Image, max_base: int = 2600) -> Image.Image:
    """Mirror of the Rust preview base / old Item.base computation."""
    im = ImageOps.exif_transpose(im).convert("RGB")
    iw, ih = im.size
    f = 1.0
    if max(iw, ih) > max_base:
        f = max_base / float(max(iw, ih))
    bw, bh = max(1, int(round(iw * f))), max(1, int(round(ih * f)))
    return im.resize((bw, bh), Image.LANCZOS)


def main() -> int:
    IMG.mkdir(parents=True, exist_ok=True)

    card = rgb_card(320, 240)
    card.save(IMG / "card.png")
    card.save(IMG / "card.jpg", quality=92)
    card.save(IMG / "card.bmp")
    card.save(IMG / "card.gif")
    card.save(IMG / "card.webp", quality=92)
    card.save(IMG / "card.tif")

    # 2-frame GIF: first frame is the card, second is solid green.
    green = Image.new("P", card.size, 0)
    green.putpalette([0, 200, 40] + [0, 128, 0] * 255)
    card_p = card.convert("P", palette=Image.ADAPTIVE, colors=255)
    card_p.save(
        IMG / "card_anim.gif",
        save_all=True,
        append_images=[green],
        duration=120,
        loop=0,
    )
    with Image.open(IMG / "card_anim.gif") as g:
        g.convert("RGB").save(IMG / "card_anim_frame0.png")

    # RGBA fixture + white-composited reference.
    aw, ah = 320, 240
    alpha = Image.new("RGBA", (aw, ah))
    px = alpha.load()
    for y in range(ah):
        for x in range(aw):
            a = (x * 255) // (aw - 1)
            if y < ah // 6:
                a = 0
            elif y > ah - ah // 6:
                a = 255
            px[x, y] = ((x * 255) // (aw - 1), (y * 255) // (ah - 1), 140, a)
    alpha.save(IMG / "alpha.png")
    white_flat(alpha).save(IMG / "alpha_flat.png")

    # EXIF orientation fixtures (JPEG + one TIFF).
    quad = quad_card(40, 24)
    for n in range(1, 9):
        exif = Image.Exif()
        exif[274] = n
        path = IMG / f"orient{n}.jpg"
        quad.save(path, quality=95, subsampling=0, exif=exif.tobytes())
        with Image.open(path) as im2:
            ImageOps.exif_transpose(im2).convert("RGB").save(
                IMG / f"orient{n}_expected.png"
            )
    quad.save(IMG / "orient6.tif", tiffinfo={274: 6})
    with Image.open(IMG / "orient6.tif") as im2:
        ImageOps.exif_transpose(im2).convert("RGB").save(
            IMG / "orient6_tif_expected.png"
        )

    # Big image for preview-base scaling (3000x2100 -> 2600x1820).
    big = rgb_card(3000, 2100)
    big.save(IMG / "big.jpg", quality=88)
    with Image.open(IMG / "big.jpg") as im2:
        build_base(im2, 2600).save(IMG / "big_base.png")

    # Photo fixture.
    photo = rgb_photo(600, 400)
    photo.save(IMG / "photo.png")
    photo.save(IMG / "photo.jpg", quality=90)

    # Bad inputs.
    (IMG / "bad.jpg").write_bytes(b"this is not an image at all")
    good = (IMG / "card.png").read_bytes()
    (IMG / "truncated.png").write_bytes(good[:40])

    print("fixtures at", IMG)

    return 0


if __name__ == "__main__":
    raise SystemExit(main())


