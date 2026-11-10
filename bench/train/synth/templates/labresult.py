"""Lab results / prescription-style table (نتائج تحليل), synthetic only: tests, values, units, reference ranges."""
from .. import content as C
from .. import arm_c as A
from ._fam import ctx, kind_of, header, fields, table, cell, doc, footer

DOC_TYPE, PHASE, LANGS = "labresult", 3, ("ar", "en")


def build(rng, lang):
    ar, indic = ctx(rng, lang)
    rx = rng.random() < 0.3
    B = header(rng, lang, ("وصفة علاجية" if rx else "نتائج التحاليل المختبرية") if ar else ("PRESCRIPTION" if rx else "LABORATORY REPORT"), "hospital")
    B.append(fields(rng, lang, [(("رقم المريض" if ar else "Patient ID"), A.code_id(rng, lang, indic)),
                                (("تاريخ الفحص" if ar else "Collected"), C.date(rng, lang, indic) + " " + A.time_(rng, lang, indic))]))
    if rx:
        hdr = ["الدواء", "الجرعة", "عدد المرات", "المدة"] if ar else ["Medicine", "Dose", "Frequency", "Duration"]
        rows = []
        for _ in range(rng.randint(2, 6)):
            m = A.term(rng, lang, "medication", A.LAB_TESTS_AR if ar else A.LAB_TESTS_EN)
            rows.append([cell(m, kind_of(m, ar)), cell(A.quantity(rng, lang, indic), "quantity"),
                         cell(A.fraction(rng, indic) if rng.random() < 0.3 else A.num(rng, 1, 4, 0, indic), "quantity"),
                         cell(A.range_(rng, lang, indic), "quantity")])
        B.append(table(rng, hdr, rows, ["text", "quantity", "quantity", "quantity"]))
    else:
        hdr = ["الفحص", "النتيجة", "الوحدة", "المدى الطبيعي"] if ar else ["Test", "Result", "Unit", "Reference range"]
        rows = []
        for _ in range(rng.randint(4, 14)):
            t = rng.choice(A.LAB_TESTS_AR if ar else A.LAB_TESTS_EN)
            u = rng.choice(["mg/dL", "mmol/L", "g/dL", "U/L", "%", "x10^9/L", "ng/mL"])
            rows.append([cell(t, kind_of(t, ar)), cell(A.num(rng, 0, 400, rng.choice([0, 1, 2]), indic), "quantity"),
                         cell(u, "mixed" if ar else "text"), cell(A.range_(rng, lang, indic), "quantity")])
        B.append(table(rng, hdr, rows, ["text", "quantity", "text", "quantity"]))
    B.append(footer(rng, lang))
    return doc(DOC_TYPE, lang, B)
