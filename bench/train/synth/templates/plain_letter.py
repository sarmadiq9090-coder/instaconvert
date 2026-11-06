"""Plain letter between a person and an invented company or body: sender block, date, addressee,
greeting, request sentences, closing and name. Less formula than an official letter."""
from .. import content as C
from . import line, block

DOC_TYPE, PHASE, LANGS = "plain_letter", 2, ("ar", "en")


def build(rng, lang):
    ar = lang == "ar"
    indic = ar and rng.random() < 0.3
    pick = lambda a, e: a if ar else e
    sender = C.person(rng, lang) if rng.random() < 0.5 else C.inv_company(rng, lang)
    B = [block("header", [line(sender), line(rng.choice(pick(C.AR_INV_PLACES, C.EN_INV_PLACES)) + (" - هاتف " if ar else " - Tel ") + C.digits(rng, 9, indic), "field")], "start"),
         block("field", [line(rng.choice(pick(C.AR_OFF_DATE, C.EN_OFF_DATE)) + ": " + C.date(rng, lang, indic), "field")], "end" if ar else "start"),
         block("field", [line(rng.choice(pick(C.AR_OFF_ADDR, C.EN_OFF_ADDR)) + " " + C.person(rng, lang)), line(C.inv_company(rng, lang))]),
         block("paragraph", [line(rng.choice(C.AR_LETTER_OPEN) if ar else rng.choice(C.EN_LETTER_OPEN))])]
    if rng.random() < 0.6:
        B.append(block("title", [line(rng.choice(pick(C.AR_OFF_SUBJ, C.EN_OFF_SUBJ)) + " " + rng.choice(pick(C.AR_OFF_SUBJECTS, C.EN_OFF_SUBJECTS)))]))
    ask = pick(C.AR_LETTER_ASK, C.EN_LETTER_ASK)
    for _ in range(rng.randint(1, 3)):
        B.append(block("paragraph", [line(C.off_line(rng, lang, rng.randint(30, 80), ask), "mixed") for _ in range(rng.randint(2, 4))]))
    B.append(block("paragraph", [line(rng.choice((C.AR_LETTER_CLOSE + C.AR_OFF_CLOSE) if ar else (C.EN_LETTER_CLOSE + C.EN_OFF_CLOSE)))], "start"))
    B.append(block("signature", [line(C.person(rng, lang))], "end" if ar else "start"))
    return {"doc_type": DOC_TYPE, "lang": lang, "dir": "rtl" if ar else "ltr", "indic": indic, "blocks": B}
