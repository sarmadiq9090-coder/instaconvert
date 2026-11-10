"""Bill of quantities (جدول الكميات): item codes, descriptions, units (m², m³, t), quantities, rates, amounts."""
from .. import content as C
from .. import arm_c as A
from ._fam import ctx, kind_of, header, fields, table, cell, doc, footer

DOC_TYPE, PHASE, LANGS = "boq", 3, ("ar", "en")


def build(rng, lang):
    ar, indic = ctx(rng, lang)
    B = header(rng, lang, "جدول الكميات والأسعار" if ar else "BILL OF QUANTITIES", "city")
    B.append(fields(rng, lang, [(("رقم المشروع" if ar else "Project No."), A.code_id(rng, lang, indic)),
                                (("نسبة الإنجاز" if ar else "Progress"), A.percent(rng, lang, indic))]))
    hdr = ["ت", "وصف الفقرة", "الوحدة", "الكمية", "سعر الوحدة", "المبلغ"] if ar else ["Item", "Description", "Unit", "Qty", "Rate", "Amount"]
    rows = []
    for i in range(rng.randint(5, 15)):
        d = rng.choice(A.BOQ_AR if ar else A.BOQ_EN)
        if rng.random() < 0.4:
            d += " " + A.term(rng, lang, "building_material", A.BOQ_AR if ar else A.BOQ_EN)
        u = rng.choice(["م²", "م³", "م", "طن", "عدد"] if ar and rng.random() < 0.6 else ["m²", "m³", "m", "t", "nr", "LS"])
        rows.append([cell(A.code_id(rng, lang, indic) if rng.random() < 0.4 else C.serial(rng, indic), "ref"), cell(d, kind_of(d, ar)),
                     cell(u, kind_of(u, ar)), cell(A.num(rng, 0.5, 9000, rng.choice([0, 2, 3]), indic), "quantity"),
                     cell(C.amount(rng, lang, indic), "amount"), cell(C.amount(rng, lang, indic), "amount")])
    B.append(table(rng, hdr, rows, ["ref", "text", "text", "quantity", "amount", "amount"]))
    B.append(footer(rng, lang))
    return doc(DOC_TYPE, lang, B)
