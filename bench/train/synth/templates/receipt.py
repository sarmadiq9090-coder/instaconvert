"""Receipt (وصل / إيصال): retail, restaurant or utility bill, with quantities in units, times and VAT %."""
from .. import content as C
from .. import arm_c as A
from ._fam import ctx, kind_of, header, fields, table, cell, doc, footer

DOC_TYPE, PHASE, LANGS = "receipt", 3, ("ar", "en")


def build(rng, lang):
    ar, indic = ctx(rng, lang)
    sub = rng.choice(["retail", "restaurant", "utility"])
    title = {"retail": ("إيصال بيع", "SALES RECEIPT"), "restaurant": ("فاتورة مطعم", "RESTAURANT BILL"),
             "utility": ("فاتورة خدمات", "UTILITY BILL")}[sub][0 if ar else 1]
    B = header(rng, lang, title, "city")
    B.append(fields(rng, lang, [(("رقم الإيصال" if ar else "Receipt No."), A.code_id(rng, lang, indic)),
                                (("التاريخ" if ar else "Date"), C.date(rng, lang, indic)),
                                (("الوقت" if ar else "Time"), A.time_(rng, lang, indic))]))
    hdr = ["المادة", "الكمية", "السعر", "المبلغ"] if ar else ["Item", "Qty", "Price", "Amount"]
    rows = []
    for _ in range(rng.randint(2, 12)):
        if sub == "restaurant":
            it = A.term(rng, lang, "food", A.SHOP_AR if ar else A.SHOP_EN)
        elif sub == "utility":
            it = rng.choice(["استهلاك الكهرباء", "استهلاك الماء", "رسوم ثابتة", "رسوم الصرف الصحي"] if ar else
                            ["Electricity usage", "Water usage", "Fixed charge", "Sewerage fee"])
        else:
            it = rng.choice(A.SHOP_AR if ar else A.SHOP_EN)
        rows.append([cell(it, kind_of(it, ar)), cell(A.quantity(rng, lang, indic), "quantity"),
                     cell(C.amount(rng, lang, indic), "amount"), cell(C.amount(rng, lang, indic), "amount")])
    B.append(table(rng, hdr, rows, ["text", "quantity", "amount", "amount"]))
    B.append(fields(rng, lang, [(("ضريبة القيمة المضافة " if ar else "VAT ") + A.percent(rng, lang, indic), C.amount(rng, lang, indic)),
                                (("الإجمالي" if ar else "Total"), C.amount(rng, lang, indic))], "end"))
    B.append(footer(rng, lang))
    return doc(DOC_TYPE, lang, B)
