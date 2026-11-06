"""Outgoing official letter from an invented institution: letterhead, ref and date lines, subject,
addressee, body, signature block, copies list. The renderer lays a lettered stamp over some lines."""
from .. import content as C
from . import line, block

DOC_TYPE, PHASE, LANGS = "outgoing_letter", 2, ("ar", "en")
RENDER = {"stamp": 0.3}


def build(rng, lang):
    ar = lang == "ar"
    indic = ar and rng.random() < 0.5
    pick = lambda a, e: a if ar else e
    head = [line(C.inv_body(rng, lang)), line(rng.choice(pick(C.AR_INV_UNITS, C.EN_INV_UNITS)))]
    if rng.random() < 0.35:  # bilingual letterhead line
        other = "en" if ar else "ar"
        head.append(line(C.inv_body(rng, other), "mixed" if ar else "text"))
    if rng.random() < 0.5:
        tel = C.digits(rng, 9, indic)
        head.append(line(("هاتف: " if ar else "Tel: ") + tel + (" ص.ب " if ar else " P.O. Box ") + C.digits(rng, 4, indic), "field"))
    B = [block("header", head, rng.choice(["start", "center"]))]
    ref = rng.choice(pick(C.AR_OFF_REF, C.EN_OFF_REF)) + ": " + C.ref_no(rng, lang, indic)
    dat = rng.choice(pick(C.AR_OFF_DATE, C.EN_OFF_DATE)) + ": " + C.date(rng, lang, indic)
    # sometimes on one line, sometimes two; sometimes Hijri and Gregorian together
    if ar and rng.random() < 0.25:
        dat += " الموافق " + C.date(rng, lang, not indic if rng.random() < 0.3 else indic)
    B.append(block("field", [line(ref + "   " + dat, "field")] if rng.random() < 0.3 else [line(ref, "field"), line(dat, "field")],
                   "end" if ar else "start"))
    B.append(block("title", [line(rng.choice(pick(C.AR_OFF_TITLES, C.EN_OFF_TITLES)))], "center"))
    who = rng.choice(pick(C.AR_OFF_ADDR, C.EN_OFF_ADDR)) + " " + C.person(rng, lang)
    B.append(block("field", [line(who + (" المحترم" if ar else "")), line(C.inv_body(rng, lang))]))
    B.append(block("title", [line(rng.choice(pick(C.AR_OFF_SUBJ, C.EN_OFF_SUBJ)) + " " + rng.choice(pick(C.AR_OFF_SUBJECTS, C.EN_OFF_SUBJECTS)))]))
    B.append(block("paragraph", [line(rng.choice(C.AR_LETTER_OPEN) if ar else rng.choice(C.EN_LETTER_OPEN))]))
    for _ in range(rng.randint(1, 3)):
        B.append(block("paragraph", [line(C.off_line(rng, lang, rng.randint(35, 85)), "mixed") for _ in range(rng.randint(2, 5))]))
    if rng.random() < 0.3:
        B.append(block("list", [line(f"{(str(i).translate(C.TO_INDIC) if indic else i)}. " + C.off_line(rng, lang, 40), "mixed")
                                 for i in range(1, rng.randint(3, 6))]))
    B.append(block("paragraph", [line(rng.choice(pick(C.AR_OFF_CLOSE, C.EN_OFF_CLOSE)))], "center" if ar else "start"))
    B.append(block("signature", [line(C.person(rng, lang)), line(rng.choice(pick(C.AR_OFF_SIGN, C.EN_OFF_SIGN))), line(C.inv_body(rng, lang))],
                   "end" if ar else "start"))
    if rng.random() < 0.7:
        cc = pick(C.AR_OFF_CC, C.EN_OFF_CC)
        B.append(block("footer", [line(rng.choice(cc[:3]))] + [line("- " + rng.choice(pick(C.AR_INV_UNITS, C.EN_INV_UNITS))) for _ in range(rng.randint(1, 3))] +
                       [line(rng.choice(cc[3:]))]))
    return {"doc_type": DOC_TYPE, "lang": lang, "dir": "rtl" if ar else "ltr", "indic": indic, "blocks": B}
