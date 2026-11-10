"""Academic / research table (جدول بحثي): variables, means, ranges, percentages, fractions, sentence captions."""
from .. import content as C
from .. import arm_c as A
from . import line, block
from ._fam import ctx, kind_of, header, table, cell, doc

DOC_TYPE, PHASE, LANGS = "academic", 3, ("ar", "en")


def build(rng, lang):
    ar, indic = ctx(rng, lang)
    B = header(rng, lang, (("جدول " if ar else "Table ") + A.num(rng, 1, 20, 0, indic)), "university")
    B.append(block("paragraph", [line(A.sentence(rng, lang))], "start"))
    hdr = ["المتغير", "المتوسط", "الانحراف", "المدى", "النسبة"] if ar else ["Variable", "Mean", "SD", "Range", "Share"]
    rows = []
    for _ in range(rng.randint(4, 12)):
        v = A.term(rng, lang, rng.choice(["academic_discipline", "chemical_element", "disease", "occupation"]), A.SUBJECTS_AR if ar else A.SUBJECTS_EN)
        rows.append([cell(v, kind_of(v, ar)), cell(A.num(rng, 0, 1000, 2, indic), "quantity"), cell(A.num(rng, 0, 50, 2, indic), "quantity"),
                     cell(A.range_(rng, lang, indic), "quantity"), cell(A.percent(rng, lang, indic), "quantity")])
    B.append(table(rng, hdr, rows, ["text", "quantity", "quantity", "quantity", "quantity"]))
    B.append(block("footer", [line(A.sentence(rng, lang))], "start"))
    return doc(DOC_TYPE, lang, B)
