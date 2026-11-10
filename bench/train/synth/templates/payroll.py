"""Payroll / HR sheet (قائمة رواتب): employee codes, occupations, allowances, deductions, net pay."""
from .. import content as C
from .. import arm_c as A
from ._fam import ctx, kind_of, header, fields, table, cell, doc, footer

DOC_TYPE, PHASE, LANGS = "payroll", 3, ("ar", "en")


def build(rng, lang):
    ar, indic = ctx(rng, lang)
    B = header(rng, lang, rng.choice(["قائمة الرواتب", "كشف الرواتب الشهري"]) if ar else rng.choice(["PAYROLL", "Monthly Payroll Sheet"]), "hospital")
    B.append(fields(rng, lang, [(("الشهر" if ar else "Month"), C.date(rng, lang, indic)),
                                (("القسم" if ar else "Department"), A.term(rng, lang, "academic_discipline", C.AR_ORGS_3 if ar else C.EN_ORGS))]))
    hdr = (["الرقم الوظيفي", "الاسم", "العنوان الوظيفي"] if ar else ["Emp. ID", "Name", "Job title"]) + \
          [rng.choice(A.HR_AR if ar else A.HR_EN) for _ in range(3)]
    rows = []
    for _ in range(rng.randint(4, 14)):
        job = A.term(rng, lang, "occupation", C.AR_TITLES if ar else C.EN_TITLES)
        rows.append([cell(A.code_id(rng, lang, indic), "ref"), cell(A.person(rng, lang), "text"), cell(job, kind_of(job, ar))] +
                    [cell(C.amount(rng, lang, indic), "amount") for _ in range(3)])
    B.append(table(rng, hdr, rows, ["ref", "text", "text", "amount", "amount", "amount"]))
    B.append(footer(rng, lang))
    return doc(DOC_TYPE, lang, B)
