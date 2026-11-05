# Synthetic scanned statement pages + ground truth for the OCR accuracy gate. No real data.
# Port of the bake-off generator (scratchpad/bakeoff/gen2.py), split by SEED and by FONT:
#   calib: seeds 100+, calib fonts      gate: seeds 900+, held-out fonts
# The gate's Arabic-Indic digit fonts (DejaVu) are never used for kNN templates or CRNN
# training (engines/indic-digits/train/crnn.py uses Noto Arabic + FreeSerif/FreeMono).
#
# usage: python3 -I gen_scan.py OUTDIR --split calib|gate [--quick]
# Writes OUTDIR/<split>/<name>.png and <name>.json (truth, in printed form).
import argparse, io, json, os, random
import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

# The Debian/Ubuntu font tree; INSTACONVERT_FONT_DIR points at a copy of it on other systems.
FD = os.environ.get("INSTACONVERT_FONT_DIR", "/usr/share/fonts/truetype").rstrip("/\\") + "/"
FONTS = {
    # role: (calib, gate)
    "ar": ([FD + "noto/NotoNaskhArabic-Regular.ttf"], [FD + "noto/NotoSansArabic-Regular.ttf", FD + "noto/NotoKufiArabic-Regular.ttf"]),
    "ar_bold": ([FD + "noto/NotoNaskhArabic-Bold.ttf"], [FD + "noto/NotoSansArabic-Bold.ttf", FD + "noto/NotoKufiArabic-Bold.ttf"]),
    # mixed Arabic + Latin text needs one font with both scripts
    "mixed": ([FD + "dejavu/DejaVuSans.ttf"], [FD + "freefont/FreeSerif.ttf"]),
    "latin": ([FD + "liberation/LiberationSans-Regular.ttf"], [FD + "liberation/LiberationSerif-Regular.ttf", FD + "crosextra/Carlito-Regular.ttf"]),
    "latin_bold": ([FD + "liberation/LiberationSans-Bold.ttf"], [FD + "liberation/LiberationSerif-Bold.ttf", FD + "crosextra/Carlito-Bold.ttf"]),
    "num": ([FD + "liberation/LiberationSans-Regular.ttf", FD + "dejavu/DejaVuSans.ttf"], [FD + "liberation/LiberationSerif-Regular.ttf", FD + "crosextra/Carlito-Regular.ttf"]),
    "num_bold": ([FD + "liberation/LiberationSans-Bold.ttf", FD + "dejavu/DejaVuSans-Bold.ttf"], [FD + "liberation/LiberationSerif-Bold.ttf", FD + "crosextra/Carlito-Bold.ttf"]),
    # Arabic-Indic digits: calib uses a template/training font, gate a held-out one.
    "indic": ([FD + "noto/NotoSansArabic-Regular.ttf"], [FD + "dejavu/DejaVuSans.ttf", FD + "dejavu/DejaVuSansMono.ttf"]),
    "indic_bold": ([FD + "noto/NotoSansArabic-Bold.ttf"], [FD + "dejavu/DejaVuSans-Bold.ttf", FD + "dejavu/DejaVuSansMono-Bold.ttf"]),
}
DETAILS_AR = ["تسديد فاتورة كهرباء", "رواتب الموظفين لشهر تموز", "مشتريات قرطاسية", "أجور نقل بضاعة", "صيانة مولدة المكتب", "سلفة نثرية",
              "إيجار المخزن", "عمولة مصرفية", "شراء وقود للمولدة", "تبرع لدار الأيتام", "أجور تنظيف", "اشتراك إنترنت", "مصاريف ضيافة",
              "تصليح سيارة الشركة", "شراء أثاث مكتبي", "رسوم تجديد إجازة", "قسط تأمين صحي", "أجور حراسة ليلية"]
DETAILS_MIX = ["اشتراك Microsoft 365", "شراء طابعة HP", "أجور شحن DHL", "صيانة جهاز UPS", "فاتورة INV-117", "شراء حبر Canon"]
DETAILS_EN = ["Electricity bill", "Staff salaries July", "Office stationery", "Freight charges", "Generator maintenance", "Petty cash advance",
              "Warehouse rent", "Bank commission", "Fuel purchase", "Internet subscription", "Cleaning services", "Courier DHL",
              "Printer toner HP", "Insurance premium", "Vehicle repair", "Office furniture"]
MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
W, H = 2480, 3508


def dig(s, indic):
    return s.translate(str.maketrans("0123456789,.", "٠١٢٣٤٥٦٧٨٩٬٫")) if indic else s


def fmt(x):
    return f"{x:,.2f}"


def num(s):
    return float(s.replace(",", ""))


class Ctx:
    def __init__(s, split, rng):
        s.split, s.rng = split, rng

    def font(s, role, size):
        calib, gate = FONTS[role]
        return ImageFont.truetype(s.rng.choice(calib if s.split == "calib" else gate), size)


def amount(rng):
    return round(rng.choice([rng.randint(5, 900) * 1000, rng.randint(1000, 99999) + rng.choice([0, 0.25, 0.5, 0.75])]), 2)


def chrono(n, rng):
    """Chronological (month, day) pairs, as on a real statement."""
    return sorted((rng.randint(1, 12), rng.randint(1, 28)) for _ in range(n))


def rows_ar(n, rng, edge=True, mixed=True):
    rows = []
    md = chrono(n, rng)
    for i in range(1, n + 1):
        (m, d), y = md[i - 1], "2024"
        if edge and i == 5: y = "024"
        date = f"{d:02d}/{m:02d}/{y}"
        if edge and i == 8: date = "45,475.00"
        amt = 35.13 if edge and i == 17 else amount(rng)
        pool = DETAILS_AR + (DETAILS_MIX if mixed else [])
        rows.append({"serial": str(i), "date": date, "details": rng.choice(pool), "amount": fmt(amt)})
    return rows


def rows_en(n, rng):
    rows = []
    md = chrono(n, rng)
    for i in range(1, n + 1):
        m, d = md[i - 1]
        date = f"{d:02d} {MONTHS[m - 1]} 2024" if rng.random() < 0.2 else f"{d:02d}/{m:02d}/2024"
        rows.append({"serial": str(i), "date": date, "details": rng.choice(DETAILS_EN), "amount": fmt(amount(rng))})
    return rows


def draw_table(dr, cx, cols, order, top, rh, header, rows, total_row, indic, lang, fs=46, fsn=40, opening_row=None):
    """cols: key -> (x0, x1). Arabic text is shaped RTL by raqm; numbers LTR."""
    def font_for(key, val, bold, is_hdr):
        numeric = key != "details" and not is_hdr
        if numeric:
            return cx.font(("indic" if indic else "num") + ("_bold" if bold else ""), fsn + (2 if bold else 0)), True
        if any("A" <= c <= "z" for c in val) and any("؀" <= c <= "ۿ" for c in val):
            return cx.font("mixed", fsn), False
        if lang == "en" or not any("؀" <= c <= "ۿ" for c in val):
            return cx.font("latin_bold" if bold else "latin", fsn), False
        return cx.font("ar_bold" if bold else "ar", fs + (4 if bold else 0)), False

    def row(y, vals, bold, is_hdr=False):
        for k in order:
            x0, x1 = cols[k]
            dr.rectangle([x0, y, x1, y + rh], outline=0, width=3)
            v = vals.get(k, "")
            if not v:
                continue
            f, numeric = font_for(k, v, bold, is_hdr)
            rtl = not numeric and any("؀" <= c <= "ۿ" for c in v)
            text = dig(v, indic) if numeric else v
            if lang == "en" and k == "details" and not is_hdr:
                dr.text((x0 + 18, y + rh // 2), text, font=f, fill=0, anchor="lm")
            else:
                dr.text(((x0 + x1) // 2, y + rh // 2), text, font=f, fill=0, anchor="mm", direction="rtl" if rtl else "ltr")

    row(top, header, True, True)
    body = ([opening_row] if opening_row else []) + rows
    for j, r in enumerate(body):
        row(top + rh * (j + 1), r, False)
    if total_row:
        row(top + rh * (len(body) + 1), total_row, True)


def ledger(cx, indic):
    rng = cx.rng
    rows = rows_ar(24, rng)
    opening = 15_000_000.00
    bal = opening
    for r in rows:
        bal = round(bal - num(r["amount"]), 2)
        r["balance"] = fmt(bal)
    total = round(sum(num(r["amount"]) for r in rows), 2)
    img = Image.new("L", (W, H), 255)
    dr = ImageDraw.Draw(img)
    dr.text((W // 2, 140), "كشف حساب الصندوق لشركة تجريبية", font=cx.font("ar_bold", 50), fill=0, anchor="mm", direction="rtl")
    cols = {"serial": (2210, 2330), "date": (1790, 2210), "details": (980, 1790), "amount": (570, 980), "balance": (150, 570)}
    order = ["serial", "date", "details", "amount", "balance"]
    # Payments reduce the balance: the column is a debit column ("مدين").
    hdr = {"serial": "ت", "date": "التاريخ", "details": "التفاصيل", "amount": "مدين", "balance": "الرصيد"}
    tot = {"details": "المجموع", "amount": fmt(total), "balance": fmt(bal)}
    op = {"details": "رصيد سابق", "balance": fmt(opening)}
    draw_table(dr, cx, cols, order, 300, 95, hdr, rows, tot, indic, "ar", opening_row=op)
    return img, [table_truth(cols, hdr, rows, tot, op)]


def totals(cx, indic):
    """The owner's shape: serial, date, details, amount; printed total; no balance."""
    rng = cx.rng
    rows = rows_ar(28, rng, mixed=False)
    total = round(sum(num(r["amount"]) for r in rows), 2)
    img = Image.new("L", (W, H), 255)
    dr = ImageDraw.Draw(img)
    dr.text((W // 2, 140), "جدول المصروفات الشهرية", font=cx.font("ar_bold", 50), fill=0, anchor="mm", direction="rtl")
    cols = {"serial": (2180, 2330), "date": (1720, 2180), "details": (820, 1720), "amount": (300, 820)}
    order = ["serial", "date", "details", "amount"]
    hdr = {"serial": "ت", "date": "التاريخ", "details": "البيان", "amount": "المبلغ"}
    tot = {"details": "المجموع", "amount": fmt(total)}
    draw_table(dr, cx, cols, order, 300, 88, hdr, rows, tot, indic, "ar")
    return img, [table_truth(cols, hdr, rows, tot)]


def twocol(cx, indic):
    rng = cx.rng
    rows = rows_ar(30, rng, edge=False, mixed=False)
    rows = [dict(r, details=rng.choice([d for d in DETAILS_AR if len(d) <= 16])) for r in rows]
    img = Image.new("L", (W, H), 255)
    dr = ImageDraw.Draw(img)
    dr.text((W // 2, 140), "سجل المصروفات: جدولان متجاوران", font=cx.font("ar_bold", 50), fill=0, anchor="mm", direction="rtl")
    order = ["serial", "date", "details", "amount"]
    hdr = {"serial": "ت", "date": "التاريخ", "details": "التفاصيل", "amount": "المبلغ"}
    tables = []
    for xr, chunk in [(2380, rows[:15]), (1180, rows[15:])]:  # right table first (RTL)
        cols = {"serial": (xr - 100, xr), "date": (xr - 380, xr - 100), "details": (xr - 790, xr - 380), "amount": (xr - 1100, xr - 790)}
        tot = {"details": "المجموع", "amount": fmt(round(sum(num(r["amount"]) for r in chunk), 2))}
        draw_table(dr, cx, cols, order, 300, 80, hdr, chunk, tot, indic, "ar", fs=34, fsn=30)
        tables.append(table_truth(cols, hdr, chunk, tot))
    return img, tables


def english(cx, indic):
    rng = cx.rng
    rows = rows_en(24, rng)
    bal = 2_500_000.00
    for r in rows:
        bal = round(bal + num(r["amount"]), 2)
        r["balance"] = fmt(bal)
    total = round(sum(num(r["amount"]) for r in rows), 2)
    img = Image.new("L", (W, H), 255)
    dr = ImageDraw.Draw(img)
    dr.text((W // 2, 140), "Demo Trading Co. - Account statement", font=cx.font("latin_bold", 50), fill=0, anchor="mm")
    cols = {"serial": (150, 270), "date": (270, 690), "details": (690, 1500), "amount": (1500, 1910), "balance": (1910, 2330)}
    order = ["serial", "date", "details", "amount", "balance"]
    hdr = {"serial": "No.", "date": "Date", "details": "Description", "amount": "Amount", "balance": "Balance"}
    tot = {"details": "Total", "amount": fmt(total), "balance": fmt(bal)}
    op = {"details": "Opening balance", "balance": fmt(2_500_000.00)}
    draw_table(dr, cx, cols, order, 300, 95, hdr, rows, tot, False, "en", opening_row=op)
    return img, [table_truth(cols, hdr, rows, tot, op)]


def table_truth(cols, hdr, rows, tot, opening=None):
    ltr = sorted(cols, key=lambda k: cols[k][0])
    return {"cols_ltr": ltr, "header": hdr, "rows": rows, "total": tot, "opening": opening}


def degrade(im, kind, seed):
    rng = np.random.default_rng(seed)
    if kind == "clean300":
        return im, 300
    skew, dpi, blur, q, noise = {"scan300": (1.5, 300, 0.7, 55, 14), "scan200": (0.0, 200, 0.7, 55, 14),
                                 "scan300b": (-1.0, 300, 0.8, 50, 16), "scan200b": (0.5, 200, 0.8, 60, 12),
                                 "photo": (0.8, 250, 1.1, 40, 18)}[kind]
    im = im.rotate(skew, resample=Image.BICUBIC, expand=False, fillcolor=255)
    if dpi != 300:
        im = im.resize((int(W * dpi / 300), int(H * dpi / 300)), Image.LANCZOS)
    a = np.asarray(im).astype(np.float32) * 0.88 + 18
    if kind == "photo":  # uneven light
        yy, xx = np.mgrid[0:a.shape[0], 0:a.shape[1]]
        a = a * (0.85 + 0.15 * (xx / a.shape[1])) + 10 * (yy / a.shape[0])
    a += rng.normal(0, noise, a.shape)
    sp = rng.random(a.shape)
    a[sp < 0.002] = 0
    a[sp > 0.998] = 255
    im = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(blur))
    b = io.BytesIO()
    im.save(b, "JPEG", quality=q)
    return Image.open(b).convert("L"), dpi


KINDS = [  # name, builder, indic, doc_type, lang
    ("ledger_w", ledger, False, "ledger", "ar"),
    ("ledger_i", ledger, True, "ledger", "ar"),
    ("totals_w", totals, False, "totals", "ar"),
    ("totals_i", totals, True, "totals", "ar"),
    ("twocol_w", twocol, False, "twocol", "ar"),
    ("english", english, False, "statement_en", "en"),
]


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out")
    ap.add_argument("--split", choices=["calib", "gate"], required=True)
    ap.add_argument("--quick", action="store_true")
    a = ap.parse_args()
    out = os.path.join(a.out, a.split)
    os.makedirs(out, exist_ok=True)
    base = 100 if a.split == "calib" else 900
    nseeds = 1 if a.quick else 3
    degr = (["scan300", "scan200"] if a.split == "calib" else ["scan300b", "scan200b", "photo"])
    if a.quick:
        degr = degr[:2]
    pages = []
    for si in range(nseeds):
        for ki, (name, fn, indic, doc_type, lang) in enumerate(KINDS):
            seed = base + si * 10 + ki
            img, tables = fn(Ctx(a.split, random.Random(seed)), indic)
            for d in degr:
                im, dpi = degrade(img, d, seed)
                pid = f"{name}_s{seed}_{d}"
                im.save(f"{out}/{pid}.png")
                truth = {"id": pid, "split": a.split, "seed": seed, "doc_type": doc_type, "lang": lang,
                         "digits": "indic" if indic else "western", "degrade": d, "dpi": dpi, "tables": tables}
                json.dump(truth, open(f"{out}/{pid}.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
                pages.append(pid)
    json.dump({"split": a.split, "pages": pages}, open(f"{out}/index.json", "w"), indent=1)
    print(f"{a.split}: {len(pages)} pages -> {out}")


if __name__ == "__main__":
    main()
