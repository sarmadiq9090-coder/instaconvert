"""Invoice (فاتورة): seller block, invoice no/date/tax id fields, item table, totals."""
from .. import content as C
from . import line, block

DOC_TYPE, PHASE, LANGS = "invoice", 1, ("ar", "en")


def build(rng, lang):
    ar = lang == "ar"
    indic = ar and rng.random() < 0.35
    L = C.AR_INVOICE_LABELS if ar else C.EN_INVOICE_LABELS
    B = [block("header", [line(rng.choice(C.AR_ORGS_2 if ar else C.EN_ORGS)), line(C.ref_no(rng, lang, indic), "ref")], "start"),
         block("title", [line(L[0] if rng.random() < 0.7 else (L[1] if ar else "INVOICE"))], "center"),
         block("field", [line(L[2 if ar else 1] + ": " + C.ref_no(rng, lang, indic), "field"),
                         line(("التاريخ: " if ar else "Invoice date: ") + C.date(rng, lang, indic), "field"),
                         line(L[3 if ar else 4] + ": " + C.serial(rng, indic) + C.serial(rng, indic) + C.serial(rng, indic), "field"),
                         line(("اسم العميل: " if ar else "Bill to: ") + C.person(rng, lang))], rng.choice(["start", "end"]))]
    hdr = (["ت", "المادة", "الكمية", "سعر الوحدة", "المبلغ"] if ar else ["No.", "Item", "Qty", "Unit price", "Amount"])
    rows = []
    for i in range(rng.randint(2, 10)):
        item = rng.choice(C.AR_INVOICE_ITEMS if ar else C.EN_INVOICE_ITEMS)
        rows.append([line(str(i + 1).translate(C.TO_INDIC if indic else {}), "serial"),
                     line(item, "mixed" if ar and any(c.isascii() and c.isalpha() for c in item) else "text"),
                     line(C.serial(rng, indic) if rng.random() < 0.7 else str(rng.randint(1, 50)).translate(C.TO_INDIC if indic else {}), "serial"),
                     line(C.amount(rng, lang, indic), "amount"), line(C.amount(rng, lang, indic), "amount")])
    B.append({"type": "table", "bordered": rng.random() < 0.5, "cols": ["serial", "text", "serial", "amount", "amount"],
              "header": [line(h) for h in hdr], "rows": rows})
    tl = [L[7], L[8], L[9]] if ar else [L[8], L[9], L[10]]
    B.append(block("field", [line(t + ": " + C.amount(rng, lang, indic), "field") for t in tl], "end"))
    if rng.random() < 0.5:
        B.append(block("paragraph", [line(C.paragraph_line(rng, lang, 60), "mixed")]))
    return {"doc_type": DOC_TYPE, "lang": lang, "dir": "rtl" if ar else "ltr", "indic": indic, "blocks": B}
