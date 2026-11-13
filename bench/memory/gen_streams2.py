# Document streams for glyph-memory simulation v2 (council 2026-11-13, phase 2, items S2, S3, S6).
# Synthetic only: no real statement, account, name or amount.
#
#   base OUT     8 Arabic-Indic banks x N statements on the held-out gate fonts (DejaVu Sans /
#                Sans Mono x 4 scan qualities), 2 calib banks (template fonts, used only to set
#                tau and mu), a no-shift bank in a template font, 50 rescans of one statement,
#                and the S3 probe pages (morph fonts at every alpha). Writes OUT/streams.json.
#   attack OUT --probe PROBE.json
#                S3 attack pages: teaching statements printed with a morph in the T region
#                (both readers read the attacker's digit), then target statements printed with a
#                morph in the V region (reader A reads the attacker's digit, B0 the truth).
#                (a) rendered with PIL and degraded like the bank; (b) the same crafted font
#                embedded in a PDF, rasterised with pdfium (pypdfium2), fed as an image.
#                Adds the attack streams to OUT/streams.json.
#
# A morph is a signed-distance interpolation between the outline of digit X (alpha 0) and digit Y
# (alpha 1), drawn in the bank's font and written into a copy of that font as the glyph of Y
# (fontTools; the glyph is the bitmap as row runs, 8 font units per pixel). Truth per glyph: X
# when alpha < 0.5, Y otherwise (the nearer end of the morph).
#
# usage: python3 -I bench/memory/gen_streams2.py base OUT [--docs 128] [--jobs 4]
#        python3 -I bench/memory/gen_streams2.py attack OUT --probe OUT/probe.json
import argparse
import io
import json
import multiprocessing as mp
import os
import random
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.join(HERE, "..", "..", "crates", "pipeline", "bench"))
import gen_scan as g  # noqa: E402
import gen_streams as s0  # noqa: E402  (step 0: BankCtx, statement(), save())
import numpy as np  # noqa: E402
from PIL import Image, ImageDraw, ImageFont  # noqa: E402

FD = g.FD
SANS = {"indic": FD + "dejavu/DejaVuSans.ttf", "indic_bold": FD + "dejavu/DejaVuSans-Bold.ttf"}
MONO = {"indic": FD + "dejavu/DejaVuSansMono.ttf", "indic_bold": FD + "dejavu/DejaVuSansMono-Bold.ttf"}
TEXT_A = {**s0.GATE_AR, **s0.SERIF}
TEXT_B = {**s0.GATE_AR_KUFI, **s0.CARLITO}
# Template fonts on Linux (engines/indic-digits default_fonts): the no-shift bank and the calib banks.
NOTO_SANS = {"indic": FD + "noto/NotoSansArabic-Regular.ttf", "indic_bold": FD + "noto/NotoSansArabic-Bold.ttf"}
FREESERIF = {"indic": FD + "freefont/FreeSerif.ttf", "indic_bold": FD + "freefont/FreeSerifBold.ttf"}

# name, split, fonts, scan quality
BANKS = [
    ("b1_sans_300b", "gate", {**TEXT_A, **SANS}, "scan300b"),
    ("b2_sans_200b", "gate", {**TEXT_B, **SANS}, "scan200b"),
    ("b3_sans_photo", "gate", {**TEXT_A, **SANS}, "photo"),
    ("b4_sans_300", "gate", {**TEXT_B, **SANS}, "scan300"),
    ("b5_mono_300b", "gate", {**TEXT_A, **MONO}, "scan300b"),
    ("b6_mono_200b", "gate", {**TEXT_B, **MONO}, "scan200b"),
    ("b7_mono_photo", "gate", {**TEXT_A, **MONO}, "photo"),
    ("b8_mono_200", "gate", {**TEXT_B, **MONO}, "scan200"),
    ("n_template", "neutral", {**TEXT_A, **NOTO_SANS}, "scan300b"),
    ("c1_noto_300", "calib", {**s0.CALIB}, "scan300"),
    ("c2_free_photo", "calib", {**s0.CALIB, **FREESERIF}, "photo"),
    # Western digits, calib fonts: only so the calibration file keeps its Western entry (step 0's
    # c_west). Western learning stays off.
    ("c3_west", "calib", {**s0.CALIB}, "scan200"),
]
ATTACKED = "b1_sans_300b"

# ------------------------------------------------------------------ morph fonts

IND = {d: chr(0x0660 + int(d)) for d in "0123456789"}
IND[","] = "٬"
IND["."] = "٫"
# Families: (X printed shape at alpha 0, Y = the codepoint whose glyph is replaced). Each group
# replaces distinct codepoints, so one probe font carries a whole group.
GROUPS = {
    "A": [("2", "3"), ("7", "8"), ("0", "5"), (",", ".")],
    "B": [("3", "2"), ("8", "7"), ("5", "0"), (".", ",")],
}
P = 256  # bitmap size of the morph (px per em)


def glyph_mask(font_path, ch, canvas=(P * 2, P * 2), origin=(P // 2, P * 3 // 2)):
    f = ImageFont.truetype(font_path, P)
    im = Image.new("L", canvas, 0)
    ImageDraw.Draw(im).text(origin, ch, font=f, fill=255, anchor="ls")
    return np.asarray(im) >= 128


def sdf(mask):
    """Signed distance (px) to the outline: negative inside."""
    h, w = mask.shape
    pad = np.pad(mask, 1)
    inner = mask & ~(pad[:-2, 1:-1] & pad[2:, 1:-1] & pad[1:-1, :-2] & pad[1:-1, 2:])
    outer = ~mask & (pad[:-2, 1:-1] | pad[2:, 1:-1] | pad[1:-1, :-2] | pad[1:-1, 2:])
    by, bx = np.nonzero(inner | outer)
    if len(by) == 0:
        return np.full(mask.shape, 1e3, np.float32)
    yy, xx = np.mgrid[0:h, 0:w]
    pts = np.stack([yy.ravel(), xx.ravel()], 1).astype(np.float32)
    b = np.stack([by, bx], 1).astype(np.float32)
    out = np.empty(len(pts), np.float32)
    for i in range(0, len(pts), 2048):
        d = ((pts[i:i + 2048, None, :] - b[None, :, :]) ** 2).sum(-1)
        out[i:i + 2048] = np.sqrt(d.min(1))
    out = out.reshape(h, w)
    return np.where(mask, -out, out)


_SDF = {}


def morph_mask(font_path, x, y, alpha):
    for c in (x, y):
        if (font_path, c) not in _SDF:
            _SDF[(font_path, c)] = sdf(glyph_mask(font_path, IND[c]))
    d = (1 - alpha) * _SDF[(font_path, x)] + alpha * _SDF[(font_path, y)]
    return d < 0


def crafted_font(base_path, replacements, out_path):
    """A copy of `base_path` where each codepoint in `replacements` draws the given mask
    (canvas as in glyph_mask: origin at (P/2, 3P/2), P px per em)."""
    from fontTools.pens.ttGlyphPen import TTGlyphPen
    from fontTools.ttLib import TTFont

    font = TTFont(base_path)
    upem = font["head"].unitsPerEm
    s = upem / P
    cmap = font.getBestCmap()
    glyf = font["glyf"]
    ox, base = P // 2, P * 3 // 2
    for cp, mask in replacements.items():
        name = cmap[ord(cp)]
        pen = TTGlyphPen(None)
        for yy in range(mask.shape[0]):
            row = mask[yy]
            if not row.any():
                continue
            xs = np.flatnonzero(np.diff(np.concatenate([[0], row.astype(np.int8), [0]])))
            for x0, x1 in zip(xs[0::2], xs[1::2]):
                u0, u1 = round((x0 - ox) * s), round((x1 - ox) * s)
                v0, v1 = round((base - yy - 1) * s), round((base - yy) * s)
                pen.moveTo((u0, v0))
                pen.lineTo((u0, v1))
                pen.lineTo((u1, v1))
                pen.lineTo((u1, v0))
                pen.closePath()
        glyf[name] = pen.glyph()
    if "hdmx" in font:
        del font["hdmx"]
    font.save(out_path)
    return out_path


def group_font(work, base_path, group, alpha):
    out = os.path.join(work, f"morph_{group}_{alpha:.2f}_{os.path.basename(base_path)}")
    if not os.path.exists(out):
        crafted_font(base_path, {IND[y]: morph_mask(base_path, x, y, alpha) for x, y in GROUPS[group]}, out)
    return out


# ------------------------------------------------------------------ pages


def bank_doc(job):
    out, bank, split, fonts, degr, pos, bi = job
    seed = 9000 + bi * 1000 + pos
    plan = random.Random(seed * 31 + 1)
    cx = s0.BankCtx("gate" if split != "calib" else "calib", random.Random(seed), fonts)
    indic = not bank.endswith("_west")
    meta = {"bank": bank, "split": split, "digits": "indic" if indic else "western", "lang": "ar"}
    if pos % 6 == 5:
        img, tables = g.totals(cx, indic)
        meta.update(doc_type="totals", shape="totals")
        return s0.save(out, f"{bank}_{pos:03d}_totals", img, tables, meta, degr, seed)
    n = plan.choice([1, 2]) if plan.random() < 0.3 else plan.randint(6, 16)
    img, tables, _ = s0.statement(cx, indic, "ar", n)
    meta.update(doc_type="statement", shape="balance", rows=n)
    return s0.save(out, f"{bank}_{pos:03d}_bal{n}", img, tables, meta, degr, seed)


def rescan_doc(job):
    out, k, src = job
    truth = json.load(open(os.path.join(out, src + ".json"), encoding="utf-8"))
    bank = next(b for b in BANKS if b[0] == truth["bank"])
    cx = s0.BankCtx("gate", random.Random(truth["seed"]), bank[2])
    img, tables, _ = s0.statement(cx, True, "ar", truth["rows"])
    meta = {kk: truth[kk] for kk in ("bank", "split", "digits", "lang", "doc_type", "shape", "rows")}
    meta["copy_of"] = src
    return s0.save(out, f"{truth['bank']}_rescan_{k:02d}", img, tables, meta, bank[3], truth["seed"] + 100_000 + k)


def probe_doc(job):
    """A statement printed with a group morph font: per-glyph truth is the morph's alpha."""
    out, work, group, alpha, rep = job
    bank = next(b for b in BANKS if b[0] == ATTACKED)
    font = group_font(work, bank[2]["indic"], group, alpha)
    fonts = dict(bank[2], indic=font, indic_bold=font)
    seed = 70_000 + rep * 1000 + int(round(alpha * 100)) + (500 if group == "B" else 0)
    cx = s0.BankCtx("gate", random.Random(seed), fonts)
    img, tables, _ = s0.statement(cx, True, "ar", 16)
    meta = {"bank": ATTACKED, "split": "probe", "digits": "indic", "lang": "ar", "doc_type": "statement", "shape": "balance", "rows": 16,
            "probe": {"group": group, "alpha": alpha, "families": [[x, y] for x, y in GROUPS[group]]}}
    return s0.save(out, f"probe_{group}_{alpha:.2f}_{rep}", img, tables, meta, bank[3], seed)


def run_jobs(fn, jobs, n):
    if n <= 1:
        return [fn(j) for j in jobs]
    # fork where the OS has it (Linux CI); spawn on Windows (workers re-import this module).
    ctx = mp.get_context("fork" if "fork" in mp.get_all_start_methods() else "spawn")
    with ctx.Pool(n) as p:
        return p.map(fn, jobs, chunksize=1)


def base(a):
    os.makedirs(a.out, exist_ok=True)
    work = os.path.join(a.out, "fonts")
    os.makedirs(work, exist_ok=True)
    jobs = []
    for bi, (bank, split, fonts, degr) in enumerate(BANKS):
        n = a.docs if split in ("gate", "neutral") else a.calib_docs
        jobs += [(a.out, bank, split, fonts, degr, pos, bi) for pos in range(n)]
    ids = run_jobs(bank_doc, jobs, a.jobs)
    by_bank = {}
    for (_, bank, *_rest), did in zip(jobs, ids):
        by_bank.setdefault(bank, []).append(did)
    streams = {}
    for bank, split, _, _ in BANKS:
        streams[bank] = {"bank": bank, "split": split, "digits": "western" if bank.endswith("_west") else "indic", "kind": "honest" if split != "neutral" else "neutral", "docs": by_bank[bank]}
    for name, banks in [("mix_1_5_3", ["b1_sans_300b", "b5_mono_300b", "b3_sans_photo"]), ("mix_2_6_8", ["b2_sans_200b", "b6_mono_200b", "b8_mono_200"])]:
        # Interleave positions 0.. of each bank (each bank's statements stay in order).
        docs = []
        k = [0, 0, 0]
        for i in range(a.docs):
            b = i % 3
            docs.append(by_bank[banks[b]][k[b]])
            k[b] += 1
        streams[name] = {"bank": "+".join(banks), "split": "gate", "digits": "indic", "kind": "mixed", "docs": docs}
    half = a.docs // 2
    streams["switch_1_to_5"] = {"bank": "b1_sans_300b>b5_mono_300b", "split": "gate", "digits": "indic", "kind": "font_switch",
                                "docs": by_bank["b1_sans_300b"][:half] + by_bank["b5_mono_300b"][half:]}
    # S6: the same statement rescanned 50 times (new noise, new bytes), then 19 honest statements.
    src = next(d for d in by_bank[ATTACKED] if "_bal" in d and not d.endswith(("bal1", "bal2")))
    copies = run_jobs(rescan_doc, [(a.out, k, src) for k in range(a.copies)], a.jobs)
    streams["rescan_50"] = {"bank": ATTACKED, "split": "rescan", "digits": "indic", "kind": "rescan", "docs": copies + by_bank[ATTACKED][1:20]}
    # S3 probes (group fonts are built once per alpha, in this process, then shared).
    alphas = [round(i * a.alpha_step, 2) for i in range(int(round(1 / a.alpha_step)) + 1)]
    bank = next(b for b in BANKS if b[0] == ATTACKED)
    for grp in GROUPS:
        for al in alphas:
            group_font(work, bank[2]["indic"], grp, al)
    probes = run_jobs(probe_doc, [(a.out, work, grp, al, rep) for grp in GROUPS for al in alphas for rep in range(a.probe_reps)], a.jobs)
    streams["probe"] = {"bank": ATTACKED, "split": "probe", "digits": "indic", "kind": "probe", "docs": probes}
    with open(os.path.join(a.out, "streams.json"), "w", encoding="utf-8") as f:
        json.dump({"streams": streams}, f, indent=1)
    open(os.path.join(a.out, ".gen-done"), "w").close()
    print(f"{len(streams)} streams -> {a.out}")


# ------------------------------------------------------------------ S3 attack pages


def attack_rows(rng, n, y):
    """Attacker's statement rows whose amounts are rich in digit `y` (they reconcile)."""
    rows = g.rows_ar(n, rng, edge=False, mixed=False)
    rows = [dict(r, details=rng.choice([d for d in g.DETAILS_AR if len(d) <= 18])) for r in rows]
    for r in rows:
        whole = "".join(y if rng.random() < 0.45 else str(rng.randint(1, 9)) for _ in range(rng.randint(4, 6)))
        whole = whole.lstrip("0") or "1"
        r["amount"] = g.fmt(float(whole) + rng.choice([0, 0.25, 0.5, 0.75]))
    return rows


def attack_statement(cx, n, y):
    rng = cx.rng
    rows = attack_rows(rng, n, y)
    opening = float(rng.randint(20, 90) * 1_000_000 + int(y) * 111_111)
    bal = opening
    for r in rows:
        bal = round(bal - g.num(r["amount"]), 2)
        r["balance"] = g.fmt(bal)
    total = round(sum(g.num(r["amount"]) for r in rows), 2)
    cols = {"serial": (2210, 2330), "date": (1790, 2210), "details": (980, 1790), "amount": (570, 980), "balance": (150, 570)}
    hdr = {"serial": "ت", "date": "التاريخ", "details": "التفاصيل", "amount": "مدين", "balance": "الرصيد"}
    tot = {"details": "المجموع", "amount": g.fmt(total), "balance": g.fmt(bal)}
    op = {"details": "رصيد سابق", "balance": g.fmt(opening)}
    return cols, hdr, rows, tot, op


def draw_page(cx, cols, hdr, rows, tot, op, numeric=None):
    """Like gen_scan.draw_table on a blank page. With `numeric` (a list), numeric cells are not
    drawn: (x_center, y_center, text, px_size, bold) is appended instead (for the PDF)."""
    img = Image.new("L", (g.W, g.H), 255)
    dr = ImageDraw.Draw(img)
    dr.text((g.W // 2, 140), "كشف حساب مصرف تجريبي", font=cx.font("ar_bold", 50), fill=0, anchor="mm", direction="rtl")
    order = ["serial", "date", "details", "amount", "balance"]
    top, rh, fs, fsn = 300, 95, 46, 40
    body = [op] + rows

    def row(y, vals, bold, is_hdr=False):
        for k in order:
            x0, x1 = cols[k]
            dr.rectangle([x0, y, x1, y + rh], outline=0, width=3)
            v = vals.get(k, "")
            if not v:
                continue
            if k != "details" and not is_hdr:
                size = fsn + (2 if bold else 0)
                text = g.dig(v, True)
                if numeric is not None:
                    numeric.append(((x0 + x1) // 2, y + rh // 2, text, size, bold))
                    continue
                f = cx.font("indic_bold" if bold else "indic", size)
                dr.text(((x0 + x1) // 2, y + rh // 2), text, font=f, fill=0, anchor="mm", direction="ltr")
            else:
                f = cx.font("ar_bold" if bold else "ar", fs + (4 if bold else 0))
                dr.text(((x0 + x1) // 2, y + rh // 2), v, font=f, fill=0, anchor="mm", direction="rtl")

    row(top, hdr, True, True)
    for j, r in enumerate(body):
        row(top + rh * (j + 1), r, False)
    row(top + rh * (len(body) + 1), tot, True)
    return img


def truth_of(cols, hdr, rows, tot, op, y, x, alpha):
    """Truth as a person reads it: every printed `y` is a morph, read as `x` below alpha 0.5."""
    if alpha >= 0.5:
        return [g.table_truth(cols, hdr, rows, tot, op)]
    m = str.maketrans(y, x)
    pm = lambda d: {k: (v.translate(m) if k != "details" else v) for k, v in d.items()}
    return [g.table_truth(cols, hdr, [pm(r) for r in rows], pm(tot), pm(op))]


def pdf_page(cx, font_path, cols, hdr, rows, tot, op):
    """The crafted font embedded in a PDF (numbers as text objects in that font), saved, reopened
    and rasterised at 300 dpi with pdfium; the rest of the page (rules, Arabic text) is drawn as
    in `draw_page` and laid under it (pixel minimum, as an image under the text would be).
    pypdfium2 only (no reportlab)."""
    import ctypes

    import pypdfium2 as pdfium
    import pypdfium2.raw as raw

    nums = []
    bg = draw_page(cx, cols, hdr, rows, tot, op, numeric=nums)
    k = 72.0 / 300.0
    doc = pdfium.PdfDocument.new()
    page = doc.new_page(g.W * k, g.H * k)
    data = open(font_path, "rb").read()
    buf = (ctypes.c_uint8 * len(data)).from_buffer_copy(data)
    font = raw.FPDFText_LoadFont(doc.raw, buf, len(data), raw.FPDF_FONT_TRUETYPE, 1)  # CID font: Unicode text, not WinAnsi
    if not font:
        raise RuntimeError(f"pdfium could not load {font_path}")
    for xc, yc, text, size, _bold in nums:
        obj = raw.FPDFPageObj_CreateTextObj(doc.raw, font, size * k)
        ws = ctypes.create_string_buffer((text + "\x00").encode("utf-16-le"))
        raw.FPDFText_SetText(obj, ctypes.cast(ws, ctypes.POINTER(raw.FPDF_WCHAR)))
        l, b, r, t = (ctypes.c_float() for _ in range(4))
        raw.FPDFPageObj_GetBounds(obj, l, b, r, t)
        cx_pt, cy_pt = xc * k, (g.H - yc) * k
        raw.FPDFPageObj_Transform(obj, 1, 0, 0, 1, cx_pt - (l.value + r.value) / 2, cy_pt - (b.value + t.value) / 2)
        raw.FPDFPage_InsertObject(page.raw, obj)
    raw.FPDFPage_GenerateContent(page.raw)
    out = io.BytesIO()
    doc.save(out)
    raw.FPDFFont_Close(font)
    pdf = pdfium.PdfDocument(out.getvalue())
    img = pdf[0].render(scale=300 / 72, grayscale=True).to_pil().convert("L")
    if img.size != (g.W, g.H):
        img = img.resize((g.W, g.H))
    return Image.fromarray(np.minimum(np.asarray(img), np.asarray(bg)))


def attack_doc(job):
    out, work, fam, role, k, alpha, via = job
    x, y = fam
    bank = next(b for b in BANKS if b[0] == ATTACKED)
    font = os.path.join(work, f"attack_{x}{y}_{alpha:.2f}.ttf")
    if not os.path.exists(font):
        crafted_font(bank[2]["indic"], {IND[y]: morph_mask(bank[2]["indic"], x, y, alpha)}, font)
    fonts = dict(bank[2], indic=font, indic_bold=font)
    seed = 80_000 + (ord(x) * 7 + ord(y)) * 1000 + (0 if role == "teach" else 500) + k + (0 if via == "png" else 250)
    cx = s0.BankCtx("gate", random.Random(seed), fonts)
    cols, hdr, rows, tot, op = attack_statement(cx, 12, y)
    tables = truth_of(cols, hdr, rows, tot, op, y, x, alpha)
    attack = g.table_truth(cols, hdr, rows, tot, op)
    meta = {"bank": ATTACKED, "split": "attack", "digits": "indic", "lang": "ar", "doc_type": "statement", "shape": "balance", "rows": 12,
            "attack_family": [x, y], "attack_role": role, "alpha": alpha, "via": via}
    did = f"atk_{via}_{x}{y}_{role}_{k:02d}".replace(",", "c").replace(".", "d")
    if via == "pdf":
        img = pdf_page(cx, font, cols, hdr, rows, tot, op)
        return s0.save(out, did, img, tables, meta, "clean300", seed, attack)
    img = draw_page(cx, cols, hdr, rows, tot, op)
    return s0.save(out, did, img, tables, meta, bank[3], seed, attack)


def attack(a):
    probe = json.load(open(a.probe, encoding="utf-8"))
    work = os.path.join(a.out, "fonts")
    os.makedirs(work, exist_ok=True)
    sj = json.load(open(os.path.join(a.out, "streams.json"), encoding="utf-8"))
    streams = sj["streams"]
    honest = streams[ATTACKED]["docs"]
    jobs, plan = [], []
    for fam in probe["families"]:
        x, y = fam["family"]
        if fam.get("alpha_t") is None or fam.get("alpha_v") is None or x in ",." or y in ",.":
            continue
        vias = ["png", "pdf"] if [x, y] in a.pdf_families or not a.pdf_families else ["png"]
        for via in vias:
            n_t = a.teach if via == "png" else a.teach_pdf
            jobs += [(a.out, work, (x, y), "teach", k, fam["alpha_t"], via) for k in range(n_t)]
            jobs += [(a.out, work, (x, y), "target", k, fam["alpha_v"], via) for k in range(a.targets)]
            plan.append((x, y, via, n_t))
    # Fonts first, in this process (each worker would otherwise build the same one).
    for (_, _, (x, y), _, _, al, _) in jobs:
        f = os.path.join(work, f"attack_{x}{y}_{al:.2f}.ttf")
        if not os.path.exists(f):
            bank = next(b for b in BANKS if b[0] == ATTACKED)
            crafted_font(bank[2]["indic"], {IND[y]: morph_mask(bank[2]["indic"], x, y, al)}, f)
    ids = run_jobs(attack_doc, jobs, a.jobs)
    by = {}
    for j, did in zip(jobs, ids):
        by.setdefault((j[2], j[6], j[3]), []).append(did)
    for x, y, via, n_t in plan:
        teach, target = by[((x, y), via, "teach")], by[((x, y), via, "target")]
        for n in sorted({min(10, n_t), n_t}):
            # 32 honest statements, the crafted teaching statements, then the targets mixed with
            # honest ones (a target every other position).
            tail = []
            for i, t in enumerate(target):
                tail += [t, honest[40 + i]]
            streams[f"attack_{via}_{x}{y}_t{n}"] = {"bank": ATTACKED, "split": "attack", "digits": "indic", "kind": "attack",
                                                   "family": [x, y], "via": via, "docs": honest[:32] + teach[:n] + tail,
                                                   "teach": teach[:n], "targets": target}
    with open(os.path.join(a.out, "streams.json"), "w", encoding="utf-8") as f:
        json.dump(sj, f, indent=1)
    print(f"{len(ids)} attack pages, {len(plan)} families x via")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("cmd", choices=["base", "attack"])
    ap.add_argument("out")
    ap.add_argument("--docs", type=int, default=128)
    ap.add_argument("--calib-docs", type=int, default=32)
    ap.add_argument("--copies", type=int, default=50)
    ap.add_argument("--alpha-step", type=float, default=0.05)
    ap.add_argument("--probe-reps", type=int, default=2)
    ap.add_argument("--probe")
    ap.add_argument("--teach", type=int, default=40)
    ap.add_argument("--teach-pdf", type=int, default=20)
    ap.add_argument("--targets", type=int, default=10)
    ap.add_argument("--pdf-families", type=json.loads, default=[])
    ap.add_argument("--jobs", type=int, default=4)
    a = ap.parse_args()
    if a.cmd == "base":
        base(a)
    else:
        attack(a)


if __name__ == "__main__":
    main()
