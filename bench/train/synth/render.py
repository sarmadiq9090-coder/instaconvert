"""Render one text line to a degraded crop (what a text detector would hand the recogniser).

Degradations (all seeded): small sizes (8-10 pt at 150-300 dpi), bold/thin ink, paper tint,
uneven light, Gaussian/salt noise, blur and motion blur, JPEG, low-dpi resample, skew, perspective
and curl warps (phone photos), table rules at the crop edges, neighbour-line intrusion, and
overlapping stamps / signatures. A crop whose text is covered by a stamp or a signature is marked
occluded=True: the gate requires such reads to be either right or flagged (never a silent guess).
"""
import io, math, random
import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageFilter, features

assert features.check("raqm"), "Pillow must be built with libraqm (Arabic shaping and bidi)"

_FONT_CACHE = {}


def font(path, size):
    k = (path, size)
    if k not in _FONT_CACHE:
        _FONT_CACHE[k] = ImageFont.truetype(path, size, layout_engine=ImageFont.Layout.RAQM)
    return _FONT_CACHE[k]


def has_arabic(s):
    return any("؀" <= c <= "ۿ" or "ݐ" <= c <= "ݿ" for c in s)


def _ink(rng):
    r = rng.random()
    if r < 0.6:
        v = rng.randint(0, 60); return (v, v, v)
    if r < 0.85:
        return (rng.randint(10, 40), rng.randint(20, 60), rng.randint(90, 160))  # blue ballpoint/print
    v = rng.randint(60, 110); return (v, v, v)  # faded toner


def _paper(rng):
    r = rng.random()
    if r < 0.5:
        return (255, 255, 255)
    v = rng.randint(200, 250)
    return (v, v - rng.randint(0, 12), v - rng.randint(0, 25))


def _stamp(rng, draw, cx, cy, rad):
    col = rng.choice([(40, 60, 170), (170, 40, 50), (110, 40, 140), (30, 110, 70)])
    w = max(2, rad // 10)
    if rng.random() < 0.7:
        draw.ellipse([cx - rad, cy - rad, cx + rad, cy + rad], outline=col + (rng.randint(120, 220),), width=w)
        draw.ellipse([cx - rad * 0.75, cy - rad * 0.75, cx + rad * 0.75, cy + rad * 0.75], outline=col + (rng.randint(100, 200),), width=max(1, w // 2))
    else:
        draw.rectangle([cx - rad * 1.4, cy - rad * 0.6, cx + rad * 1.4, cy + rad * 0.6], outline=col + (rng.randint(120, 220),), width=w)
    for _ in range(rng.randint(2, 6)):  # stamp lettering as short strokes
        a = rng.uniform(0, 2 * math.pi); r0 = rad * rng.uniform(0.2, 0.6)
        x, y = cx + r0 * math.cos(a), cy + r0 * math.sin(a)
        draw.line([x, y, x + rng.uniform(-rad / 3, rad / 3), y + rng.uniform(-rad / 5, rad / 5)], fill=col + (180,), width=max(1, w // 2))


def _signature(rng, draw, box):
    x0, y0, x1, y1 = box
    col = rng.choice([(20, 30, 120), (10, 10, 10), (30, 40, 90)])
    pts = []
    x = rng.uniform(x0, (x0 + x1) / 2)
    for _ in range(rng.randint(8, 20)):
        x += rng.uniform(-10, 25); pts.append((x, rng.uniform(y0, y1)))
    draw.line(pts, fill=col + (230,), width=rng.randint(1, 3), joint="curve")


def render_line(text, font_path, rng: random.Random, lang="ar", hard=1.0):
    """-> (RGB uint8 array crop, meta dict). hard in [0, 1] scales degradation strength."""
    dpi = rng.choice([150, 200, 200, 300, 300, 300])
    pt = rng.choice([8, 9, 10, 10, 11, 12, 12, 14, 16, 18]) if rng.random() < 0.85 else rng.randint(20, 28)
    size = max(12, int(round(pt * dpi / 72)))
    f = font(font_path, size)
    direction = "rtl" if has_arabic(text) else "ltr"
    bb = f.getbbox(text, direction=direction)
    tw, th = bb[2] - bb[0], bb[3] - bb[1]
    padx, pady = int(size * rng.uniform(0.6, 1.4)), int(size * rng.uniform(0.6, 1.0))
    W, H = tw + 2 * padx, th + 2 * pady
    paper = _paper(rng)
    img = Image.new("RGB", (W, H), paper)
    d = ImageDraw.Draw(img)
    stroke = 1 if (rng.random() < 0.12 and size > 20) else 0
    d.text((padx - bb[0], pady - bb[1]), text, font=f, fill=_ink(rng), direction=direction, stroke_width=stroke,
           stroke_fill=None)
    tb = (padx, pady, padx + tw, pady + th)
    # text mask: follows every geometric transform, so the final crop can never cut the text
    mask = Image.new("L", (W, H), 0)
    ImageDraw.Draw(mask).text((padx - bb[0], pady - bb[1]), text, font=f, fill=255, direction=direction, stroke_width=stroke)
    meta = {"dpi": dpi, "pt": pt, "px": size, "occluded": False, "stamp": False, "signature": False}
    # neighbour lines above/below (detector boxes are never perfect)
    if rng.random() < 0.25 * hard:
        g = Image.new("RGB", (W, H), paper); dd = ImageDraw.Draw(g)
        dd.text((padx - bb[0], pady - bb[1] - int(th * 1.25)), text[::-1] if rng.random() < 0.5 else text, font=f, fill=_ink(rng), direction=direction)
        img = Image.fromarray(np.minimum(np.asarray(img), np.asarray(g)))
        d = ImageDraw.Draw(img)
    # table rules at crop edges
    if rng.random() < 0.3:
        lw = rng.randint(1, 3); c = rng.randint(0, 90)
        if rng.random() < 0.5: d.line([0, pady // 3, W, pady // 3], fill=(c, c, c), width=lw)
        if rng.random() < 0.5: d.line([0, H - pady // 3, W, H - pady // 3], fill=(c, c, c), width=lw)
        if rng.random() < 0.4: d.line([padx // 3, 0, padx // 3, H], fill=(c, c, c), width=lw)
        if rng.random() < 0.4: d.line([W - padx // 3, 0, W - padx // 3, H], fill=(c, c, c), width=lw)
    # stamps and signatures (overlay with alpha)
    if rng.random() < 0.12 * hard or rng.random() < 0.06 * hard:
        ov = Image.new("RGBA", (W, H), (0, 0, 0, 0)); od = ImageDraw.Draw(ov)
        if rng.random() < 0.6:
            rad = int(th * rng.uniform(1.0, 2.5)); cx = rng.randint(0, W); cy = rng.randint(0, H)
            _stamp(rng, od, cx, cy, rad); meta["stamp"] = True
            ox0, ox1 = max(tb[0], cx - rad), min(tb[2], cx + rad)
            meta["occluded"] = (ox1 - ox0) > 0.08 * tw
        else:
            _signature(rng, od, (tb[0] + rng.uniform(0, tw / 2), 0, tb[2], H)); meta["signature"] = True
            meta["occluded"] = True
        img = Image.alpha_composite(img.convert("RGBA"), ov).convert("RGB")
    a = np.asarray(img).astype(np.float32)
    # uneven illumination
    if rng.random() < 0.3 * hard:
        gx = np.linspace(rng.uniform(0.75, 1.0), rng.uniform(0.9, 1.05), a.shape[1])[None, :, None]
        a = a * gx
    # ink bleed / thin
    img = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8))
    r = rng.random()
    if r < 0.12 * hard:
        img = img.filter(ImageFilter.MinFilter(3))
    elif r < 0.2 * hard and size > 24:
        img = img.filter(ImageFilter.MaxFilter(3))
    # geometry: skew, perspective (phone), curl
    if rng.random() < 0.5 * hard:
        ang = rng.uniform(-2.5, 2.5) * hard * min(1.0, 8.0 * H / W)  # long lines: smaller angle
        img = img.rotate(ang, resample=Image.BILINEAR, expand=True, fillcolor=paper)
        mask = mask.rotate(ang, resample=Image.BILINEAR, expand=True, fillcolor=0)
    if rng.random() < 0.15 * hard:
        # pad first so the source quad never cuts into the text (labels must stay exact)
        m = 0.06 * hard; w0, h0 = img.size; px_, py_ = int(w0 * m) + 2, int(h0 * m) + 2
        big = Image.new("RGB", (w0 + 2 * px_, h0 + 2 * py_), paper); big.paste(img, (px_, py_)); img = big
        bm = Image.new("L", img.size, 0); bm.paste(mask, (px_, py_)); mask = bm
        w, h = img.size
        q = [rng.uniform(0, px_), rng.uniform(0, py_), rng.uniform(0, px_), h - rng.uniform(0, py_),
             w - rng.uniform(0, px_), h - rng.uniform(0, py_), w - rng.uniform(0, px_), rng.uniform(0, py_)]
        img = img.transform((w, h), Image.QUAD, q, resample=Image.BILINEAR, fillcolor=paper)
        mask = mask.transform((w, h), Image.QUAD, q, resample=Image.BILINEAR, fillcolor=0)
    if rng.random() < 0.12 * hard:
        arr = np.asarray(img); h, w = arr.shape[:2]
        amp = rng.uniform(0.5, 2.5) * hard; per = rng.uniform(0.6, 2.0) * w
        out = np.empty_like(arr); ma = np.asarray(mask); mo = np.empty_like(ma)
        for x in range(w):
            sh = int(round(amp * math.sin(2 * math.pi * x / per)))
            out[:, x] = np.roll(arr[:, x], sh, axis=0); mo[:, x] = np.roll(ma[:, x], sh, axis=0)
        img = Image.fromarray(out); mask = Image.fromarray(mo)
    # low-dpi resample (fax / downscaled scan)
    if rng.random() < 0.25 * hard:
        s = rng.uniform(0.4, 0.75); w, h = img.size
        img = img.resize((max(8, int(w * s)), max(8, int(h * s))), Image.BILINEAR).resize((w, h), Image.BILINEAR)
    # blur
    r = rng.random()
    if r < 0.25 * hard:
        img = img.filter(ImageFilter.GaussianBlur(rng.uniform(0.3, 1.3) * hard))
    elif r < 0.32 * hard:
        k = rng.choice([3, 5]); img = img.filter(ImageFilter.BoxBlur(k / 4))
    a = np.asarray(img).astype(np.float32)
    if rng.random() < 0.4 * hard:
        a += np.random.default_rng(rng.randint(0, 2**31)).normal(0, rng.uniform(2, 14) * hard, a.shape[:2])[..., None]
    if rng.random() < 0.08 * hard:
        m = np.random.default_rng(rng.randint(0, 2**31)).random(a.shape[:2])
        a[m < 0.004] = 0; a[m > 0.996] = 255
    img = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8))
    if rng.random() < 0.15:
        img = img.convert("L").convert("RGB")
    if rng.random() < 0.5 * hard:
        b = io.BytesIO(); img.save(b, "JPEG", quality=rng.randint(25, 90)); b.seek(0)
        img = Image.open(b).convert("RGB")
    # detector-like crop around the transformed ink, random margin of ORIGINAL pixels (never cuts text)
    w, h = img.size
    x0, y0, x1, y1 = mask.point(lambda v: 255 if v > 40 else 0).getbbox() or (0, 0, w, h)
    mx = lambda: int(size * rng.uniform(0.08, 0.5)); my = lambda: int(size * rng.uniform(0.05, 0.35))
    img = img.crop((max(0, x0 - mx()), max(0, y0 - my()), min(w, x1 + mx()), min(h, y1 + my())))
    return np.asarray(img), meta
