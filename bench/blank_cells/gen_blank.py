# Synthetic blank and narrow-zero table cells, to bound the false alarms of the ink checks
# (`agr_ink_unread`, `agr_zero_fragment` in checks/agreement). No real data.
#
# Each crop is one table cell as the pipeline hands it to the readers: the cell between its rules,
# phone-capture degradations on top. Two groups:
#   blank (default 500): an empty ruled cell with one artifact class -- clean, specks, tick, stamp,
#     curl, blur -- plus random rules, neighbour-row fragments at the edges, uneven light, noise,
#     low-dpi resampling and JPEG. Kinds amount / date / serial (the roles the checks look at).
#   zero (default 200): a real narrow zero "0", "٠" or "-" in an amount cell, same degradations
#     (milder geometry). Plus --printed-zeros (default 60) zeros with decimals ("0.00", "٠٫٠٠٠").
#
# usage: python -I bench/blank_cells/gen_blank.py OUT_DIR --fonts F1.ttf F2.ttf ... [--seed N]
# Writes OUT_DIR/img/<id>.png and OUT_DIR/labels.jsonl (deployed-harness label format: id, text,
# kind, cur, indic, truth, plus group / artifact). Fonts: any OFL fonts with Arabic-Indic digits;
# keep them apart from the fonts of the sealed gate sets and from the IndicB template fonts.
import argparse, io, json, math, os, random

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

ARTIFACTS = ["clean", "specks", "tick", "stamp", "curl", "blur"]
ZEROS = ["0", "٠", "-"]
PRINTED_ZEROS = ["0.00", "0.000", "٠٫٠٠", "٠٫٠٠٠"]


def ink(rng):
    r = rng.random()
    if r < 0.6:
        v = rng.randint(0, 60); return (v, v, v)
    if r < 0.85:
        return (rng.randint(10, 40), rng.randint(20, 60), rng.randint(90, 160))
    v = rng.randint(60, 110); return (v, v, v)


def paper(rng):
    if rng.random() < 0.5:
        return (255, 255, 255)
    v = rng.randint(200, 250)
    return (v, v - rng.randint(0, 12), v - rng.randint(0, 25))


def cell_geometry(rng):
    dpi = rng.choice([150, 200, 200, 300, 300, 300])
    pt = rng.choice([8, 9, 10, 10, 11, 12, 12, 14])
    size = max(12, int(round(pt * dpi / 72)))
    h = int(size * rng.uniform(1.5, 2.4))
    w = int(size * rng.uniform(3.0, 9.0))
    return dpi, size, w, h


def rules(rng, d, w, h):
    """Cell rules near the crop edges (the grid cell box sits on or just inside them)."""
    lw = rng.randint(1, 3); c = rng.randint(0, 110)
    off = lambda: rng.randint(0, 3)
    if rng.random() < 0.8:
        y = off(); d.line([0, y, w, y + rng.randint(-1, 1)], fill=(c, c, c), width=lw)
    if rng.random() < 0.8:
        y = h - 1 - off(); d.line([0, y, w, y + rng.randint(-1, 1)], fill=(c, c, c), width=lw)
    if rng.random() < 0.5:
        x = off(); d.line([x, 0, x, h], fill=(c, c, c), width=lw)
    if rng.random() < 0.5:
        x = w - 1 - off(); d.line([x, 0, x, h], fill=(c, c, c), width=lw)


def neighbour(rng, d, w, h, font, col):
    """Descenders / ascenders of the rows above and below, cut by the cell edge."""
    txt = "".join(rng.choice("٠١٢٣٤٥٦٧٨٩") for _ in range(rng.randint(3, 8)))
    x = rng.randint(0, max(1, w // 3))
    if rng.random() < 0.5:
        d.text((x, -int(font.size * rng.uniform(0.75, 0.95))), txt, font=font, fill=col)
    else:
        d.text((x, h - int(font.size * rng.uniform(0.1, 0.3))), txt, font=font, fill=col)


def specks(rng, d, w, h):
    for _ in range(rng.randint(1, 15)):
        x, y, r = rng.uniform(2, w - 2), rng.uniform(2, h - 2), rng.uniform(0.4, 1.8)
        v = rng.randint(0, 120)
        d.ellipse([x - r, y - r, x + r, y + r], fill=(v, v, v))


def tick(rng, d, w, h, col):
    s = h * rng.uniform(0.35, 0.8); cx, cy = rng.uniform(s, w - s), rng.uniform(h * 0.3, h * 0.7)
    lw = rng.randint(1, 3)
    if rng.random() < 0.6:  # check mark
        d.line([(cx - s / 2, cy), (cx - s / 6, cy + s / 3), (cx + s / 2, cy - s / 2)], fill=col, width=lw, joint="curve")
    else:  # slash or cross
        d.line([(cx - s / 2, cy + s / 2), (cx + s / 2, cy - s / 2)], fill=col, width=lw)
        if rng.random() < 0.4:
            d.line([(cx - s / 2, cy - s / 2), (cx + s / 2, cy + s / 2)], fill=col, width=lw)


def stamp(rng, img, w, h):
    ov = Image.new("RGBA", (w, h), (0, 0, 0, 0)); od = ImageDraw.Draw(ov)
    col = rng.choice([(40, 60, 170), (170, 40, 50), (110, 40, 140), (30, 110, 70)])
    rad = int(h * rng.uniform(1.0, 3.0)); cx = rng.randint(-rad // 2, w + rad // 2); cy = rng.randint(-rad // 2, h + rad // 2)
    lw = max(2, rad // 10)
    if rng.random() < 0.7:
        od.ellipse([cx - rad, cy - rad, cx + rad, cy + rad], outline=col + (rng.randint(120, 220),), width=lw)
        od.ellipse([cx - rad * 0.75, cy - rad * 0.75, cx + rad * 0.75, cy + rad * 0.75], outline=col + (rng.randint(100, 200),), width=max(1, lw // 2))
    else:
        od.rectangle([cx - rad * 1.4, cy - rad * 0.6, cx + rad * 1.4, cy + rad * 0.6], outline=col + (rng.randint(120, 220),), width=lw)
    for _ in range(rng.randint(2, 6)):
        a = rng.uniform(0, 2 * math.pi); r0 = rad * rng.uniform(0.2, 0.6)
        x, y = cx + r0 * math.cos(a), cy + r0 * math.sin(a)
        od.line([x, y, x + rng.uniform(-rad / 3, rad / 3), y + rng.uniform(-rad / 5, rad / 5)], fill=col + (180,), width=max(1, lw // 2))
    return Image.alpha_composite(img.convert("RGBA"), ov).convert("RGB")


def curl(rng, img):
    """Page curl: a dark shading band and a sinusoidal vertical warp."""
    a = np.asarray(img).astype(np.float32); h, w = a.shape[:2]
    x0 = rng.uniform(0, w); sig = rng.uniform(0.1, 0.5) * w; depth = rng.uniform(0.15, 0.45)
    shade = 1.0 - depth * np.exp(-((np.arange(w) - x0) ** 2) / (2 * sig ** 2))
    a = a * shade[None, :, None]
    amp = rng.uniform(0.5, 2.5); per = rng.uniform(0.6, 2.0) * w; out = np.empty_like(a)
    for x in range(w):
        out[:, x] = np.roll(a[:, x], int(round(amp * math.sin(2 * math.pi * x / per))), axis=0)
    return Image.fromarray(np.clip(out, 0, 255).astype(np.uint8))


def capture(rng, img, strong):
    """Phone-capture degradations shared by every cell."""
    a = np.asarray(img).astype(np.float32)
    if rng.random() < 0.35:
        a = a * np.linspace(rng.uniform(0.75, 1.0), rng.uniform(0.9, 1.05), a.shape[1])[None, :, None]
    img = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8))
    if rng.random() < 0.4:
        img = img.rotate(rng.uniform(-1.5, 1.5), resample=Image.BILINEAR, fillcolor=tuple(int(v) for v in np.asarray(img)[1, 1]))
    if rng.random() < 0.25:
        s = rng.uniform(0.4, 0.75); w, h = img.size
        img = img.resize((max(8, int(w * s)), max(8, int(h * s))), Image.BILINEAR).resize((w, h), Image.BILINEAR)
    if strong or rng.random() < 0.25:
        img = img.filter(ImageFilter.GaussianBlur(rng.uniform(0.8, 2.0) if strong else rng.uniform(0.3, 1.3)))
    a = np.asarray(img).astype(np.float32)
    if rng.random() < 0.5:
        a += np.random.default_rng(rng.randint(0, 2**31)).normal(0, rng.uniform(2, 14), a.shape[:2])[..., None]
    if rng.random() < 0.1:
        m = np.random.default_rng(rng.randint(0, 2**31)).random(a.shape[:2]); a[m < 0.004] = 0; a[m > 0.996] = 255
    img = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8))
    if rng.random() < 0.15:
        img = img.convert("L").convert("RGB")
    if strong or rng.random() < 0.5:
        b = io.BytesIO(); img.save(b, "JPEG", quality=rng.randint(25, 90)); b.seek(0); img = Image.open(b).convert("RGB")
    return img


def make_cell(rng, fonts, group, text, artifact):
    dpi, size, w, h = cell_geometry(rng)
    pap = paper(rng); col = ink(rng)
    img = Image.new("RGB", (w, h), pap); d = ImageDraw.Draw(img)
    font = ImageFont.truetype(rng.choice(fonts), size)
    if text:
        bb = font.getbbox(text)
        tw, th = bb[2] - bb[0], bb[3] - bb[1]
        right = w - int(size * rng.uniform(0.3, 1.2)) - tw  # amounts sit right or centred
        x = right if rng.random() < 0.6 else (w - tw) // 2
        d.text((x - bb[0], (h - th) // 2 - bb[1]), text, font=font, fill=col)
    rules(rng, d, w, h)
    if rng.random() < 0.3:
        neighbour(rng, d, w, h, font, ink(rng))
    if artifact == "specks":
        specks(rng, d, w, h)
    elif artifact == "tick":
        tick(rng, d, w, h, ink(rng))
    elif artifact == "stamp":
        img = stamp(rng, img, w, h)
    elif artifact == "curl":
        img = curl(rng, img)
    img = capture(rng, img, strong=artifact == "blur")
    return img, {"dpi": dpi, "px": size, "w": w, "h": h}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out"); ap.add_argument("--fonts", nargs="+", required=True)
    ap.add_argument("--blank", type=int, default=500); ap.add_argument("--zero", type=int, default=200)
    ap.add_argument("--printed-zeros", type=int, default=60); ap.add_argument("--seed", type=int, default=31_000_000)
    a = ap.parse_args()
    os.makedirs(os.path.join(a.out, "img"), exist_ok=False)
    items = [("blank", "", ARTIFACTS[i % len(ARTIFACTS)]) for i in range(a.blank)]
    items += [("zero", ZEROS[i % len(ZEROS)], "clean") for i in range(a.zero)]
    items += [("printed_zero", PRINTED_ZEROS[i % len(PRINTED_ZEROS)], "clean") for i in range(a.printed_zeros)]
    with open(os.path.join(a.out, "labels.jsonl"), "w", encoding="utf-8", newline="\n") as fo:
        for i, (group, text, art) in enumerate(items):
            rng = random.Random(a.seed * 7 + i * 7919 + 17)
            if group == "zero" and rng.random() < 0.3:  # zero cells get the artifacts too, less often
                art = rng.choice(ARTIFACTS[1:])
            kind = rng.choice(["amount", "amount", "date", "serial"]) if group == "blank" else "amount"
            cur = rng.choice(["IQD", "USD"]) if kind == "amount" else None
            img, meta = make_cell(rng, a.fonts, group, text, art)
            cid = f"blank-{i:05d}"
            img.save(os.path.join(a.out, "img", f"{cid}.png"), compress_level=3)
            truth = "" if group == "blank" else "0"
            fo.write(json.dumps({"id": cid, "text": text, "kind": kind, "cur": cur, "indic": True, "truth": truth,
                                 "group": group, "artifact": art, **meta}, ensure_ascii=False) + "\n")
    print(len(items), "cells in", a.out)


if __name__ == "__main__":
    main()
