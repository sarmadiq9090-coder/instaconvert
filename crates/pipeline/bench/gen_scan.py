# Synthetic scanned statements, letters, memos and invoices + ground truth for the OCR accuracy
# gate. No real data.
# Port of the bake-off generator (scratchpad/bakeoff/gen2.py), split by SEED and by FONT:
#   calib: seeds 100+, calib fonts      gate: seeds 900+, held-out fonts
# The gate's Arabic-Indic digit fonts (DejaVu) are never used for kNN templates or CRNN
# training (engines/indic-digits/train/crnn.py uses Noto Arabic + FreeSerif/FreeMono).
#
# usage: python3 -I gen_scan.py OUTDIR --split calib|gate [--quick]
# Writes OUTDIR/<split>/<name>.png and <name>.json (truth, in printed form).
import argparse, io, json, os, random, re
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


# ------------------------------------------------------------------ letters, memos, invoices
# Pages of running text with numbers inside the lines. Truth per line: logical text, every
# number as printed, and its box on the 300 dpi page. Each page has one body font; digits and
# Latin words take their own font ("runs", as a word processor does) or come from one font
# that has every script ("single", shaped and ordered by raqm).
NUM_RE = re.compile(r"[0-9٠-٩]+(?:[,./\-٬٫][0-9٠-٩]+)*")
AR_MONTHS = ["كانون الثاني", "شباط", "آذار", "نيسان", "أيار", "حزيران", "تموز", "آب", "أيلول", "تشرين الأول", "تشرين الثاني", "كانون الأول"]
AR_FIRMS = ["شركة النور للتجارة", "مؤسسة الرافدين", "شركة دجلة للمقاولات", "مكتب الفرات للخدمات", "شركة بابل للنقل"]
AR_ITEMS = ["طابعة مكتبية", "حبر طابعة", "ورق تصوير", "صيانة أجهزة", "أجور نقل", "مولدة صغيرة", "قرطاسية متنوعة", "خدمات تنظيف"]
EN_FIRMS = ["Northern Trading Co.", "Tigris Contracting Ltd.", "Babylon Transport", "Euphrates Services", "Al-Noor Supplies"]
EN_ITEMS = ["Office printer", "Printer toner", "Copy paper", "Device maintenance", "Freight charges", "Small generator", "Stationery", "Cleaning services"]
# Placeholders: {amt} money, {date} date, {n} a reference number, {small} a short count, {month}
AR_PLAIN = ["ونرجو تسديد المبلغ قبل نهاية الشهر الحالي", "شاكرين لكم حسن تعاونكم معنا", "يرجى الاطلاع واتخاذ ما يلزم بهذا الشأن",
            "نود إعلامكم بأن الحسابات قد روجعت أصوليا", "وتقبلوا فائق الاحترام والتقدير", "ونأمل منكم الرد في أقرب وقت ممكن"]
AR_NUMERIC = ["نرفق لكم فاتورة بمبلغ {amt} دينار عن شهر {month}", "ونرجو تسديد المبلغ قبل تاريخ {date} حسب الاتفاق",
              "بلغ رصيد حسابكم {amt} دينار بتاريخ {date}", "تم تحويل مبلغ {amt} إلى حسابكم المرقم {n}",
              "استنادا إلى العقد المرقم {n} في {date} نبلغكم بما يأتي", "يبلغ عدد الموظفين {small} موظفا في الفرع الرئيسي",
              "مدة العقد {small} شهرا تبدأ من {date}", "وفي حال التأخير تضاف غرامة قدرها {amt} دينار",
              "الفترة من {date} إلى {date2} بكلفة {amt}", "الهاتف {phone} في أوقات الدوام الرسمي"]
AR_LATIN = ["اشتراك Microsoft 365 بمبلغ {amt} دينار", "الفاتورة INV-{code} صدرت بتاريخ {date}", "شراء طابعة HP بسعر {amt} دينار",
            "شحنة DHL رقم {n} وصلت في {date}", "صيانة جهاز UPS عدد {small} لشهر {month}", "نظام SAP يعمل منذ {date} دون انقطاع",
            "تم شراء حبر Canon وجهاز Dell Latitude للمكتب", "أرسل التقرير إلى البريد finance@example.com قبل {date}"]
EN_PLAIN = ["Please review the attached documents and reply soon.", "We thank you for your continued cooperation.",
            "Our accounts have been reviewed in the usual way.", "Please let us know if anything needs to be changed."]
EN_NUMERIC = ["We enclose invoice No. {n} for the amount of {amt} IQD.", "Payment is due by {date} as agreed in the contract.",
              "The balance of your account on {date} was {amt} IQD.", "A transfer of {amt} was made to account {n} today.",
              "Under contract {n} of {date} we inform you as follows.", "The branch employs {small} people on the main site.",
              "The contract runs for {small} months starting {date}.", "A late fee of {amt} IQD applies after {date}.",
              "The period from {date} to {date2} costs {amt} IQD.", "Call {phone} during working hours for help."]


def has_ar(s):
    return any("ء" <= c <= "ي" or "ٱ" <= c <= "ۓ" for c in s)


def rtl_visual(words):
    """Logical words of an Arabic line -> left-to-right visual order (the bidi rule for a
    right-to-left paragraph: a Latin word gathers the numbers after it, a number after Arabic
    stands alone, so numbers side by side print in reverse)."""
    runs = []
    for w in words:
        latin = any("A" <= c <= "z" for c in w)
        if not has_ar(w) and (latin or (runs and runs[-1][0])):
            if runs and runs[-1][0]:
                runs[-1][1].append(w)
                continue
            runs.append((True, [w]))
        else:
            runs.append((False, [w]))
    return [w for _, ws in reversed(runs) for w in ws]


class TextPage:
    def __init__(s, cx, rtl, single=False):
        s.cx, s.rtl, s.single = cx, rtl, single
        s.img = Image.new("L", (W, H), 255)
        s.dr = ImageDraw.Draw(s.img)
        rng = cx.rng
        pick = lambda role: rng.choice(FONTS[role][0 if cx.split == "calib" else 1])
        s.paths = {r: pick(r) for r in ("ar", "ar_bold", "mixed", "latin", "latin_bold", "num", "num_bold", "indic", "indic_bold")}
        s.lines = []

    def font(s, role, size):
        return ImageFont.truetype(s.paths[role], size)

    def word_font(s, w, size, bold):
        b = "_bold" if bold else ""
        if any("٠" <= c <= "٩" for c in w) and not has_ar(w):
            f = s.font("indic" + b, size - 4)
        elif has_ar(w) and any("0" <= c <= "9" or "٠" <= c <= "٩" for c in w):
            f = s.font("mixed", size)
        elif has_ar(w):
            f = s.font("ar" + b, size)
        elif any("A" <= c <= "z" for c in w):
            f = s.font("latin" + b, size - 4)
        else:
            f = s.font("num" + b, size - 4)
        # Noto Arabic fonts lack some of ":/-.,": a word processor falls back, so do we.
        missing = bytes(f.getmask("￿"))
        return f if all(bytes(f.getmask(c)) != missing for c in w) else s.font("mixed", size)

    def line_width(s, words, size, bold):
        fw = [(s.word_font(w, size, bold), w) for w in words]
        gap = int(s.font("ar", size).getlength(" ")) + 2
        return sum(int(f.getlength(w, direction="rtl" if has_ar(w) else "ltr")) for f, w in fw) + gap * (len(words) - 1)

    def text(s, text, y, size=48, bold=False, align="start", x=None):
        """Draw one line; align start/end/center in the reading direction, or at `x`."""
        ar = has_ar(text) or any("٠" <= c <= "٩" for c in text)
        left, right = 170, W - 170
        words = text.split()
        if ar and s.single:
            f = s.font("mixed", size)
            width = int(f.getlength(text, direction="rtl"))
        elif ar:
            width = s.line_width(words, size, bold)
        else:
            f = s.font("latin_bold" if bold else "latin", size)
            width = int(f.getlength(text))
        if x is None:
            start_right = ar
            if align == "center":
                x = (W - width) // 2
            elif (align == "start") == start_right:
                x = right - width
            else:
                x = left
        if ar and not s.single:
            cur, gap = x, int(s.font("ar", size).getlength(" ")) + 2
            for w in rtl_visual(words):
                f = s.word_font(w, size, bold)
                d = "rtl" if has_ar(w) else "ltr"
                s.dr.text((cur, y + size), w, font=f, fill=0, anchor="ls", direction=d)
                cur += int(f.getlength(w, direction=d)) + gap
        elif ar:
            s.dr.text((x, y + size), text, font=f, fill=0, anchor="ls", direction="rtl")
        else:
            s.dr.text((x, y + size), text, font=f, fill=0, anchor="ls")
        s.lines.append({"text": text, "numbers": NUM_RE.findall(text), "bbox": [x, y - size // 4, width, size * 3 // 2]})
        return y + int(size * 1.9)


def fill(tpl, rng, indic):
    """A template's placeholders from `rng`; numbers print in the page's digits."""
    dt = lambda: f"{rng.randint(1, 28):02d}/{rng.randint(1, 12):02d}/{rng.randint(2023, 2026)}"
    m = rng.choice([rng.randint(5, 900) * 1000, rng.randint(1000, 999999), rng.randint(1000, 99999) + rng.choice([0.25, 0.5, 0.75])])
    amt = f"{m:,.2f}" if isinstance(m, float) else f"{m:,}"
    vals = {"amt": amt, "date": dt(), "date2": dt(), "n": str(rng.randint(100, 99999)), "small": str(rng.randint(2, 48)),
            "phone": f"0770 {rng.randint(100, 999)} {rng.randint(1000, 9999)}" if rng.random() < 0.5 else f"0770-{rng.randint(100, 999)}-{rng.randint(1000, 9999)}"}
    out = tpl
    for k, v in vals.items():
        out = out.replace("{" + k + "}", dig(v, indic))
    # A Latin code keeps Western digits, whatever the page's digits are.
    return out.replace("{month}", rng.choice(AR_MONTHS)).replace("{code}", str(rng.randint(100, 99999)))


def body_lines(rng, n, plain, numeric, latin, indic):
    """`n` lines, about two thirds with numbers; templates do not repeat on a page."""
    nums = rng.sample(numeric, min(len(numeric), n * 2 // 3))
    lat = rng.sample(latin, min(len(latin), max(1, n // 3))) if latin else []
    rest = rng.sample(plain, min(len(plain), max(0, n - len(nums) - len(lat))))
    tpls = nums + lat + rest
    rng.shuffle(tpls)
    return [fill(t, rng, indic) for t in tpls[:n]]


def doc_date(rng, indic):
    return dig(f"{rng.randint(1, 28):02d}/{rng.randint(1, 12):02d}/{rng.randint(2023, 2026)}", indic)


def letter_ar(cx, indic, single=False):
    rng = cx.rng
    p = TextPage(cx, True, single)
    y = p.text(rng.choice(AR_FIRMS), 150, 58, True, "center")
    y = p.text("قسم الحسابات", y, 46, False, "center") + 40
    p.text(f"العدد: {dig(str(rng.randint(100, 9999)), indic)}/{rng.choice('قكمن')}", y, 44, False, "start")
    y = p.text(f"التاريخ: {doc_date(rng, indic)}", y, 44, False, "end") + 60
    y = p.text(f"السادة {rng.choice(AR_FIRMS)} المحترمون", y, 50) + 20
    y = p.text(f"الموضوع: تسديد الفاتورة رقم {dig(str(rng.randint(100, 9999)), indic)}", y, 50, True) + 30
    for t in body_lines(rng, 9, AR_PLAIN, AR_NUMERIC, AR_LATIN if not indic else [], indic):
        y = p.text(t, y, 50)
    y = p.text("مع التقدير", y + 60, 48, False, "center")
    p.text("مدير الحسابات", y + 120, 48, False, "end")
    return p.img, [], p.lines


def letter_en(cx, indic):
    rng = cx.rng
    p = TextPage(cx, False)
    y = p.text(rng.choice(EN_FIRMS), 150, 58, True, "center")
    y = p.text("Accounts Department", y, 46, False, "center") + 40
    p.text(f"Ref: {rng.randint(100, 9999)}/{rng.choice('ABKM')}", y, 44, False, "start")
    y = p.text(f"Date: {doc_date(rng, False)}", y, 44, False, "end") + 60
    y = p.text(f"Dear {rng.choice(EN_FIRMS)},", y, 50) + 20
    y = p.text(f"Subject: settlement of invoice No. {rng.randint(100, 9999)}", y, 50, True) + 30
    for t in body_lines(rng, 9, EN_PLAIN, EN_NUMERIC, [], False):
        y = p.text(t, y, 50)
    y = p.text("Yours faithfully,", y + 60, 48)
    p.text("Accounts Manager", y + 120, 48)
    return p.img, [], p.lines


def memo_ar(cx, indic):
    """Heavy on Latin words; one font holds every script."""
    rng = cx.rng
    p = TextPage(cx, True, single=True)
    y = p.text("مذكرة داخلية", 150, 60, True, "center") + 40
    y = p.text("إلى: قسم الحسابات", y, 48)
    y = p.text("من: الإدارة العامة", y, 48)
    y = p.text(f"التاريخ: {doc_date(rng, indic)}", y, 48)
    y = p.text(f"الموضوع: متابعة العقد رقم {dig(str(rng.randint(100, 9999)), indic)}", y, 48) + 50
    for t in body_lines(rng, 10, AR_PLAIN, AR_NUMERIC, AR_LATIN, indic):
        y = p.text(t, y, 50)
    return p.img, [], p.lines


def memo_en(cx, indic):
    rng = cx.rng
    p = TextPage(cx, False)
    y = p.text("Internal memo", 150, 60, True, "center") + 40
    y = p.text("To: Accounts Department", y, 48)
    y = p.text("From: General Management", y, 48)
    y = p.text(f"Date: {doc_date(rng, False)}", y, 48)
    y = p.text(f"Subject: contract No. {rng.randint(100, 9999)}", y, 48) + 50
    for t in body_lines(rng, 10, EN_PLAIN, EN_NUMERIC, [], False):
        y = p.text(t, y, 50)
    return p.img, [], p.lines


def invoice_rows(rng, n, items, indic_unused=False):
    return [{"serial": str(i + 1), "details": rng.choice(items), "amount": fmt(float(rng.randint(5, 900) * 1000))} for i in range(n)]


def invoice_ar(cx, indic):
    rng = cx.rng
    p = TextPage(cx, True)
    y = p.text("فاتورة", 150, 64, True, "center") + 30
    y = p.text(f"رقم الفاتورة: {dig(str(rng.randint(100, 99999)), indic)}", y, 48)
    y = p.text(f"تاريخ الفاتورة: {doc_date(rng, indic)}", y, 48)
    y = p.text(f"اسم الزبون: {rng.choice(AR_FIRMS)}", y, 48) + 40
    rows = invoice_rows(rng, 6, AR_ITEMS)
    total = round(sum(num(r["amount"]) for r in rows), 2)
    cols = {"serial": (2130, 2300), "details": (1000, 2130), "amount": (300, 1000)}
    order = ["serial", "details", "amount"]
    hdr = {"serial": "ت", "details": "البيان", "amount": "المبلغ"}
    tot = {"details": "المجموع", "amount": fmt(total)}
    draw_table(p.dr, cx, cols, order, y, 90, hdr, rows, tot, indic, "ar")
    y += 90 * (len(rows) + 2) + 70
    tax = rng.choice([5, 10, 15])
    y = p.text(f"الضريبة بنسبة {dig(str(tax), indic)} بالمئة مقدارها {dig(fmt(round(total * tax / 100, 2)), indic)} دينار", y, 48)
    y = p.text(f"المبلغ الكلي {dig(fmt(round(total * (100 + tax) / 100, 2)), indic)} دينار فقط", y, 48, True)
    y = p.text(f"آخر موعد للدفع {doc_date(rng, indic)}", y, 48)
    p.text("شكرا لتعاملكم معنا", y + 40, 46, False, "center")
    return p.img, [table_truth(cols, hdr, rows, tot)], p.lines


def invoice_en(cx, indic):
    rng = cx.rng
    p = TextPage(cx, False)
    y = p.text("INVOICE", 150, 64, True, "center") + 30
    y = p.text(f"Invoice No: INV-{rng.randint(100, 99999)}", y, 48)
    y = p.text(f"Invoice date: {doc_date(rng, False)}", y, 48)
    y = p.text(f"Customer: {rng.choice(EN_FIRMS)}", y, 48) + 40
    rows = invoice_rows(rng, 6, EN_ITEMS)
    total = round(sum(num(r["amount"]) for r in rows), 2)
    cols = {"serial": (180, 340), "details": (340, 1500), "amount": (1500, 2200)}
    order = ["serial", "details", "amount"]
    hdr = {"serial": "No.", "details": "Description", "amount": "Amount"}
    tot = {"details": "Total", "amount": fmt(total)}
    draw_table(p.dr, cx, cols, order, y, 90, hdr, rows, tot, False, "en")
    y += 90 * (len(rows) + 2) + 70
    tax = rng.choice([5, 10, 15])
    y = p.text(f"Tax at {tax} percent comes to {fmt(round(total * tax / 100, 2))} IQD", y, 48)
    y = p.text(f"Total due {fmt(round(total * (100 + tax) / 100, 2))} IQD only", y, 48, True)
    y = p.text(f"Payment is due by {doc_date(rng, False)}", y, 48)
    p.text("Thank you for your business.", y + 40, 46, False, "center")
    return p.img, [table_truth(cols, hdr, rows, tot)], p.lines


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
# Their seeds live apart from KINDS (base + 500 + ...), so adding here never moves an old page.
TEXT_KINDS = [  # name, builder, indic, doc_type, lang
    ("letter_ar_w", letter_ar, False, "letter_ar", "ar"),
    ("letter_ar_i", letter_ar, True, "letter_ar", "ar"),
    ("letter_en", letter_en, False, "letter_en", "en"),
    ("memo_ar_w", memo_ar, False, "memo_ar", "ar"),
    ("memo_ar_i", memo_ar, True, "memo_ar", "ar"),
    ("memo_en", memo_en, False, "memo_en", "en"),
    ("invoice_ar_w", invoice_ar, False, "invoice_ar", "ar"),
    ("invoice_ar_i", invoice_ar, True, "invoice_ar", "ar"),
    ("invoice_en", invoice_en, False, "invoice_en", "en"),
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
        for ki, (name, fn, indic, doc_type, lang) in enumerate(TEXT_KINDS):
            seed = base + 500 + si * 20 + ki
            img, tables, lines = fn(Ctx(a.split, random.Random(seed)), indic)
            for d in degr:
                im, dpi = degrade(img, d, seed)
                pid = f"{name}_s{seed}_{d}"
                im.save(f"{out}/{pid}.png")
                truth = {"id": pid, "split": a.split, "seed": seed, "doc_type": doc_type, "lang": lang, "group": "text",
                         "digits": "indic" if indic else "western", "degrade": d, "dpi": dpi, "tables": tables, "lines": lines}
                json.dump(truth, open(f"{out}/{pid}.json", "w", encoding="utf-8"), ensure_ascii=False, indent=1)
                pages.append(pid)
    json.dump({"split": a.split, "pages": pages}, open(f"{out}/index.json", "w"), indent=1)
    print(f"{a.split}: {len(pages)} pages -> {out}")


if __name__ == "__main__":
    main()
