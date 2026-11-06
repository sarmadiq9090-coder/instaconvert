"""Synthetic text-layer statement PDFs (no real data). Seeded and deterministic.

usage: python bench/gen/textpdf.py OUT_DIR [--seed N] [--rows N] [--shape totals|balance] [--wrong]

Writes OUT_DIR/<name>.pdf and OUT_DIR/<name>.truth.json. Arabic text is written in
visual order (as many real PDF producers do), so readers must restore logical order.
"""
import argparse, json, random, pathlib
from reportlab.pdfgen import canvas
from reportlab.lib.pagesizes import A4
from reportlab.pdfbase import pdfmetrics
from reportlab.pdfbase.ttfonts import TTFont

FONT_DIRS = ["/usr/share/fonts/truetype/noto", "/usr/share/fonts/truetype/dejavu", "C:/Windows/Fonts", str(pathlib.Path(__file__).parent / "fonts")]
DETAILS = ["تسديد فاتورة كهرباء", "رواتب الموظفين", "مشتريات قرطاسية", "أجور نقل بضاعة", "صيانة مولدة المكتب",
           "سلفة نثرية", "إيجار المخزن", "عمولة مصرفية", "اشتراك Microsoft 365", "شراء طابعة HP", "فاتورة INV-117"]

def font(name):
    for d in FONT_DIRS:
        p = pathlib.Path(d) / name
        if p.exists():
            return str(p)
    raise SystemExit(f"font {name} not found")

def visual(s):
    """Logical → visual order for one RTL line: words reversed, Arabic words' letters
    reversed, runs of LTR words (Latin, numbers) keep their own left-to-right order."""
    is_ar = lambda w: any("\u0600" <= c <= "\u06ff" for c in w)
    words = list(reversed(s.split(" ")))
    out, i = [], 0
    while i < len(words):
        if is_ar(words[i]):
            out.append(words[i][::-1]); i += 1
            continue
        j = i
        while j < len(words) and not is_ar(words[j]):
            j += 1
        out.extend(reversed(words[i:j])); i = j
    return " ".join(out)

def rows_for(rng, n, shape):
    rows, bal = [], 1_000_000
    days = sorted(rng.sample(range(0, 360), n)) if n <= 360 else sorted(rng.randint(0, 359) for _ in range(n))
    for i in range(1, n + 1):
        m, d = days[i - 1] // 30 + 1, min(days[i - 1] % 30 + 1, 28)
        amt = rng.randint(5, 900) * 1000
        r = {"serial": str(i), "date": f"{d:02d}/{m:02d}/2025", "details": rng.choice(DETAILS)}
        if shape == "balance":
            if rng.random() < 0.5:
                r["debit"], r["credit"] = f"{amt:,}", ""; bal -= amt
            else:
                r["debit"], r["credit"] = "", f"{amt:,}"; bal += amt
            r["balance"] = f"{bal:,}"
        else:
            r["amount"] = f"{amt:,}"
        rows.append(r)
    return rows

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out"); ap.add_argument("--seed", type=int, default=1); ap.add_argument("--rows", type=int, default=30)
    ap.add_argument("--shape", default="totals"); ap.add_argument("--wrong", action="store_true", help="print a wrong total")
    ap.add_argument("--name", default=None)
    a = ap.parse_args()
    rng = random.Random(a.seed)
    out = pathlib.Path(a.out); out.mkdir(parents=True, exist_ok=True)
    name = a.name or f"text_{a.shape}_s{a.seed}"
    pdfmetrics.registerFont(TTFont("Naskh", font("NotoNaskhArabic-Regular.ttf")))
    pdfmetrics.registerFont(TTFont("Sans", font("NotoSans-Regular.ttf")))
    pdfmetrics.registerFont(TTFont("Mixed", font("DejaVuSans.ttf")))
    rows = rows_for(rng, a.rows, a.shape)
    cols = (["balance", "credit", "debit", "details", "date", "serial"] if a.shape == "balance" else ["amount", "details", "date", "serial"])  # visual left→right
    heads = {"serial": "ت", "date": "التاريخ", "details": "التفاصيل", "amount": "المبلغ", "debit": "مدين", "credit": "دائن", "balance": "الرصيد"}
    widths = {"serial": 30, "date": 70, "details": 190, "amount": 90, "debit": 75, "credit": 75, "balance": 85}
    W, H = A4
    per_page = 32
    c = canvas.Canvas(str(out / f"{name}.pdf"), pagesize=A4)
    total = sum(int(r["amount"].replace(",", "")) for r in rows) if a.shape != "balance" else None
    printed = total + (1000 if a.wrong else 0) if total is not None else None
    pages = [rows[i:i + per_page] for i in range(0, len(rows), per_page)]
    rh = 20
    for pi, chunk in enumerate(pages):
        x0 = (W - sum(widths[k] for k in cols)) / 2
        top = H - 70
        c.setFont("Naskh", 14)
        c.drawCentredString(W / 2, H - 45, visual("كشف حساب تجريبي"))
        lines = [{k: heads[k] for k in cols}]
        if pi == 0 and a.shape == "balance":
            lines.append({"details": "رصيد سابق", "balance": "1,000,000"})
        lines += chunk
        last = pi == len(pages) - 1
        if last and printed is not None:
            lines.append({"details": "المجموع", "amount": f"{printed:,}"})
        y = top
        for li, r in enumerate(lines):
            x = x0
            for k in cols:
                w = widths[k]
                c.rect(x, y - rh, w, rh)
                v = r.get(k, "")
                if v:
                    ar = any("\u0600" <= ch <= "\u06ff" for ch in v)
                    latin = any("A" <= ch <= "z" for ch in v)
                    c.setFont(("Mixed" if latin else "Naskh") if ar else "Sans", 9)
                    c.drawCentredString(x + w / 2, y - rh + 6, visual(v) if ar else v)
                x += w
            y -= rh
        c.showPage()
    c.save()
    truth = {"name": name, "shape": a.shape, "rows": rows, "printed_total": printed, "wrong_total": a.wrong}
    (out / f"{name}.truth.json").write_text(json.dumps(truth, ensure_ascii=False, indent=1))
    print(out / f"{name}.pdf")

if __name__ == "__main__":
    main()
