#!/usr/bin/env python3
"""Render the MSIX visual assets (packaging/msix/Assets/) and assets/icon.ico.

    python3 packaging/msix/make_assets.py [--from-png ui/core/icon-256.png] [--brand <dir>]

Writes, for the scales 100/125/150/200/400: Square44x44Logo (+ targetsize
16/24/32/48/256, plated, altform-unplated and altform-lightunplated), Square150x150Logo,
Wide310x150Logo, SmallTile, LargeTile, StoreLogo; and assets/icon.ico (the exe
icon embedded by crates/app/build.rs). makepri indexes them into
resources.pri (pack.ps1). Requires Pillow. From InstaFind's make_assets.py.

--brand <dir> is the FastKiwi site's brand/icons/instaconvert/ (owner decision D-049): the
taskbar sizes (Square44x44Logo.targetsize-*: plated, altform-unplated, altform-lightunplated)
and assets/icon.ico are then copied from its hand-simplified set (no shadow and thicker lines
up to 40 px; unplated is the white glyph alone, lightunplated the glyph in #4f46e5) instead of
being scaled down from the 256 px PNG. The current files were made with --brand;
ui/core/icon.svg is the 1024 master and icon-256.png / icon-32.png are its renders.
"""
import argparse
import os
import shutil

from PIL import Image

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(HERE, "Assets")
SCALES = [100, 125, 150, 200, 400]
TARGET_SIZES = [16, 24, 32, 48, 256]
# name: (width, height at scale 100, share of the height the icon fills)
TILES = {
    "Square44x44Logo": (44, 44, 1.0),
    "StoreLogo": (50, 50, 1.0),
    "SmallTile": (71, 71, 0.72),
    "Square150x150Logo": (150, 150, 0.62),
    "Wide310x150Logo": (310, 150, 0.62),
    "LargeTile": (310, 310, 0.56),
}


def tile(src, w, h, share):
    canvas = Image.new("RGBA", (w, h), (0, 0, 0, 0))
    px = max(1, round(h * share))
    icon = src.resize((px, px), Image.LANCZOS)
    canvas.paste(icon, ((w - px) // 2, (h - px) // 2), icon)
    return canvas


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--from-png", default=os.path.join(ROOT, "ui", "core", "icon-256.png"))
    ap.add_argument("--brand", help="the FastKiwi site's brand/icons/instaconvert/ folder")
    args = ap.parse_args()
    src = Image.open(args.from_png).convert("RGBA")
    os.makedirs(OUT, exist_ok=True)
    for name, (w, h, share) in TILES.items():
        for s in SCALES:
            tile(src, round(w * s / 100), round(h * s / 100), share).save(os.path.join(OUT, f"{name}.scale-{s}.png"), optimize=True)
    for t in TARGET_SIZES:
        # lightunplated: Windows shows altform-unplated on a light taskbar too unless this exists
        for suffix in ("", "_altform-unplated", "_altform-lightunplated"):
            name = f"Square44x44Logo.targetsize-{t}{suffix}.png"
            if args.brand:
                shutil.copyfile(os.path.join(args.brand, "msix", name), os.path.join(OUT, name))
            else:
                src.resize((t, t), Image.LANCZOS).save(os.path.join(OUT, name), optimize=True)
    os.makedirs(os.path.join(ROOT, "assets"), exist_ok=True)
    ico = os.path.join(ROOT, "assets", "icon.ico")
    if args.brand:
        shutil.copyfile(os.path.join(args.brand, "instaconvert.ico"), ico)
    else:
        src.save(ico, sizes=[(16, 16), (24, 24), (32, 32), (48, 48), (64, 64), (128, 128), (256, 256)])
    print(f"assets written to {OUT} and assets/icon.ico")


if __name__ == "__main__":
    main()
