"""Official letter (كتاب رسمي): letterhead block, العدد/التاريخ/م, addressee, long paragraphs,
closing, signature block, copies list. Stamps/signatures are added by the renderer."""
from .. import content as C
from . import line, block

DOC_TYPE, PHASE, LANGS = "letter", 1, ("ar", "en")


def build(rng, lang):
    ar = lang == "ar"
    indic = ar and rng.random() < 0.5
    B = []
    if ar:
        B.append(block("header", [line(rng.choice(C.AR_ORGS_1)), line(rng.choice(C.AR_ORGS_2)), line(rng.choice(C.AR_ORGS_3))],
                       rng.choice(["start", "center"])))
        B.append(block("field", [line("العدد: " + C.ref_no(rng, lang, indic), "field"),
                                 line("التاريخ: " + C.date(rng, lang, indic), "field")], "end" if rng.random() < 0.7 else "start"))
        if rng.random() < 0.5:
            B.append(block("title", [line("بسم الله الرحمن الرحيم")], "center"))
        B.append(block("field", [line("إلى/ " + rng.choice(C.AR_ORGS_3 + C.AR_ORGS_2) + " " + rng.choice(["المحترم", "المحترمين"]))]))
        B.append(block("title", [line("م/ " + C.words(rng, lang, 2, 5))], "center"))
        B.append(block("paragraph", [line(rng.choice(C.AR_LETTER_OPEN) + " ...")], "center"))
    else:
        B.append(block("header", [line(rng.choice(C.EN_ORGS)), line(rng.choice(C.EN_ORGS))], rng.choice(["start", "center"])))
        B.append(block("field", [line("Ref: " + C.ref_no(rng, lang), "field"), line("Date: " + C.date(rng, lang), "field")], "start"))
        B.append(block("field", [line("To: " + C.person(rng, lang)), line(rng.choice(C.EN_TITLES) + ", " + rng.choice(C.EN_ORGS))]))
        B.append(block("title", [line("Subject: " + C.words(rng, lang, 2, 6))], "start"))
        B.append(block("paragraph", [line(rng.choice(C.EN_LETTER_OPEN) + (" " + rng.choice(C.EN_FAMILY) if rng.random() < 0.5 else ""))]))
    for _ in range(rng.randint(1, 3)):
        B.append(block("paragraph", [line(C.paragraph_line(rng, lang, rng.randint(40, 90)), "mixed")
                                      for _ in range(rng.randint(2, 6))], "start"))
    if rng.random() < 0.3:  # a short list inside the letter
        B.append(block("list", [line(f"{i}. " + (C.person(rng, lang) if rng.random() < 0.5 else C.words(rng, lang, 2, 5)), "mixed")
                                 for i in range(1, rng.randint(3, 6))]))
    B.append(block("paragraph", [line(rng.choice(C.AR_LETTER_CLOSE if ar else C.EN_LETTER_CLOSE))], "center" if ar else "start"))
    B.append(block("signature", [line(C.person(rng, lang)), line(rng.choice(C.AR_TITLES if ar else C.EN_TITLES))], "end" if ar else "start"))
    if rng.random() < 0.6:
        B.append(block("footer", [line("نسخة منه إلى:" if ar else "Copy to:")] +
                       [line(("- " + rng.choice(C.AR_ORGS_3 if ar else C.EN_ORGS))) for _ in range(rng.randint(1, 3))]))
    return {"doc_type": DOC_TYPE, "lang": lang, "dir": "rtl" if ar else "ltr", "indic": indic, "blocks": B}
