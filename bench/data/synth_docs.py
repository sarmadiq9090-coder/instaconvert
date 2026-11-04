"""Phase-1 synthetic documents with exact labels: statement, invoice, letter, memo (ar / en / mixed).

Used by build_batch.py; can also be run alone for a preview:
    python -I bench/data/synth_docs.py FONT_DIR CORPUS_DIR NAMES_DIR OUT_DIR --n 4 --seed 1

Everything drawn is recorded: every text line (logical text, visual text, line + word boxes),
blocks (letterhead, title, key_value, body, table, signature, stamp, cc, footer) and tables
(cells with logical row/col, spans, boxes, text). Text inside stamps is marked `ignore`.

Running text (letter/memo bodies, subjects) comes from the licensed corpus (corpus.py), split by
corpus document, so gate pages never reuse training text. Names/cities come from Wikidata (CC0).
Field labels and item names below (~150 short standard phrases) are part of this generator's
code, written by the Claude session that wrote the generator (like bench/gen/textpdf.py). They are
flagged in SOURCES.md for the owner's ruling; all running text comes from licensed corpora.
"""
import argparse, csv, datetime, hashlib, json, pathlib, random, re, sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))  # sibling modules (scripts run with -I)
from PIL import Image, ImageDraw
import fonts as F
import textlib as T
import numwords

# ---------- vocabulary (short field labels) ----------
ITEMS = [("ورق طباعة A4 (كرتون)", "A4 copy paper (box)"), ("حبر طابعة HP 85A", "HP 85A toner"),
         ("كرسي مكتب دوار", "Swivel office chair"), ("مكتب خشبي", "Wooden desk"), ("حاسبة مكتبية", "Desk calculator"),
         ("خدمة صيانة مولدة", "Generator maintenance"), ("أجور نقل بضاعة", "Freight charges"),
         ("اشتراك إنترنت شهري", "Monthly internet subscription"), ("كابل شبكة Cat6", "Cat6 network cable"),
         ("شاشة Dell 24 بوصة", "Dell 24-inch monitor"), ("لوحة مفاتيح عربي/إنكليزي", "Arabic/English keyboard"),
         ("ملفات بلاستيكية", "Plastic folders"), ("أقلام جاف (علبة)", "Ballpoint pens (box)"),
         ("مكيف هواء 1.5 طن", "1.5-ton air conditioner"), ("خدمة تنظيف", "Cleaning service"),
         ("إيجار قاعة اجتماعات", "Meeting room rental"), ("ترخيص Microsoft 365", "Microsoft 365 licence"),
         ("طابعة Canon", "Canon printer"), ("قرص صلب SSD 1TB", "SSD 1TB drive"), ("ماء شرب (كارتون)", "Drinking water (carton)"),
         ("وقود مولدة (لتر)", "Generator fuel (litre)"), ("صيانة سيارة الشركة", "Company car service"),
         ("تصميم شعار", "Logo design"), ("أجور استشارة", "Consulting fee"), ("بطاريات UPS", "UPS batteries")]
DETAILS = [("إيداع نقدي", "Cash deposit"), ("سحب نقدي", "Cash withdrawal"), ("حوالة واردة من {n}", "Incoming transfer from {n}"),
           ("حوالة صادرة إلى {n}", "Outgoing transfer to {n}"), ("رواتب الموظفين", "Staff salaries"),
           ("عمولة مصرفية", "Bank charges"), ("تسديد فاتورة كهرباء", "Electricity bill payment"), ("صك رقم {c}", "Cheque no. {c}"),
           ("إيجار المخزن", "Warehouse rent"), ("شراء مواد مكتبية", "Office supplies purchase"), ("فاتورة INV-{c}", "Invoice INV-{c}"),
           ("فائدة دائنة", "Credit interest"), ("تحويل بين الحسابات", "Transfer between accounts"), ("دفع POS", "POS payment"),
           ("سلفة نثرية", "Petty cash advance"), ("رسوم كشف حساب", "Statement fee")]
ACTIVITIES = [("للتجارة العامة", "General Trading"), ("للمقاولات", "Contracting"), ("للخدمات النفطية", "Oilfield Services"),
              ("للنقل والتخليص", "Transport & Clearance"), ("للحلول البرمجية", "Software Solutions"), ("للاستشارات", "Consulting"),
              ("للمواد الإنشائية", "Building Materials"), ("للأجهزة الطبية", "Medical Equipment")]
TITLES = [("المدير المفوض", "Managing Director"), ("مدير الحسابات", "Finance Manager"), ("مدير الموارد البشرية", "HR Manager"),
          ("رئيس القسم", "Head of Department"), ("المدير العام", "General Manager"), ("المحاسب", "Accountant")]
DEPTS = [("قسم الحسابات", "Accounts Department"), ("قسم الموارد البشرية", "Human Resources"), ("القسم القانوني", "Legal Department"),
         ("قسم المشتريات", "Procurement"), ("الإدارة العامة", "General Management"), ("قسم التدقيق", "Internal Audit"), ("الأرشيف", "Archive")]
CUR = [("دينار عراقي", "IQD", 0), ("ريال سعودي", "SAR", 2), ("درهم إماراتي", "AED", 2), ("دولار أمريكي", "USD", 2)]
MONTHS_EN = "January February March April May June July August September October November December".split()


def gregorian_to_hijri(d):
    jd = d.toordinal() + 1721425
    l = jd - 1948440 + 10632
    n = (l - 1) // 10631
    l = l - 10631 * n + 354
    j = ((10985 - l) // 5316) * ((50 * l) // 17719) + (l // 5670) * ((43 * l) // 15238)
    l = l - ((30 - j) // 15) * ((17719 * j) // 50) - (j // 16) * ((15238 * j) // 43) + 29
    m = (24 * l) // 709
    return 30 * n + j - 30, m, l - (709 * m) // 24


# ---------- resources ----------
class Res:
    def __init__(self, font_dir, corpus_dir, names_dir, split):
        self.split = split
        fr = F.load(font_dir, split=split)
        fam = {}
        for r in fr:
            fam.setdefault((r["script"], r["family"]), []).append(r)
        self.fonts = {"ar": [], "en": []}
        for (script, family), rs in fam.items():
            reg = next((r for r in rs if "Italic" not in r["file"] and ("Regular" in r["file"] or "[" in r["file"])), rs[0])
            bold = next((r for r in rs if "Bold" in r["file"] and "Italic" not in r["file"]), None)
            self.fonts[script].append({"family": family, "reg": reg["path"], "bold": bold["path"] if bold else reg["path"],
                                       "var_bold": bold is None and "[" in reg["file"], "ar_digits": reg["arabic_indic"]})
        self.corpus = {}
        for lang in ("ar", "en"):
            docs = []
            for line in open(pathlib.Path(corpus_dir) / f"corpus-{lang}.jsonl", encoding="utf-8"):
                if '"source": "wikinews' not in line[:200]:
                    continue
                r = json.loads(line)
                if split_of(r["doc"]) == split and r["source"].startswith("wikinews"):
                    docs.append(r)
            self.corpus[lang] = docs
        nd = pathlib.Path(names_dir)
        rd = lambda f: [r for r in csv.DictReader(open(nd / f, encoding="utf-8")) if r.get("ar") and r.get("en")
                        and re.fullmatch(r"[ء-ي ]+", r["ar"]) and re.fullmatch(r"[A-Za-z' -]+", r["en"])]
        self.male, self.female, self.cities = rd("male.csv"), rd("female.csv"), rd("cities.csv")


def split_of(doc_key, gate_every=10):
    """Deterministic doc-level split: ~1/gate_every of documents go to the held-out gate."""
    return "gate" if int(hashlib.sha256(doc_key.encode()).hexdigest()[:8], 16) % gate_every == 0 else "train"


# ---------- page drawing ----------
class Page:
    def __init__(self, dpi, rtl, w_mm=210, h_mm=297):
        self.dpi, self.rtl = dpi, rtl
        self.k = dpi / 25.4
        self.W, self.H = int(w_mm * self.k), int(h_mm * self.k)
        self.img = Image.new("RGB", (self.W, self.H), "white")
        self.d = ImageDraw.Draw(self.img)
        self.lines, self.blocks, self.tables = [], [], []
        self.fontinfo = set()

    def mm(self, v):
        return v * self.k

    def px(self, pt):
        return max(8, int(round(pt * self.dpi / 72)))

    def text(self, s, fd, pt, x, y, align, bold=False, block="text", color=(0, 0, 0), ignore=False):
        """Draw one line; (x, y) = anchor point (left/right/center edge, top). Returns bbox or None."""
        if not s.strip():
            return None
        path = fd["bold"] if bold else fd["reg"]
        if not T.covers(path, s):
            return None
        f = T.font(path, self.px(pt), bold and fd["var_bold"])
        L = T.layout_line(s, f)
        if L is None:
            return None
        pieces, width, asc, desc, words = L
        x0 = x - width if align == "right" else (x - width / 2 if align == "center" else x)
        for dx, sub, d in pieces:
            self.d.text((x0 + dx, y + asc), sub, font=f, fill=color, anchor="ls", direction=d,
                        language="ar" if d == "rtl" else None)
        bb = [round(x0, 1), round(y, 1), round(x0 + width, 1), round(y + asc + desc, 1)]
        self.lines.append({"text": T.nfc(s), "text_visual": T.visual(T.nfc(s)), "lang": T.lang_of(s), "bbox": bb,
                           "words": [{"text": w["text"], "bbox": [round(x0 + w["x0"], 1), bb[1], round(x0 + w["x1"], 1), bb[3]]}
                                     for w in words],
                           "font": fd["family"], "bold": bold, "size_px": self.px(pt), "block": block, "ignore": ignore})
        self.fontinfo.add(fd["family"])
        return bb

    def measure(self, s, fd, pt, bold=False):
        f = T.font(fd["bold"] if bold else fd["reg"], self.px(pt), bold and fd["var_bold"])
        base = T.base_dir(s)
        return f.getlength(s, direction="rtl" if base == "R" else "ltr", language="ar" if base == "R" else None)

    def para(self, text, fd, pt, x_l, x_r, y, align=None, gap=1.5, block="body", max_lines=99):
        align = align or ("right" if self.rtl else "left")
        words, line, out = text.split(), [], []
        for w in words:
            cand = " ".join(line + [w])
            if line and self.measure(cand, fd, pt) > (x_r - x_l):
                out.append(" ".join(line)); line = [w]
            else:
                line.append(w)
        if line:
            out.append(" ".join(line))
        lh = self.px(pt) * gap
        bbs = []
        for s in out[:max_lines]:
            anchor = x_r if align == "right" else x_l
            bb = self.text(s, fd, pt, anchor, y, align, block=block)
            if bb:
                bbs.append(bb)
            y += lh
        if bbs:
            self.block(block, union(bbs))
        return y

    def block(self, kind, bb):
        self.blocks.append({"type": kind, "bbox": [round(v, 1) for v in bb]})

    def table(self, x_l, y, widths_logical, rows, fd, pt, header_rows=1, style="grid", rtl=None,
              aligns=None, spans=None, shade=True, numeric_cols=()):
        """rows: list of rows in LOGICAL column order. spans: {(r, c): colspan} for header cells.
        Columns are laid out right-to-left when rtl. Returns bottom y."""
        rtl = self.rtl if rtl is None else rtl
        ncol = len(widths_logical)
        xs, cur = [], (x_l + sum(widths_logical) if rtl else x_l)
        for w in widths_logical:                      # cell x-range for each logical column
            if rtl:
                xs.append((cur - w, cur)); cur -= w
            else:
                xs.append((cur, cur + w)); cur += w
        rh = self.px(pt) * 2.0
        top, cells = y, []
        lw = max(1, int(self.dpi / 150))
        for r, row in enumerate(rows):
            c, ci = 0, 0
            hdr = r < header_rows
            if hdr and shade:
                self.d.rectangle([x_l, y, x_l + sum(widths_logical), y + rh], fill=(225, 230, 238))
            elif style == "zebra" and r % 2 == 0:
                self.d.rectangle([x_l, y, x_l + sum(widths_logical), y + rh], fill=(243, 243, 243))
            while c < ncol and ci < len(row):
                span = (spans or {}).get((r, c), 1)
                cx0 = min(xs[k][0] for k in range(c, c + span)); cx1 = max(xs[k][1] for k in range(c, c + span))
                txt = row[ci]
                pad = self.mm(1.5)
                if c in numeric_cols and not hdr:
                    al = "left" if rtl else "right"
                else:
                    al = (aligns or {}).get(c, "center" if hdr else ("right" if rtl else "left"))
                ax = {"left": cx0 + pad, "right": cx1 - pad, "center": (cx0 + cx1) / 2}[al]
                bb = None
                if txt:
                    p = pt
                    while p > 5 and self.measure(txt, fd, p, bold=hdr) > (cx1 - cx0 - 2 * pad):
                        p -= 0.5
                    bb = self.text(txt, fd, p, ax, y + (rh - self.px(p) * 1.25) / 2, al, bold=hdr, block="table")
                cells.append({"row": r, "col": c, "rowspan": 1, "colspan": span, "header": hdr,
                              "bbox": [round(cx0, 1), round(y, 1), round(cx1, 1), round(y + rh, 1)],
                              "text": T.nfc(txt) if bb else "", "text_bbox": bb})
                if style == "grid" or (hdr and style != "borderless"):
                    self.d.rectangle([cx0, y, cx1, y + rh], outline=(0, 0, 0), width=lw)
                c += span; ci += 1
            if style in ("hlines", "zebra"):
                self.d.line([x_l, y + rh, x_l + sum(widths_logical), y + rh], fill=(90, 90, 90), width=lw)
            y += rh
        bb = [round(x_l, 1), round(top, 1), round(x_l + sum(widths_logical), 1), round(y, 1)]
        self.tables.append({"bbox": bb, "rows": len(rows), "cols": ncol, "style": style, "rtl": rtl,
                            "header_rows": header_rows, "cells": cells})
        self.block("table", bb)
        return y

    def stamp(self, cx, cy, r, text, fd):
        col = random.choice([(30, 60, 160), (150, 30, 40), (60, 60, 140)])
        w = max(2, int(self.dpi / 70))
        self.d.ellipse([cx - r, cy - r, cx + r, cy + r], outline=col, width=w)
        self.d.ellipse([cx - r * 0.8, cy - r * 0.8, cx + r * 0.8, cy + r * 0.8], outline=col, width=max(1, w // 2))
        pt = 7.0
        while pt > 4 and self.measure(text, fd, pt) > 1.5 * r:
            pt -= 0.5
        if self.measure(text, fd, pt) <= 1.5 * r:
            self.text(text, fd, pt, cx, cy - self.px(pt) * 0.7, "center", block="stamp", color=col, ignore=True)
        self.block("stamp", [cx - r, cy - r, cx + r, cy + r])

    def export(self):
        return {"width": self.W, "height": self.H, "dpi": self.dpi, "rtl": self.rtl, "lines": self.lines,
                "blocks": self.blocks, "tables": self.tables}


def union(bbs):
    return [min(b[0] for b in bbs), min(b[1] for b in bbs), max(b[2] for b in bbs), max(b[3] for b in bbs)]


# ---------- formatting ----------
class Fmt:
    def __init__(self, rng, lang, ar_digits):
        self.lang, self.ar_digits = lang, ar_digits
        self.date_style = rng.choice(["dmy/", "dmy-", "ymd/"]) if lang != "en" else rng.choice(["dmy/", "mdy/", "long", "iso"])

    def num(self, n, dec=0):
        s = f"{n / (10 ** dec):,.{dec}f}" if dec else f"{n:,}"
        if self.ar_digits:
            s = s.replace(",", "٬").replace(".", "٫").translate(T.AR_DIGITS)
        return s

    def digits(self, s):
        return s.translate(T.AR_DIGITS) if self.ar_digits else s

    def date(self, d):
        st = self.date_style
        s = {"dmy/": f"{d.day:02d}/{d.month:02d}/{d.year}", "dmy-": f"{d.day:02d}-{d.month:02d}-{d.year}",
             "ymd/": f"{d.year}/{d.month:02d}/{d.day:02d}", "mdy/": f"{d.month:02d}/{d.day:02d}/{d.year}",
             "long": f"{d.day} {MONTHS_EN[d.month - 1]} {d.year}", "iso": d.isoformat()}[st]
        return self.digits(s)

    def hijri(self, d):
        y, m, dd = gregorian_to_hijri(d)
        return self.digits(f"{y}/{m:02d}/{dd:02d}") + " هـ"


def person(rng, res, lang):
    pool = res.male if rng.random() < 0.75 else res.female
    first = rng.choice(pool); f2 = rng.choice(res.male); f3 = rng.choice(res.male)
    return (f"{first['ar']} {f2['ar']} {f3['ar']}", f"{first['en']} {f2['en']} {f3['en']}")


def company(rng, res):
    c = rng.choice(res.cities); a = rng.choice(ACTIVITIES)
    kind = rng.choice([("شركة", "Company"), ("مؤسسة", "Est."), ("مكتب", "Office")])
    return (f"{kind[0]} {c['ar']} {a[0]}", f"{c['en']} {a[1]} {kind[1]}")


def sentences(rng, res, lang, n_words):
    doc = rng.choice(res.corpus[lang])
    words = doc["text"].replace("\n", " ").split()
    if len(words) <= n_words:
        return " ".join(words), doc
    s = rng.randint(0, len(words) - n_words)
    starts = [i + 1 for i in range(s, max(s, len(words) - n_words)) if words[i][-1:] in ".!?؟"][:1]
    s = starts[0] if starts else s
    return " ".join(words[s:s + n_words]), doc


def pick_fonts(rng, res, lang):
    ar = rng.choice(res.fonts["ar"]) if res.fonts["ar"] else None
    en = rng.choice(res.fonts["en"])
    return (ar if lang != "en" else en), ar, en


# ---------- templates ----------
def tpl_invoice(rng, res, lang, dpi):
    rtl = lang != "en"; L = 0 if rtl else 1
    main, ar_f, en_f = pick_fonts(rng, res, lang)
    fm = Fmt(rng, lang, rtl and main["ar_digits"] and rng.random() < 0.3)
    P = Page(dpi, rtl); m = P.mm(15); xl, xr = m, P.W - m
    seller, buyer = company(rng, res), company(rng, res)
    cur = rng.choice(CUR); dec = cur[2]
    used = []
    y = P.mm(14)
    hd = [P.text(seller[L], main, 15, xr if rtl else xl, y, "right" if rtl else "left", bold=True, block="letterhead")]
    if rtl and (lang == "mixed" or rng.random() < 0.6):
        hd.append(P.text(seller[1], en_f, 10, xl, y + P.px(3), "left", block="letterhead"))
    y += P.px(15) * 1.6
    city = rng.choice(res.cities)
    for s in ([f"{city['ar']} - هاتف: {fm.digits('07' + str(rng.randint(70, 79)) + str(rng.randint(1000000, 9999999)))}",
               f"الرقم الضريبي: {fm.digits(str(rng.randint(10**14, 10**15 - 1)))}"] if rtl else
              [f"{city['en']} - Tel: +964 {rng.randint(770, 790)} {rng.randint(100, 999)} {rng.randint(1000, 9999)}",
               f"VAT No.: {rng.randint(10**14, 10**15 - 1)}"]):
        hd.append(P.text(s, main, 9, xr if rtl else xl, y, "right" if rtl else "left", block="letterhead")); y += P.px(9) * 1.5
    P.block("letterhead", union([b for b in hd if b]))
    y += P.mm(4)
    title = rng.choice(["فاتورة ضريبية", "فاتورة", "فاتورة مبيعات"]) if rtl else rng.choice(["TAX INVOICE", "Invoice", "Sales Invoice"])
    P.block("title", P.text(title, main, 16, P.W / 2, y, "center", bold=True, block="title") or [0, 0, 0, 0]); y += P.px(16) * 1.8
    d = datetime.date(2024, 1, 1) + datetime.timedelta(days=rng.randint(0, 900))
    no = f"INV-{rng.randint(1000, 99999)}" if rng.random() < 0.5 else fm.digits(str(rng.randint(100, 99999)))
    kv = ([("رقم الفاتورة", no), ("التاريخ", fm.date(d)), ("العميل", buyer[0]), ("العملة", cur[0])] if rtl else
          [("Invoice No.", no), ("Date", fm.date(d)), ("Bill to", buyer[1]), ("Currency", cur[1])])
    kb = []
    for k, v in kv:
        kb.append(P.text(f"{k}: {v}", main, 10, xr if rtl else xl, y, "right" if rtl else "left", block="key_value")); y += P.px(10) * 1.6
    if any(kb):
        P.block("key_value", union([b for b in kb if b]))
    y += P.mm(3)
    n = rng.randint(3, 14)
    items, sub = [], 0
    for i in range(n):
        it = rng.choice(ITEMS); q = rng.randint(1, 50)
        Li = 1 if lang == "mixed" and rng.random() < 0.5 else L
        price = rng.randint(1, 900) * (1000 if dec == 0 else 1) * (100 if dec else 1) + (rng.randint(0, 99) if dec else 0)
        amt = q * price; sub += amt
        items.append([fm.digits(str(i + 1)), it[Li], fm.digits(str(q)), fm.num(price, dec), fm.num(amt, dec)])
    head = ["ت", "الوصف", "الكمية", "سعر الوحدة", "المبلغ"] if rtl else ["#", "Description", "Qty", "Unit price", "Amount"]
    W = xr - xl; widths = [W * 0.07, W * 0.43, W * 0.12, W * 0.18, W * 0.20]
    style = rng.choice(["grid", "grid", "hlines", "zebra", "borderless"])
    y = P.table(xl, y, widths, [head] + items, main, 9.5, style=style, numeric_cols=(2, 3, 4))
    y += P.mm(3)
    vat_rate = rng.choice([0, 5, 15]); vat = sub * vat_rate // 100; tot = sub + vat
    tl = ([("المجموع الفرعي", fm.num(sub, dec)), (f"ضريبة القيمة المضافة {fm.digits(str(vat_rate))}%", fm.num(vat, dec)),
           ("الإجمالي", fm.num(tot, dec))] if rtl else
          [("Subtotal", fm.num(sub, dec)), (f"VAT {vat_rate}%", fm.num(vat, dec)), ("Total", fm.num(tot, dec))])
    y = P.table(xl if rtl else xr - W * 0.45, y, [W * 0.25, W * 0.20], tl, main, 9.5, header_rows=0,
                style="grid" if style == "grid" else "hlines", numeric_cols=(1,))
    y += P.mm(4)
    whole = tot // (10 ** dec) if dec else tot
    words = (f"فقط {numwords.ar(whole)} {cur[0]} لا غير" if rtl else f"Amount in words: {numwords.en(whole).capitalize()} {cur[1]} only")
    y = P.para(words, main, 9.5, xl, xr, y, block="amount_words")
    y += P.mm(10)
    sig = P.text("التوقيع والختم" if rtl else "Signature & stamp", main, 9, xl if rtl else xr, y, "left" if rtl else "right", block="signature")
    if sig:
        P.block("signature", sig)
    if rng.random() < 0.6:
        P.stamp((xl + P.mm(25)) if rtl else (xr - P.mm(25)), y + P.mm(18), P.mm(14), seller[L], main)
    return [P], fm, used


def tpl_statement(rng, res, lang, dpi):
    rtl = lang != "en"; L = 0 if rtl else 1
    main, ar_f, en_f = pick_fonts(rng, res, lang)
    fm = Fmt(rng, lang, rtl and main["ar_digits"] and rng.random() < 0.3)
    bank = company(rng, res)
    bank = (bank[0].replace("شركة", "مصرف").replace("مؤسسة", "مصرف").replace("مكتب", "مصرف"),
            bank[1].replace("Company", "Bank").replace("Est.", "Bank").replace("Office", "Bank"))
    holder = person(rng, res, lang)
    cur = rng.choice(CUR); dec = cur[2]
    n_rows = rng.randint(12, 45)
    start = datetime.date(2024, 1, 1) + datetime.timedelta(days=rng.randint(0, 700))
    bal = rng.randint(100, 50000) * 1000 * (100 if dec else 1)
    opening = bal
    rows, dsum, csum = [], 0, 0
    day = start
    for i in range(n_rows):
        day += datetime.timedelta(days=rng.randint(0, 4))
        Ld = 1 if lang == "mixed" and rng.random() < 0.4 else L
        det = rng.choice(DETAILS)[Ld].format(n=person(rng, res, lang)[Ld].split()[0] + " " + person(rng, res, lang)[Ld].split()[1],
                                            c=fm.digits(str(rng.randint(100, 99999))))
        amt = rng.randint(1, 3000) * 1000 * (100 if dec else 1) // rng.choice([1, 10]) if dec == 0 else rng.randint(100, 900000)
        if rng.random() < 0.5 and bal > amt:
            bal -= amt; dsum += amt; dr, cr = fm.num(amt, dec), ""
        else:
            bal += amt; csum += amt; dr, cr = "", fm.num(amt, dec)
        rows.append([fm.digits(str(i + 1)), fm.date(day), det, dr, cr, fm.num(bal, dec)])
    head = ["ت", "التاريخ", "التفاصيل", "مدين", "دائن", "الرصيد"] if rtl else ["No.", "Date", "Description", "Debit", "Credit", "Balance"]
    per_page = rng.randint(22, 30)
    pages = []
    chunks = [rows[i:i + per_page] for i in range(0, len(rows), per_page)]
    style = rng.choice(["grid", "grid", "hlines", "zebra", "borderless"])
    for pi, chunk in enumerate(chunks):
        P = Page(dpi, rtl); m = P.mm(12); xl, xr = m, P.W - m
        y = P.mm(12)
        hb = [P.text(bank[L], main, 14, xr if rtl else xl, y, "right" if rtl else "left", bold=True, block="letterhead")]
        P.block("letterhead", hb[0] or [0, 0, 0, 0])
        y += P.px(14) * 1.6
        tb = P.text("كشف حساب" if rtl else "Account Statement", main, 13, P.W / 2, y, "center", bold=True, block="title")
        if tb:
            P.block("title", tb)
        y += P.px(13) * 1.8
        acct = fm.digits(f"{rng.randint(1000, 9999)}-{rng.randint(100000, 999999)}-{rng.randint(10, 99)}")
        kv = ([f"اسم العميل: {holder[0]}", f"رقم الحساب: {acct}", f"العملة: {cur[0]}",
               f"الفترة: من {fm.date(start)} إلى {fm.date(day)}", f"الصفحة: {fm.digits(str(pi + 1))} من {fm.digits(str(len(chunks)))}"] if rtl else
              [f"Customer: {holder[1]}", f"Account No.: {acct}", f"Currency: {cur[1]}",
               f"Period: {fm.date(start)} to {fm.date(day)}", f"Page {pi + 1} of {len(chunks)}"])
        kb = []
        for s in kv:
            kb.append(P.text(s, main, 9, xr if rtl else xl, y, "right" if rtl else "left", block="key_value")); y += P.px(9) * 1.5
        if any(kb):
            P.block("key_value", union([b for b in kb if b]))
        y += P.mm(3)
        body = [head]
        if pi == 0:
            body.append(["", "", "رصيد افتتاحي" if rtl else "Opening balance", "", "", fm.num(opening, dec)])
        body += chunk
        if pi == len(chunks) - 1:
            body.append(["", "", "المجموع" if rtl else "Total", fm.num(dsum, dec), fm.num(csum, dec), fm.num(bal, dec)])
        W = xr - xl
        widths = [W * 0.06, W * 0.13, W * 0.33, W * 0.15, W * 0.15, W * 0.18]
        P.table(xl, y, widths, body, main, 8.5, style=style, numeric_cols=(3, 4, 5))
        pages.append(P)
    return pages, fm, []


def tpl_letter(rng, res, lang, dpi, memo=False):
    rtl = lang != "en"; L = 0 if rtl else 1
    main, ar_f, en_f = pick_fonts(rng, res, lang)
    fm = Fmt(rng, lang, rtl and main["ar_digits"] and rng.random() < 0.25)
    P = Page(dpi, rtl); m = P.mm(rng.uniform(18, 25)); xl, xr = m, P.W - m
    org = company(rng, res); used = []
    y = P.mm(12)
    al, ax = ("right", xr) if rtl else ("left", xl)
    hb = [P.text(org[L], main, 13, ax, y, al, bold=True, block="letterhead")]
    dept = rng.choice(DEPTS)
    hb.append(P.text(dept[L], main, 10, ax, y + P.px(13) * 1.6, al, block="letterhead"))
    if rtl and (lang == "mixed" or rng.random() < 0.6):
        hb.append(P.text(org[1], en_f, 9, xl, y + P.px(4), "left", block="letterhead"))
    y += P.px(13) * 1.6 + P.px(10) * 1.8
    d = datetime.date(2023, 1, 1) + datetime.timedelta(days=rng.randint(0, 1200))
    ref = fm.digits(f"{rng.randint(1, 999)}/{rng.randint(1, 99)}/{rng.randint(100, 9999)}")
    if rtl:
        refs = [f"العدد: {ref}", f"التاريخ: {fm.date(d)}"] + ([f"الموافق: {fm.hijri(d)}"] if rng.random() < 0.5 else [])
        rb = []
        for i, s in enumerate(refs):
            rb.append(P.text(s, main, 10, xl, P.mm(12) + i * P.px(10) * 1.6, "left", block="key_value"))
        hb += [b for b in rb]
    else:
        rb = [P.text(f"Ref: {ref}", main, 10, xr, P.mm(12), "right", block="key_value"),
              P.text(f"Date: {fm.date(d)}", main, 10, xr, P.mm(12) + P.px(10) * 1.6, "right", block="key_value")]
        hb += rb
    P.block("letterhead", union([b for b in hb if b]))
    y = max(y, max(b[3] for b in hb if b) + P.mm(2))
    P.d.line([xl, y, xr, y], fill=(0, 0, 0), width=max(1, int(P.dpi / 100))); y += P.mm(5)
    subj, sdoc = sentences(rng, res, L and "en" or "ar", rng.randint(3, 8))
    used.append(sdoc)
    recip = person(rng, res, lang)
    if memo:
        P.block("title", P.text("مذكرة داخلية" if rtl else "MEMORANDUM", main, 15, P.W / 2, y, "center", bold=True, block="title") or [0, 0, 0, 0])
        y += P.px(15) * 2
        kv = ([("إلى", rng.choice(DEPTS)[0]), ("من", dept[0]), ("التاريخ", fm.date(d)), ("الموضوع", subj)] if rtl else
              [("To", rng.choice(DEPTS)[1]), ("From", dept[1]), ("Date", fm.date(d)), ("Subject", subj)])
        W = xr - xl
        y = P.table(xl, y, [W * 0.2, W * 0.8], [[k, v] for k, v in kv], main, 10, header_rows=0,
                    style=rng.choice(["grid", "borderless", "hlines"]), shade=False)
        y += P.mm(6)
    else:
        to = (f"إلى/ السيد {recip[0]} المحترم" if rng.random() < 0.5 else f"إلى/ {company(rng, res)[0]}") if rtl else \
             (f"To: Mr. {recip[1]}" if rng.random() < 0.5 else f"To: {company(rng, res)[1]}")
        P.block("addressee", P.text(to, main, 11, ax, y, al, bold=True, block="addressee") or [0, 0, 0, 0]); y += P.px(11) * 2
        sj = f"م/ {subj}" if rtl else f"Subject: {subj}"
        P.block("subject", P.text(sj, main, 11, P.W / 2, y, "center", bold=True, block="subject") or [0, 0, 0, 0]); y += P.px(11) * 2
        sal = rng.choice(["تحية طيبة وبعد ...", "تحية طيبة ...", "السلام عليكم ورحمة الله وبركاته"]) if rtl else rng.choice(["Dear Sir or Madam,", f"Dear Mr. {recip[1].split()[0]},"])
        P.text(sal, main, 11, ax, y, al, block="salutation"); y += P.px(11) * 2
    for _ in range(rng.randint(1, 3)):
        bl = "en" if lang == "mixed" and rng.random() < 0.35 else ("ar" if rtl else "en")
        body, bdoc = sentences(rng, res, bl, rng.randint(25, 70))
        used.append(bdoc)
        y = P.para(body, main if bl == "ar" or not rtl else en_f, rng.choice([10.5, 11, 12]), xl, xr, y,
                   align=None if bl == "ar" or not rtl else "left", gap=rng.choice([1.5, 1.7, 1.9]), block="body")
        y += P.mm(3)
        if y > P.H - P.mm(90):
            break
    close = rng.choice(["مع التقدير", "مع فائق الاحترام والتقدير", "ولكم جزيل الشكر"]) if rtl else rng.choice(["Yours faithfully,", "Kind regards,", "Sincerely,"])
    y += P.mm(2)
    P.text(close, main, 11, ax, y, al, block="closing"); y += P.mm(14)
    signer, title = person(rng, res, lang), rng.choice(TITLES)
    sx, sal_ = (xl + P.mm(35), "center") if rtl else (xl, "left")
    sb = [P.text(signer[L], main, 11, sx, y, sal_, bold=True, block="signature"),
          P.text(title[L], main, 10, sx, y + P.px(11) * 1.7, sal_, block="signature")]
    if any(sb):
        P.block("signature", union([b for b in sb if b]))
    if rng.random() < 0.7:
        P.stamp(sx + (P.mm(30) if rtl else P.mm(100)), y + P.mm(2), P.mm(13), org[L], main)
    y += P.mm(18)
    if rng.random() < 0.75 and y < P.H - P.mm(40):
        cb = [P.text("نسخة منه إلى:" if rtl else "cc:", main, 9.5, ax, y, al, bold=True, block="cc")]; y += P.px(9.5) * 1.6
        for dpt in rng.sample(DEPTS, rng.randint(1, 3)):
            s = (f"- {dpt[0]} / للتفضل بالاطلاع ... مع التقدير" if rng.random() < 0.5 else f"- {dpt[0]}") if rtl else f"- {dpt[1]}"
            cb.append(P.text(s, main, 9.5, ax, y, al, block="cc")); y += P.px(9.5) * 1.6
        if any(cb):
            P.block("cc", union([b for b in cb if b]))
    fy = P.H - P.mm(14)
    P.d.line([xl, fy - P.mm(2), xr, fy - P.mm(2)], fill=(80, 80, 80), width=1)
    city = rng.choice(res.cities)
    foot = (f"العنوان: {city['ar']} - هاتف: {fm.digits('07' + str(rng.randint(700000000, 799999999)))}" if rtl
            else f"Address: {city['en']} - Tel: +964 7{rng.randint(700000000, 799999999)}")
    fb = P.text(foot, main, 8, P.W / 2, fy, "center", block="footer")
    if fb:
        P.block("footer", fb)
    return [P], fm, used


TEMPLATES = {"invoice": tpl_invoice, "statement": tpl_statement, "letter": tpl_letter,
             "memo": lambda rng, res, lang, dpi: tpl_letter(rng, res, lang, dpi, memo=True)}


def make(doc_type, lang, seed, res, dpi):
    rng = random.Random(seed)
    random.seed(seed)
    pages, fm, used = TEMPLATES[doc_type](rng, res, lang, dpi)
    return pages, {"ar_digits": fm.ar_digits, "corpus_docs": sorted({u["doc"] for u in used}),
                   "corpus_licences": sorted({u["licence"] for u in used})}


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("fonts"); ap.add_argument("corpus"); ap.add_argument("names"); ap.add_argument("out")
    ap.add_argument("--n", type=int, default=4); ap.add_argument("--seed", type=int, default=1); ap.add_argument("--dpi", type=int, default=150)
    a = ap.parse_args()
    res = Res(a.fonts, a.corpus, a.names, "train")
    out = pathlib.Path(a.out); out.mkdir(parents=True, exist_ok=True)
    i = 0
    for dt in TEMPLATES:
        for lang in ("ar", "en"):
            for k in range(a.n):
                pages, meta = make(dt, lang, a.seed * 1000 + i, res, a.dpi); i += 1
                for pi, P in enumerate(pages):
                    P.img.save(out / f"{dt}-{lang}-{k}-p{pi}.png")
                    (out / f"{dt}-{lang}-{k}-p{pi}.json").write_text(json.dumps({**P.export(), **meta}, ensure_ascii=False))
    print(i, "docs")
