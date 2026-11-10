"""School grade sheet or timetable (كشف درجات / جدول الحصص): marks, percentages, grades, days, times."""
from .. import content as C
from .. import arm_c as A
from ._fam import ctx, kind_of, header, fields, table, cell, doc, footer

DOC_TYPE, PHASE, LANGS = "gradesheet", 3, ("ar", "en")


def build(rng, lang):
    ar, indic = ctx(rng, lang)
    tt = rng.random() < 0.35
    B = header(rng, lang, ("جدول الحصص الأسبوعي" if tt else "كشف الدرجات") if ar else ("WEEKLY TIMETABLE" if tt else "GRADE SHEET"))
    y = rng.randint(2015, 2026)
    B.append(fields(rng, lang, [(("العام الدراسي" if ar else "Academic year"), A._d(f"{y}-{y + 1}" if rng.random() < 0.7 else f"{y}/{y + 1}", indic)),
                                (("الصف" if ar else "Class"), A.code_id(rng, lang, indic))]))
    subj = A.SUBJECTS_AR if ar else A.SUBJECTS_EN
    if tt:
        hdr = ["اليوم"] + [A.time_(rng, lang, indic) for _ in range(4)] if ar else ["Day"] + [A.time_(rng, lang, indic) for _ in range(4)]
        rows = [[cell(d, "text")] + [cell(A.term(rng, lang, "academic_discipline", subj), "text") for _ in range(4)]
                for d in (A.DAYS_AR if ar else A.DAYS_EN)[: rng.randint(4, 6)]]
        B.append(table(rng, hdr, rows, ["text"] * 5))
    else:
        hdr = ["المادة", "الدرجة", "النسبة", "التقدير"] if ar else ["Subject", "Mark", "Percent", "Grade"]
        rows = []
        for _ in range(rng.randint(5, 12)):
            s = A.term(rng, lang, "academic_discipline", subj)
            rows.append([cell(s, kind_of(s, ar)), cell(A.fraction(rng, indic) if rng.random() < 0.3 else A.num(rng, 0, 100, rng.choice([0, 1]), indic), "quantity"),
                         cell(A.percent(rng, lang, indic), "quantity"), cell(rng.choice(A.GRADES_AR if ar else A.GRADES_EN), "text")])
        B.append(table(rng, hdr, rows, ["text", "quantity", "quantity", "text"]))
        B.append(fields(rng, lang, [(("المعدل" if ar else "Average"), A.percent(rng, lang, indic))], "end"))
    B.append(footer(rng, lang))
    return doc(DOC_TYPE, lang, B)
