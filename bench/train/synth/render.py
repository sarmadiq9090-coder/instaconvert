"""Render one text line to a degraded crop (what a text detector would hand the recogniser).

Degradations (all seeded): small sizes (8-10 pt at 150-300 dpi), bold/thin ink, paper tint,
uneven light, Gaussian/salt noise, blur and motion blur, JPEG, low-dpi resample, skew, perspective
and curl warps (phone photos), table rules at the crop edges, neighbour-line intrusion, and
overlapping stamps / signatures. A crop whose text is covered by a stamp or a signature is marked
occluded=True: the gate requires such reads to be either right or flagged (never a silent guess).

Optional, off by default (the frozen phase-1 gate calls render_line without them, and they draw no
random numbers when off, so its crops stay byte for byte the same):
  profile="phone"  a photo instead of a scan: keystone, curl, uneven light, vignette, cast shadow,
                   glare, colour cast, defocus, motion blur, sensor noise, moire, repeated JPEG;
  deco={...}       form line: dotted / dashed / ruled / boxed / comb field, or checkboxes;
  vfont=path       the filled value of a form line in another font;
  stamp={"p", "words", "sig"}  a lettered stamp or a long signature laid over the text.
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


def _measure(f, txt, direction):
    l, t, r, b = f.getbbox(txt, direction=direction, anchor="ls")
    return l, r - l


def _pen(rng):
    return (rng.randint(10, 40), rng.randint(20, 60), rng.randint(90, 160)) if rng.random() < 0.5 else _ink(rng)


def _leader(d, style, x0, x1, base, asc, desc, size, c, rng):
    w = max(1, size // 22)
    y = base + int(size * rng.uniform(0.08, 0.2))
    if style == "dotted":
        r = max(1, size / 26); step = size * rng.uniform(0.18, 0.4); x = x0
        while x < x1:
            d.ellipse([x - r, y - r, x + r, y + r], fill=c); x += step
    elif style == "dashed":
        n = size * rng.uniform(0.2, 0.45); x = x0
        while x < x1:
            d.line([x, y, min(x1, x + n), y], fill=c, width=w); x += n * 1.6
    elif style == "rule":
        d.line([x0, y, x1, y], fill=c, width=w)
    elif style == "box":
        d.rectangle([x0 - size * 0.15, base - asc, x1 + size * 0.15, base + desc], outline=c, width=w)


def _deco_canvas(text, deco, f, vf, rng, paper, size):
    """A form line with its field drawn. Same left-to-right order as visual(text), which
    make_rec_data.deco_ok() checks before asking for this. -> (image, text mask, text box)."""
    rtl = has_arabic(text)
    dirn = "rtl" if rtl else "ltr"
    padx, pady = int(size * rng.uniform(0.6, 1.4)), int(size * rng.uniform(0.6, 1.0))
    asc, desc = int(size * 1.05), int(size * 0.5)
    base = pady + asc
    ink, pen = _ink(rng), _pen(rng)
    c = (rng.randint(40, 130),) * 3
    ops, x = [], padx  # draw list in visual order
    if deco["style"] == "checkbox":
        box = int(size * 0.72)
        opts = deco["options"][::-1] if rtl else deco["options"]
        for mark, word in opts:
            if rtl:
                l, w = _measure(f, word, dirn); ops.append(("t", word, f, x - l, ink, dirn)); x += w + int(size * 0.35)
                ops.append(("b", mark, x, box)); x += box + int(size * rng.uniform(0.7, 1.6))
            else:
                ops.append(("b", mark, x, box)); x += box + int(size * 0.35)
                l, w = _measure(f, word, dirn); ops.append(("t", word, f, x - l, ink, dirn)); x += w + int(size * rng.uniform(0.7, 1.6))
    else:
        label, value, style = deco.get("label"), deco.get("value"), deco["style"]
        vdir = "rtl" if value and has_arabic(value) else "ltr"
        if style == "comb":
            cell = int(max(_measure(vf, ch, vdir)[1] for ch in value) * rng.uniform(1.25, 1.7)) + 2
            val_w = cell * len(value)
        else:
            cell, val_w = 0, _measure(vf, value, vdir)[1] if value else 0
        extra = int(size * (rng.uniform(0, 3) if value else rng.uniform(3, 10))) if style != "comb" else 0
        lab_w = _measure(f, label, dirn)[1] if label else 0
        gap = int(size * rng.uniform(0.3, 0.8)) if label else 0

        def put_label(x):
            if label:
                ops.append(("t", label, f, x - _measure(f, label, dirn)[0], ink, dirn))

        def put_field(x):
            ops.append(("l", style, x, x + val_w + extra, cell))
            if value:
                lift = int(size * rng.uniform(0, 0.12)); vx = x + int(rng.uniform(0, extra))
                if style == "comb":
                    for k, ch in enumerate(value):
                        l, w = _measure(vf, ch, vdir)
                        ops.append(("t", ch, vf, vx + k * cell + (cell - w) // 2 - l, pen, vdir))
                else:
                    ops.append(("t", value, vf, vx - _measure(vf, value, vdir)[0], pen, vdir, lift))
        if rtl:  # field on the left, label on the right
            put_field(x); x += val_w + extra + gap; put_label(x); x += lab_w
        else:
            put_label(x); x += lab_w + gap; put_field(x); x += val_w + extra
    W, H = x + padx, base + desc + pady
    img = Image.new("RGB", (W, H), paper); mask = Image.new("L", (W, H), 0)
    d, dm = ImageDraw.Draw(img), ImageDraw.Draw(mask)
    for op in [o for o in ops if o[0] == "l"] + [o for o in ops if o[0] != "l"]:  # leaders under the ink
        if op[0] == "l":
            _, st, x0, x1, cell = op
            if st == "comb":
                w = max(1, size // 22); n = (x1 - x0) // max(1, cell); full = rng.random() < 0.6
                for k in range(n + 1):
                    cx = x0 + k * cell; d.line([cx, base - (asc if full else asc // 3), cx, base + desc // 2], fill=c, width=w)
                d.line([x0, base + desc // 2, x1, base + desc // 2], fill=c, width=w)
                if full:
                    d.line([x0, base - asc, x1, base - asc], fill=c, width=w)
            else:
                _leader(d, st, x0, x1, base, asc, desc, size, c, rng)
            dm.line([x0, base, x1, base], fill=255, width=1)
        elif op[0] == "t":
            _, txt, fo, tx, col, dr, *lift = op
            y = base - (lift[0] if lift else 0)
            d.text((tx, y), txt, font=fo, fill=col, direction=dr, anchor="ls")
            dm.text((tx, y), txt, font=fo, fill=255, direction=dr, anchor="ls")
        else:
            _, mark, bx, box = op
            y0 = base - box; w = max(1, size // 18)
            d.rectangle([bx, y0, bx + box, base], outline=ink, width=w)
            dm.rectangle([bx, y0, bx + box, base], fill=255)
            if mark == "☑":
                d.line([(bx + box * 0.15, y0 + box * 0.55), (bx + box * 0.42, y0 + box * 0.85), (bx + box * 0.95, y0 + box * 0.05)], fill=pen, width=w + 1)
            elif mark == "☒":
                d.line([bx + box * 0.15, y0 + box * 0.15, bx + box * 0.85, y0 + box * 0.85], fill=pen, width=w + 1)
                d.line([bx + box * 0.85, y0 + box * 0.15, bx + box * 0.15, y0 + box * 0.85], fill=pen, width=w + 1)
    return img, mask, (padx, pady, W - padx, H - pady)


def _stamp_over(rng, img, tb, font_path, size, stamp):
    """A lettered stamp, or a long signature, across the text box. -> (image, {meta updates})."""
    x0, y0, x1, y1 = tb
    tw, th = max(1, x1 - x0), max(1, y1 - y0)
    W, H = img.size
    ov = Image.new("RGBA", (W, H), (0, 0, 0, 0)); od = ImageDraw.Draw(ov)
    if rng.random() < stamp.get("sig", 0.35):
        col = rng.choice([(20, 30, 120), (10, 10, 10), (30, 40, 90)])
        span = tw * rng.uniform(0.25, 1.0); x = x0 + rng.uniform(0, tw - span); n = rng.randint(10, 26)
        pts = [(x + span * k / n + rng.uniform(-size * 0.15, size * 0.15), rng.uniform(y0 - th * 0.3, y1 + th * 0.3)) for k in range(n + 1)]
        od.line(pts, fill=col + (rng.randint(170, 240),), width=max(1, int(size * rng.uniform(0.03, 0.08))), joint="curve")
        return Image.alpha_composite(img.convert("RGBA"), ov).convert("RGB"), {"signature": True, "occluded": True}
    rad = int(th * rng.uniform(1.1, 2.6)); cx = rng.randint(x0, x1); cy = rng.randint(y0, y1)
    col = rng.choice([(40, 60, 170), (170, 40, 50), (110, 40, 140), (30, 110, 70)])
    alpha = rng.randint(110, 215); w = max(2, rad // 12)
    if rng.random() < 0.65:
        od.ellipse([cx - rad, cy - rad, cx + rad, cy + rad], outline=col + (alpha,), width=w)
        od.ellipse([cx - rad * 0.78, cy - rad * 0.78, cx + rad * 0.78, cy + rad * 0.78], outline=col + (alpha,), width=max(1, w // 2))
    else:
        od.rectangle([cx - rad * 1.5, cy - rad * 0.7, cx + rad * 1.5, cy + rad * 0.7], outline=col + (alpha,), width=w)
    word = rng.choice(stamp["words"])
    fs = max(10, int(rad * rng.uniform(0.35, 0.6)))
    f = font(font_path, fs); dr = "rtl" if has_arabic(word) else "ltr"
    l, t, r, b = f.getbbox(word, direction=dr)
    lay = Image.new("RGBA", (r - l + 8, b - t + 8), (0, 0, 0, 0))
    ImageDraw.Draw(lay).text((4 - l, 4 - t), word, font=f, fill=col + (alpha,), direction=dr)
    lay = lay.rotate(rng.uniform(-22, 22), resample=Image.BILINEAR, expand=True)
    px, py = cx - lay.width // 2, cy - lay.height // 2
    cropx, cropy = max(0, -px), max(0, -py)  # alpha_composite refuses negative destinations
    ov.alpha_composite(lay.crop((cropx, cropy, min(lay.width, W - px), min(lay.height, H - py))), (max(0, px), max(0, py)))
    return Image.alpha_composite(img.convert("RGBA"), ov).convert("RGB"), {"stamp": True, "occluded": min(x1, cx + rad) - max(x0, cx - rad) > 0.08 * tw}


def _phone(img, mask, rng, size, paper, hard):
    """Phone-photo damage. Strengths scale with the glyph size, so small text stays legible."""
    gs = max(0.6, min(2.5, size / 30))  # blur radii are relative to the text, not to the image
    # keystone and slant: the page is not parallel to the sensor. Padding first: the source quad
    # never cuts into the text, so the label stays exact (the mask follows)
    w0, h0 = img.size
    px_, py_ = int(0.05 * w0) + 2, int(0.28 * h0) + 2
    big = Image.new("RGB", (w0 + 2 * px_, h0 + 2 * py_), paper); big.paste(img, (px_, py_)); img = big
    bm = Image.new("L", img.size, 0); bm.paste(mask, (px_, py_)); mask = bm
    w, h = img.size
    if rng.random() < 0.85:
        u = lambda a, b: rng.uniform(a, b) * hard
        q = [u(0, px_), u(0, py_), u(0, px_), h - u(0, py_), w - u(0, px_), h - u(0, py_), w - u(0, px_), u(0, py_)]
        img = img.transform((w, h), Image.QUAD, q, resample=Image.BICUBIC, fillcolor=paper)
        mask = mask.transform((w, h), Image.QUAD, q, resample=Image.BILINEAR, fillcolor=0)
    if rng.random() < 0.6:
        ang = rng.uniform(-3.5, 3.5) * hard * min(1.0, 8.0 * h / w)
        img = img.rotate(ang, resample=Image.BICUBIC, expand=True, fillcolor=paper)
        mask = mask.rotate(ang, resample=Image.BILINEAR, expand=True, fillcolor=0)
    if rng.random() < 0.3:  # page curl
        arr = np.asarray(img); ma = np.asarray(mask); h, w = arr.shape[:2]
        amp = rng.uniform(0.04, 0.16) * size * hard; per = rng.uniform(0.7, 2.5) * w; ph = rng.uniform(0, 6.28)
        sh = np.round(amp * np.sin(2 * math.pi * np.arange(w) / per + ph)).astype(int)
        out = np.empty_like(arr); mo = np.empty_like(ma)
        for x in range(w):
            out[:, x] = np.roll(arr[:, x], sh[x], axis=0); mo[:, x] = np.roll(ma[:, x], sh[x], axis=0)
        img = Image.fromarray(out); mask = Image.fromarray(mo)
    # distance: fewer sensor pixels on the text, then the phone's sharpening
    if rng.random() < 0.45 * hard:
        s = rng.uniform(0.5, 0.9); w, h = img.size
        img = img.resize((max(8, int(w * s)), max(8, int(h * s))), Image.BILINEAR).resize((w, h), Image.BICUBIC)
    if rng.random() < 0.55 * hard:  # defocus
        img = img.filter(ImageFilter.GaussianBlur(rng.uniform(0.25, 1.0) * gs * hard))
    a = np.asarray(img).astype(np.float32)
    h, w = a.shape[:2]
    if rng.random() < 0.3 * hard:  # hand shake: a short straight smear
        n = rng.randint(2, max(2, int(3 * gs))); ang = rng.uniform(0, math.pi); acc = a.copy()
        for k in range(1, n + 1):
            acc += np.roll(a, (int(round(k * math.sin(ang))), int(round(k * math.cos(ang)))), axis=(0, 1))
        a = acc / (n + 1)
    # light: a low-frequency field over the page
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    xn, yn = xx / max(1, w - 1), yy / max(1, h - 1)
    light = np.ones((h, w), np.float32)
    if rng.random() < 0.8:  # uneven light
        ax, ay = rng.uniform(-0.3, 0.3) * hard, rng.uniform(-0.25, 0.25) * hard
        light *= 1 + ax * (xn - 0.5) + ay * (yn - 0.5)
    if rng.random() < 0.3:  # vignette
        cx, cy = rng.uniform(0.2, 0.8), rng.uniform(0.2, 0.8)
        light *= 1 - rng.uniform(0.1, 0.35) * hard * ((xn - cx) ** 2 + (yn - cy) ** 2)
    if rng.random() < 0.5 * hard:  # shadow of the phone or a hand: dark half-plane, soft edge
        th_ = rng.uniform(0, 2 * math.pi)
        dist = (xx - rng.uniform(0, w)) * math.cos(th_) + (yy - rng.uniform(0, h)) * math.sin(th_)
        soft = max(1.0, rng.uniform(0.1, 1.2) * size)
        edge = np.clip(dist / soft * 0.5 + 0.5, 0, 1)
        light *= 1 - rng.uniform(0.2, 0.6) * hard * (edge * edge * (3 - 2 * edge))
    a *= light[..., None]
    if rng.random() < 0.12 * hard:  # glare: lifts the black ink too, so contrast falls
        cx, cy, rad = rng.uniform(0, w), rng.uniform(0, h), rng.uniform(0.5, 2.5) * size
        a += (rng.uniform(40, 110) * hard * np.exp(-(((xx - cx) ** 2 + (yy - cy) ** 2) / (2 * rad * rad))))[..., None]
    if rng.random() < 0.6:  # white balance
        a *= np.array([rng.uniform(0.88, 1.08), rng.uniform(0.95, 1.03), rng.uniform(0.85, 1.1)], np.float32)
    if rng.random() < 0.05:  # moire: a photo of a screen
        f_, ang = rng.uniform(0.15, 0.45), rng.uniform(0, math.pi)
        a += (rng.uniform(3, 9) * np.sin(f_ * (xx * math.cos(ang) + yy * math.sin(ang))))[..., None]
    g = np.random.default_rng(rng.randint(0, 2**31))
    if rng.random() < 0.75:  # sensor noise: luma, and some chroma
        a += g.normal(0, rng.uniform(1.5, 9) * hard, (h, w))[..., None]
        a += g.normal(0, rng.uniform(0.5, 3.5) * hard, (h, w, 3))
    img = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8))
    if rng.random() < 0.3 * hard:
        img = img.filter(ImageFilter.UnsharpMask(radius=max(1, gs), percent=rng.randint(60, 160), threshold=2))
    for _ in range(2 if rng.random() < 0.25 else 1):  # the camera, then perhaps a chat app
        if rng.random() < 0.9:
            b = io.BytesIO(); img.save(b, "JPEG", quality=rng.randint(35, 90)); b.seek(0)
            img = Image.open(b).convert("RGB")
    return img, mask


def _crop(img, mask, size, rng):
    """Detector-like crop around the transformed ink, random margin of ORIGINAL pixels (never cuts text)."""
    w, h = img.size
    x0, y0, x1, y1 = mask.point(lambda v: 255 if v > 40 else 0).getbbox() or (0, 0, w, h)
    mx = lambda: int(size * rng.uniform(0.08, 0.5)); my = lambda: int(size * rng.uniform(0.05, 0.35))
    return img.crop((max(0, x0 - mx()), max(0, y0 - my()), min(w, x1 + mx()), min(h, y1 + my())))


def render_line(text, font_path, rng: random.Random, lang="ar", hard=1.0, profile=None, deco=None, vfont=None, stamp=None):
    """-> (RGB uint8 array crop, meta dict). hard in [0, 1] scales degradation strength."""
    dpi = rng.choice([150, 200, 200, 300, 300, 300])
    pt = rng.choice([8, 9, 10, 10, 11, 12, 12, 14, 16, 18]) if rng.random() < 0.85 else rng.randint(20, 28)
    size = max(12, int(round(pt * dpi / 72)))
    f = font(font_path, size)
    direction = "rtl" if has_arabic(text) else "ltr"
    if deco:
        paper = _paper(rng)
        img, mask, tb = _deco_canvas(text, deco, f, font(vfont, size) if vfont else f, rng, paper, size)
        W, H = img.size; padx, pady = tb[0], tb[1]; tw, th = tb[2] - tb[0], tb[3] - tb[1]; bb = None
        d = ImageDraw.Draw(img)
    else:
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
    if rng.random() < 0.25 * hard and not deco:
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
    if stamp and rng.random() < stamp["p"]:
        img, upd = _stamp_over(rng, img, tb, font_path, size, stamp)
        meta.update(upd)
    if profile == "phone":
        img, mask = _phone(img, mask, rng, size, paper, hard if size >= 24 else hard * 0.7)
        return np.asarray(_crop(img, mask, size, rng)), meta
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
    return np.asarray(_crop(img, mask, size, rng)), meta
