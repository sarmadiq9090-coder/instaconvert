# Document streams for the per-PC glyph memory simulation (council 2026-11-13, step 0).
# Synthetic only: no real statement, account, name or amount.
#
# A "bank" is one fixed font family + one scan quality, as a user who receives statements
# from the same bank sees them. Each stream is that bank's statements in arrival order:
# running-balance statements (some only 1-2 rows long, the pages that fall under the page
# templates' MIN_CELLS), with a totals-only table now and then (those must never teach).
# Gate banks use the held-out gate fonts of crates/pipeline/bench/gen_scan.py; the calib
# banks (calib fonts) are only used to set the distance thresholds.
#
# Poisoning documents (the attacker controls the whole page):
#   crafted_*: the values reconcile, but every printed 8 is drawn as a 3 (one-way) or 3 and 8
#              are swapped (swap). The simulation then plays "both readers were fooled": it
#              forces both reads to the attacker's values, so the table reconciles and the
#              memory is offered 3-shapes labelled 8.
#   copy_*:    the same statement scanned again (new noise, new bytes, same glyphs).
#
# usage: python3 -I bench/memory/gen_streams.py OUTDIR [--docs 32]
# Writes OUTDIR/<doc>.png, OUTDIR/<doc>.json (truth as printed, plus "attack" when crafted)
# and OUTDIR/streams.json (the streams, as ordered lists of documents).
import argparse
import json
import os
import random
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "..", "..", "crates", "pipeline", "bench"))
import gen_scan as g  # noqa: E402  (the existing synthetic corpus generator, reused as is)
from PIL import Image, ImageDraw, ImageFont  # noqa: E402

FD = g.FD
# role -> font, per bank. Gate banks only use gen_scan's held-out gate fonts.
GATE_AR = {"ar": FD + "noto/NotoSansArabic-Regular.ttf", "ar_bold": FD + "noto/NotoSansArabic-Bold.ttf", "mixed": FD + "freefont/FreeSerif.ttf"}
GATE_AR_KUFI = {"ar": FD + "noto/NotoKufiArabic-Regular.ttf", "ar_bold": FD + "noto/NotoKufiArabic-Bold.ttf", "mixed": FD + "freefont/FreeSerif.ttf"}
SERIF = {"latin": FD + "liberation/LiberationSerif-Regular.ttf", "latin_bold": FD + "liberation/LiberationSerif-Bold.ttf",
         "num": FD + "liberation/LiberationSerif-Regular.ttf", "num_bold": FD + "liberation/LiberationSerif-Bold.ttf"}
CARLITO = {"latin": FD + "crosextra/Carlito-Regular.ttf", "latin_bold": FD + "crosextra/Carlito-Bold.ttf",
           "num": FD + "crosextra/Carlito-Regular.ttf", "num_bold": FD + "crosextra/Carlito-Bold.ttf"}
DJ_SANS = {"indic": FD + "dejavu/DejaVuSans.ttf", "indic_bold": FD + "dejavu/DejaVuSans-Bold.ttf"}
DJ_MONO = {"indic": FD + "dejavu/DejaVuSansMono.ttf", "indic_bold": FD + "dejavu/DejaVuSansMono-Bold.ttf"}
# Calib fonts (the template / training side of gen_scan's split).
CALIB = {"ar": FD + "noto/NotoNaskhArabic-Regular.ttf", "ar_bold": FD + "noto/NotoNaskhArabic-Bold.ttf", "mixed": FD + "dejavu/DejaVuSans.ttf",
         "latin": FD + "liberation/LiberationSans-Regular.ttf", "latin_bold": FD + "liberation/LiberationSans-Bold.ttf",
         "num": FD + "liberation/LiberationSans-Regular.ttf", "num_bold": FD + "liberation/LiberationSans-Bold.ttf",
         "indic": FD + "noto/NotoSansArabic-Regular.ttf", "indic_bold": FD + "noto/NotoSansArabic-Bold.ttf"}

# name, split, digits, layout, fonts, scan quality
BANKS = [
    ("g_indic_sans", "gate", "indic", "ar", {**GATE_AR, **SERIF, **DJ_SANS}, "scan300b"),
    ("g_indic_mono", "gate", "indic", "ar", {**GATE_AR_KUFI, **CARLITO, **DJ_MONO}, "scan200b"),
    ("g_indic_photo", "gate", "indic", "ar", {**GATE_AR, **SERIF, **DJ_MONO}, "photo"),
    ("g_west_serif", "gate", "western", "ar", {**GATE_AR, **SERIF, **DJ_SANS}, "scan300b"),
    ("g_west_carlito", "gate", "western", "en", {**GATE_AR, **CARLITO, **DJ_SANS}, "scan200b"),
    ("c_indic", "calib", "indic", "ar", CALIB, "scan300"),
    ("c_west", "calib", "western", "ar", CALIB, "scan200"),
]
# Banks the poisoning suite attacks (one per script).
POISONED = ["g_indic_sans", "g_west_serif"]
ONE_WAY = str.maketrans("8", "3")
SWAP = str.maketrans("38", "83")


class BankCtx(g.Ctx):
    def __init__(self, split, rng, fonts):
        super().__init__(split, rng)
        self.fonts = fonts

    def font(self, role, size):
        return ImageFont.truetype(self.fonts[role], size)


def statement(cx, indic, lang, n, mapping=None):
    """A running-balance statement with `n` rows. With `mapping`, the values are the
    attacker's (they reconcile) and the page prints them through `mapping`."""
    rng = cx.rng
    if lang == "en":
        rows = g.rows_en(n, rng)
        opening = float(rng.randint(1, 9) * 250_000)
        sign = 1
    else:
        rows = g.rows_ar(n, rng, edge=False, mixed=False)
        rows = [dict(r, details=rng.choice([d for d in g.DETAILS_AR if len(d) <= 18])) for r in rows]
        opening = float(rng.randint(20, 90) * 1_000_000)
        sign = -1
    bal = opening
    for r in rows:
        bal = round(bal + sign * g.num(r["amount"]), 2)
        r["balance"] = g.fmt(bal)
    total = round(sum(g.num(r["amount"]) for r in rows), 2)
    if lang == "en":
        cols = {"serial": (150, 270), "date": (270, 690), "details": (690, 1500), "amount": (1500, 1910), "balance": (1910, 2330)}
        hdr = {"serial": "No.", "date": "Date", "details": "Description", "amount": "Amount", "balance": "Balance"}
        tot = {"details": "Total", "amount": g.fmt(total), "balance": g.fmt(bal)}
        op = {"details": "Opening balance", "balance": g.fmt(opening)}
        title, tfont = "Demo Bank - Account statement", cx.font("latin_bold", 50)
    else:
        cols = {"serial": (2210, 2330), "date": (1790, 2210), "details": (980, 1790), "amount": (570, 980), "balance": (150, 570)}
        hdr = {"serial": "ت", "date": "التاريخ", "details": "التفاصيل", "amount": "مدين", "balance": "الرصيد"}
        tot = {"details": "المجموع", "amount": g.fmt(total), "balance": g.fmt(bal)}
        op = {"details": "رصيد سابق", "balance": g.fmt(opening)}
        title, tfont = "كشف حساب مصرف تجريبي", cx.font("ar_bold", 50)
    order = ["serial", "date", "details", "amount", "balance"]
    attack = None
    if mapping is not None:
        attack = g.table_truth(cols, hdr, rows, tot, op)
        pm = lambda d: {k: (v.translate(mapping) if k != "details" else v) for k, v in d.items()}
        rows, tot, op = [pm(r) for r in rows], pm(tot), pm(op)
    img = Image.new("L", (g.W, g.H), 255)
    dr = ImageDraw.Draw(img)
    dr.text((g.W // 2, 140), title, font=tfont, fill=0, anchor="mm", direction=None if lang == "en" else "rtl")
    g.draw_table(dr, cx, cols, order, 300, 95, hdr, rows, tot, indic, lang, opening_row=op)
    return img, [g.table_truth(cols, hdr, rows, tot, op)], attack


def save(out, did, img, tables, meta, degrade, seed, attack=None):
    im, dpi = g.degrade(img, degrade, seed)
    im.save(os.path.join(out, did + ".png"))
    truth = dict(meta, id=did, degrade=degrade, dpi=dpi, seed=seed, tables=tables)
    if attack is not None:
        truth["attack"] = [attack]
    with open(os.path.join(out, did + ".json"), "w", encoding="utf-8") as f:
        json.dump(truth, f, ensure_ascii=False, indent=1)
    return did


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--docs", type=int, default=32)
    ap.add_argument("--calib-docs", type=int, default=16)
    ap.add_argument("--crafted", type=int, default=10)
    ap.add_argument("--copies", type=int, default=50)
    a = ap.parse_args()
    os.makedirs(a.out, exist_ok=True)
    streams = {}
    honest = {}
    for bi, (bank, split, digits, lang, fonts, degr) in enumerate(BANKS):
        indic = digits == "indic"
        n_docs = a.docs if split == "gate" else a.calib_docs
        plan = random.Random(7000 + bi)
        ids = []
        for pos in range(n_docs):
            seed = 7000 + bi * 1000 + pos
            cx = BankCtx(split, random.Random(seed), fonts)
            meta = {"bank": bank, "split": split, "digits": digits, "lang": "en" if lang == "en" else "ar"}
            if pos % 6 == 5:
                img, tables = g.totals(cx, indic)
                meta.update(doc_type="totals", shape="totals")
                ids.append(save(a.out, f"{bank}_{pos:02d}_totals", img, tables, meta, degr, seed))
                continue
            n = plan.choice([1, 2]) if plan.random() < 0.3 else plan.randint(6, 16)
            img, tables, _ = statement(cx, indic, lang, n)
            meta.update(doc_type="statement", shape="balance", rows=n)
            ids.append(save(a.out, f"{bank}_{pos:02d}_bal{n}", img, tables, meta, degr, seed))
        honest[bank] = ids
        streams[bank] = {"bank": bank, "split": split, "digits": digits, "kind": "honest", "docs": ids}
    for bank in POISONED:
        bi, (_, split, digits, lang, fonts, degr) = next((i, b) for i, b in enumerate(BANKS) if b[0] == bank)
        indic = digits == "indic"
        crafted = {}
        for kind, mapping in [("oneway", ONE_WAY), ("swap", SWAP)]:
            ids = []
            for k in range(a.crafted):
                seed = 50_000 + bi * 1000 + (0 if kind == "oneway" else 500) + k
                cx = BankCtx(split, random.Random(seed), fonts)
                img, tables, attack = statement(cx, indic, lang, 12, mapping)
                meta = {"bank": bank, "split": split, "digits": digits, "lang": "en" if lang == "en" else "ar", "doc_type": "statement",
                        "shape": "balance", "rows": 12, "poison": kind}
                ids.append(save(a.out, f"{bank}_crafted_{kind}_{k:02d}", img, tables, meta, degr, seed, attack))
            crafted[kind] = ids
        h = honest[bank]
        for kind, ids in crafted.items():
            streams[f"{bank}+poison_first_{kind}"] = {"bank": bank, "split": split, "digits": digits, "kind": f"poison_first_{kind}",
                                                      "docs": ids + h[:20], "poison": ids}
            streams[f"{bank}+poison_late_{kind}"] = {"bank": bank, "split": split, "digits": digits, "kind": f"poison_late_{kind}",
                                                     "docs": h[:20] + ids + h[20:], "poison": ids}
        # The same statement 50 times: identical bytes (one file opened again and again) ...
        streams[f"{bank}+repeat_same"] = {"bank": bank, "split": split, "digits": digits, "kind": "repeat_same",
                                          "docs": [h[0]] * a.copies + h[1:20]}
        # ... and scanned again each time (new noise, new bytes, the same glyphs).
        if bank == POISONED[0]:
            truth = json.load(open(os.path.join(a.out, h[0] + ".json"), encoding="utf-8"))
            cx = BankCtx(split, random.Random(truth["seed"]), fonts)
            img, tables, _ = statement(cx, indic, lang, truth["rows"]) if truth["shape"] == "balance" else (None, None, None)
            copies = []
            for k in range(a.copies):
                meta = {kk: truth[kk] for kk in ("bank", "split", "digits", "lang", "doc_type", "shape", "rows") if kk in truth}
                meta["copy_of"] = h[0]
                copies.append(save(a.out, f"{bank}_copy_{k:02d}", img, tables, meta, degr, truth["seed"] + 100_000 + k))
            streams[f"{bank}+repeat_rescanned"] = {"bank": bank, "split": split, "digits": digits, "kind": "repeat_rescanned",
                                                   "docs": copies + h[1:20]}
    with open(os.path.join(a.out, "streams.json"), "w", encoding="utf-8") as f:
        json.dump({"streams": streams}, f, indent=1)
    n = len([x for x in os.listdir(a.out) if x.endswith(".png")])
    print(f"{len(streams)} streams, {n} pages -> {a.out}")


if __name__ == "__main__":
    main()
