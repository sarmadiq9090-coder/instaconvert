"""Price list / inventory (قائمة أسعار / جرد مخزني): SKU codes, units, stock quantities, discounts %."""
from .. import content as C
from .. import arm_c as A
from ._fam import ctx, kind_of, header, fields, table, cell, doc

DOC_TYPE, PHASE, LANGS = "pricelist", 3, ("ar", "en")


def build(rng, lang):
    ar, indic = ctx(rng, lang)
    inv = rng.random() < 0.5
    B = header(rng, lang, ("جرد المخزن" if inv else "قائمة الأسعار") if ar else ("STOCK INVENTORY" if inv else "PRICE LIST"), "city")
    B.append(fields(rng, lang, [(("تاريخ الجرد" if inv else "سارية من") if ar else ("Count date" if inv else "Valid from"), C.date(rng, lang, indic))]))
    if inv:
        hdr = ["الرمز", "المادة", "الوحدة", "الرصيد", "الحد الأدنى"] if ar else ["Code", "Item", "Unit", "On hand", "Min."]
        cols = ["ref", "text", "text", "quantity", "quantity"]
    else:
        hdr = ["الرمز", "المادة", "الوحدة", "السعر", "الخصم"] if ar else ["Code", "Item", "Unit", "Price", "Discount"]
        cols = ["ref", "text", "text", "amount", "quantity"]
    rows = []
    for _ in range(rng.randint(5, 16)):
        it = A.term(rng, lang, rng.choice(["food", "tool", "building_material", "medication"]), A.SHOP_AR if ar else A.SHOP_EN)
        u = rng.choice(A.AR_UNITS if ar and rng.random() < 0.7 else A.EN_UNITS)
        last = A.quantity(rng, lang, indic) if inv else A.percent(rng, lang, indic)
        mid = A.quantity(rng, lang, indic) if inv else C.amount(rng, lang, indic)
        rows.append([cell(A.code_id(rng, lang, indic), "ref"), cell(it, kind_of(it, ar)), cell(u, kind_of(u, ar)),
                     cell(mid, "quantity" if inv else "amount"), cell(last, "quantity")])
    B.append(table(rng, hdr, rows, cols))
    return doc(DOC_TYPE, lang, B)
