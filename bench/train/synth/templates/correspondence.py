"""Internal correspondence inside an invented institution: circulars, replies and routing slips,
with from / to / copy lines, routing checkboxes, a small follow-up table and margin notes."""
from .. import content as C
from . import line, block, checkboxes

DOC_TYPE, PHASE, LANGS = "correspondence", 2, ("ar", "en")
RENDER = {"stamp": 0.2}


def build(rng, lang):
    ar = lang == "ar"
    indic = ar and rng.random() < 0.45
    pick = lambda a, e: a if ar else e
    units = pick(C.AR_INV_UNITS, C.EN_INV_UNITS)
    B = [block("title", [line(rng.choice(pick(C.AR_OFF_TITLES, C.EN_OFF_TITLES)) + " " + C.ref_no(rng, lang, indic), "field")], "center")]
    f = [line(("من: " if ar else "From: ") + rng.choice(units)), line(("إلى: " if ar else "To: ") + rng.choice(units)),
         line(("نسخة إلى: " if ar else "CC: ") + rng.choice(units)),
         line(rng.choice(pick(C.AR_OFF_DATE, C.EN_OFF_DATE)) + ": " + C.date(rng, lang, indic), "field"),
         line(rng.choice(pick(C.AR_OFF_REF, C.EN_OFF_REF)) + ": " + C.ref_no(rng, lang, indic), "field"),
         line(rng.choice(pick(C.AR_OFF_SUBJ, C.EN_OFF_SUBJ)) + " " + rng.choice(pick(C.AR_OFF_SUBJECTS, C.EN_OFF_SUBJECTS)))]
    B.append(block("field", f[:rng.randint(4, 6)]))
    B.append(block("field", [checkboxes(rng.sample(pick(C.AR_OFF_ROUTE, C.EN_OFF_ROUTE), rng.randint(2, 4)), rng.randint(-1, 1))]))
    B.append(block("paragraph", [line(C.off_line(rng, lang, rng.randint(30, 75)), "mixed") for _ in range(rng.randint(2, 6))]))
    if rng.random() < 0.45:  # follow-up table
        hdr = ["ت", "الإجراء", "الجهة", "الموعد"] if ar else ["No.", "Action", "Owner", "Due"]
        rows = [[line(str(i + 1).translate(C.TO_INDIC if indic else {}), "serial"),
                 line(rng.choice(pick(C.AR_OFF_SUBJECTS, C.EN_OFF_SUBJECTS))), line(rng.choice(units)),
                 line(C.date(rng, lang, indic), "date")] for i in range(rng.randint(2, 5))]
        B.append({"type": "table", "bordered": rng.random() < 0.6, "cols": ["serial", "text", "text", "date"],
                  "header": [line(h) for h in hdr], "rows": rows})
    if rng.random() < 0.5:  # margin note of the receiving officer
        B.append(block("footer", [line(rng.choice(pick(C.AR_OFF_ROUTE, C.EN_OFF_ROUTE)) + " - " + C.person(rng, lang)),
                                  line(C.date(rng, lang, indic), "date")]))
    B.append(block("signature", [line(C.person(rng, lang)), line(rng.choice(pick(C.AR_OFF_SIGN, C.EN_OFF_SIGN)))], "end" if ar else "start"))
    return {"doc_type": DOC_TYPE, "lang": lang, "dir": "rtl" if ar else "ltr", "indic": indic, "blocks": B}
