#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""Generate the fixed golden regression baseline (N09) with the old Python renderer.

Inputs come from tools/gen_fixtures.py (`fixtures/images/`); the reference
outputs are produced by the old desktop renderer `crop_studio.py`
(`level_points` / `build_lut` / `render_crop`, Pillow LANCZOS).

    python tools/gen_golden.py           # (re)write fixtures/golden/*
    python tools/gen_golden.py --check   # regenerate in memory, compare bytes

Each generated sample also passes basic threshold checks (exact size, expected
mode, non-blank dynamic range >= 100) so a broken reference cannot silently
become the baseline. The Rust side asserts PSNR/MAE/16-level agreement against
these files in `crates/esm-core/tests/golden.rs`.
"""
from __future__ import annotations

import argparse
import io
import json
import os
import sys
from pathlib import Path

from PIL import Image, ImageOps

ROOT = Path(__file__).resolve().parent.parent
IMG = ROOT / "fixtures" / "images"
GOLD = ROOT / "fixtures" / "golden"
OLD_REPO = Path(
    os.environ.get(
        "ESM_OLD_REPO", r"C:\Users\yeslo\Desktop\workbuddy自制程序\墨水屏阅读器屏保制作"
    )
)

# (name, golden_source, manifest_source, ow, oh, zoom, cx, cy, expand, tone, gray)
CASES = [
    ("g1_card_portrait_gray", "card.png", None, 758, 1024, 1.0, 0.0, 0.0, 40, True, True),
    (
        "g2_card_landscape_color",
        "card.png",
        None,
        1072,
        1448,
        1.5,
        -37.5,
        21.25,
        100,
        False,
        False,
    ),
    ("g3_photo_portrait_plain", "photo.png", None, 1440, 1920, 1.0, 0.0, 0.0, 0, False, True),
    (
        "g4_alpha_portrait_gray",
        "alpha_flat.png",
        "alpha.png",
        758,
        1024,
        1.0,
        0.0,
        0.0,
        40,
        True,
        True,
    ),
]

MIN_RANGE = 100


def load_old_renderer():
    if not (OLD_REPO / "crop_studio.py").is_file():
        raise SystemExit(f"old crop_studio.py not found under {OLD_REPO}")
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(OLD_REPO))
    import crop_studio  # type: ignore

    return crop_studio


def build_base(im: Image.Image, max_base: int = 2600) -> Image.Image:
    im = ImageOps.exif_transpose(im).convert("RGB")
    iw, ih = im.size
    f = 1.0
    if max(iw, ih) > max_base:
        f = max_base / float(max(iw, ih))
    bw, bh = max(1, int(round(iw * f))), max(1, int(round(ih * f)))
    return im.resize((bw, bh), Image.LANCZOS)


def dynamic_range(im: Image.Image) -> int:
    ex = im.getextrema()
    if isinstance(ex[0], tuple):
        return min(hi - lo for (lo, hi) in ex)
    lo, hi = ex
    return hi - lo


def build_outputs() -> dict[Path, bytes]:
    cs = load_old_renderer()
    outputs: dict[Path, bytes] = {}
    entries = []
    for name, golden_src, source, ow, oh, zoom, cx, cy, expand, tone, gray in CASES:
        src = IMG / golden_src
        if not src.is_file():
            raise SystemExit(f"missing fixture image {src} (run tools/gen_fixtures.py first)")
        with Image.open(src) as im:
            im_t = ImageOps.exif_transpose(im).convert("RGB")
            iw, ih = im_t.size
        base = build_base(Image.open(src), cs.MAX_BASE)
        lo, hi = cs.level_points(base)
        lut = cs.build_lut(lo, hi, expand, tone)
        s = cs.cover_scale(iw, ih, ow, oh) * zoom
        tx = (ow - iw * s) / 2.0 + cx
        ty = (oh - ih * s) / 2.0 + cy
        out = cs.render_crop(str(src), iw, ih, ow, oh, zoom, tx, ty, lut, gray)

        # Basic threshold checks: a broken reference must not become baseline.
        want_mode = "L" if gray else "RGB"
        assert out.size == (ow, oh), f"{name}: size {out.size} != {(ow, oh)}"
        assert out.mode == want_mode, f"{name}: mode {out.mode} != {want_mode}"
        rng = dynamic_range(out)
        assert rng >= MIN_RANGE, f"{name}: dynamic range {rng} < {MIN_RANGE}"

        buf = io.BytesIO()
        out.save(buf, "PNG")
        outputs[GOLD / f"{name}.png"] = buf.getvalue()
        entries.append(
            dict(
                name=name,
                source=source or golden_src,
                out=f"{name}.png",
                ow=ow,
                oh=oh,
                zoom=zoom,
                tx=round(tx, 6),
                ty=round(ty, 6),
                expand=expand,
                tone=tone,
                gray=gray,
                lo=lo,
                hi=hi,
            )
        )
        print(f"{name}: {ow}x{oh} {want_mode} lo/hi {lo}/{hi} range {rng}")

    manifest = json.dumps({"golden": entries}, ensure_ascii=False, indent=2) + "\n"
    outputs[GOLD / "manifest.json"] = manifest.encode("utf-8")
    return outputs


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--check", action="store_true", help="compare with existing files; exit 1 on drift")
    args = ap.parse_args()
    outputs = build_outputs()
    if args.check:
        drift = False
        for path, data in outputs.items():
            current = path.read_bytes() if path.is_file() else None
            if current is not None and path.suffix == ".json" and current != data:
                # Git may check the text manifest out with CRLF on Windows.
                current = current.replace(b"\r\n", b"\n")
            if current != data:
                print(f"DRIFT: {path.relative_to(ROOT)}")
                drift = True
            else:
                print(f"OK: {path.relative_to(ROOT)}")
        return 1 if drift else 0
    GOLD.mkdir(parents=True, exist_ok=True)
    for path, data in outputs.items():
        path.write_bytes(data)
        print(f"wrote {path.relative_to(ROOT)} ({len(data)} bytes)")
    print(f"golden cases: {len(CASES)}; threshold checks OK (range >= {MIN_RANGE})")
    return 0


if __name__ == "__main__":
    try:
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    except Exception:
        pass
    raise SystemExit(main())

