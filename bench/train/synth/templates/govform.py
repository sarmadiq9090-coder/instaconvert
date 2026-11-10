"""Government-style form or certificate (استمارة / شهادة): labelled fields, IDs, Hijri and Gregorian dates."""
from .. import content as C
from .. import arm_c as A
from . import line, block
from ._fam import ctx, header, fields, doc, footer

DOC_TYPE, PHASE, LANGS = "govform", 3, ("ar", "en")


def build(rng, lang):
    ar, indic = ctx(rng, lang)
    cert = rng.random() < 0.4
    B = header(rng, lang, (rng.choice(["شهادة", "تأييد", "شهادة تخرج"]) if cert else rng.choice(["استمارة طلب", "استمارة معلومات"]))
               if ar else ("CERTIFICATE" if cert else "APPLICATION FORM"), "university")
    L = A.FORM_AR if ar else A.FORM_EN

    def val(k):  # value type follows the label (FORM_* order)
        if k in (0, 1, 11):
            return A.person(rng, lang)
        if k in (2, 6):
            return A.term(rng, lang, rng.choice(["city", "place"]) if ar else "city", C.AR_ORGS_1 if ar else C.EN_ORGS)
        if k == 3:
            return rng.choice(["أعزب", "متزوج", "متزوجة", "مطلق", "أرمل"] if ar else ["Single", "Married", "Divorced", "Widowed"])
        if k == 4:
            return A.code_id(rng, lang, indic)
        if k == 5:
            return A.term(rng, lang, "university", C.AR_ORGS_2 if ar else C.EN_ORGS)
        if k == 7:
            d = "07" + "".join(rng.choice("0123456789") for _ in range(9))
            return d.translate(C.TO_INDIC) if indic else d
        if k == 8:
            return rng.choice(["info", "admin", "hr", "office", "mail"]) + str(rng.randint(1, 99)) + "@" + rng.choice(["example.org", "example.com", "mail.example"])
        if k == 9:
            return A.term(rng, lang, "academic_discipline", A.SUBJECTS_AR if ar else A.SUBJECTS_EN)
        if k == 10:
            return str(rng.randint(1975, 2026)).translate(C.TO_INDIC if indic else {})
        return ""
    ks = sorted(rng.sample(range(len(L)), rng.randint(5, 10)))
    vals = [(L[k], val(k)) for k in ks]
    B.append(fields(rng, lang, vals))
    if cert:
        B.append(block("paragraph", [line(A.sentence(rng, lang)), line(A.sentence(rng, lang))], "start"))
    B.append(footer(rng, lang))
    return doc(DOC_TYPE, lang, B)
