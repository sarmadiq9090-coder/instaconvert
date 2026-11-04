"""Bank statement / ledger (كشف حساب): header fields + a table with dates, details, amounts, balance."""
from .. import content as C
from . import line, block

DOC_TYPE, PHASE, LANGS = "statement", 1, ("ar", "en")


def build(rng, lang):
    ar = lang == "ar"
    indic = ar and rng.random() < 0.35
    blocks = [block("header", [line(rng.choice(C.AR_ORGS_2 if ar else C.EN_ORGS))], "center"),
              block("title", [line("كشف حساب" if ar else rng.choice(["Statement of Account", "ACCOUNT STATEMENT"]))], "center")]
    acct = C.serial(rng, indic) + C.serial(rng, indic)
    blocks.append(block("field", [
        line((("رقم الحساب: " if ar else "Account No.: ") + acct), "field"),
        line((("الفترة من " if ar else "Period from ") + C.date(rng, lang, indic) + (" إلى " if ar else " to ") + C.date(rng, lang, indic)), "field"),
        line((("اسم العميل: " if ar else "Customer: ") + C.person(rng, lang)), "field"),
    ]))
    shape = rng.choice(["balance", "totals"])
    if ar:
        hdr = ["ت", "التاريخ", "البيان", "مدين", "دائن", "الرصيد"] if shape == "balance" else ["ت", "التاريخ", "التفاصيل", "المبلغ"]
    else:
        hdr = ["No.", "Date", "Description", "Debit", "Credit", "Balance"] if shape == "balance" else ["No.", "Date", "Details", "Amount"]
    cols = ["serial", "date", "text"] + (["amount", "amount", "amount"] if shape == "balance" else ["amount"])
    rows = []
    for i in range(rng.randint(6, 18)):
        det = rng.choice(C.AR_DETAILS if ar else C.EN_DETAILS)
        if rng.random() < 0.3:
            det += " " + (rng.choice(C.AR_ACCOUNTING) if ar else C.ref_no(rng, lang))
        r = [line(C.serial(rng, indic) if rng.random() < 0.5 else str(i + 1).translate(C.TO_INDIC if indic else {}), "serial"),
             line(C.date(rng, lang, indic), "date"), line(det, "mixed" if any(c.isascii() and c.isalpha() for c in det) and ar else "text")]
        if shape == "balance":
            a = C.amount(rng, lang, indic)
            r += ([line(a, "amount"), line("", "amount")] if rng.random() < 0.5 else [line("", "amount"), line(a, "amount")])
            r.append(line(C.amount(rng, lang, indic), "amount"))
        else:
            r.append(line(C.amount(rng, lang, indic), "amount"))
        rows.append(r)
    blocks.append({"type": "table", "bordered": rng.random() < 0.6, "cols": cols,
                   "header": [line(h) for h in hdr], "rows": rows})
    blocks.append(block("field", [line(((rng.choice(["المجموع: ", "الإجمالي: ", "الرصيد الختامي: "]) if ar else
                                         rng.choice(["Total: ", "Closing balance: ", "Carried forward: "])) + C.amount(rng, lang, indic)), "field")], "end"))
    return {"doc_type": DOC_TYPE, "lang": lang, "dir": "rtl" if ar else "ltr", "indic": indic, "blocks": blocks}
