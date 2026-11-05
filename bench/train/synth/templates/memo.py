"""Internal memo (مذكرة): title, From/To/Subject/Date fields, body lines, optional small table."""
from .. import content as C
from . import line, block

DOC_TYPE, PHASE, LANGS = "memo", 1, ("ar", "en")


def build(rng, lang):
    ar = lang == "ar"
    indic = ar and rng.random() < 0.4
    org = C.AR_ORGS_3 if ar else C.EN_ORGS
    B = [block("title", [line(rng.choice(["مذكرة داخلية", "مذكرة"]) if ar else rng.choice(["MEMORANDUM", "INTERNAL MEMO"]))], "center")]
    if ar:
        f = [line("من: " + rng.choice(org)), line("إلى: " + rng.choice(org)),
             line("الموضوع: " + C.words(rng, lang, 2, 5)), line("التاريخ: " + C.date(rng, lang, indic), "field")]
    else:
        f = [line("From: " + C.person(rng, lang)), line("To: " + rng.choice(org)), line("CC: " + C.person(rng, lang)),
             line("Date: " + C.date(rng, lang), "field"), line("Subject: " + C.words(rng, lang, 2, 6))]
    B.append(block("field", f))
    B.append(block("paragraph", [line(C.paragraph_line(rng, lang, rng.randint(30, 80)), "mixed") for _ in range(rng.randint(2, 7))]))
    if rng.random() < 0.4:
        hdr = ["ت", "الاسم", "المبلغ"] if ar else ["No.", "Name", "Amount"]
        rows = [[line(str(i + 1).translate(C.TO_INDIC if indic else {}), "serial"), line(C.person(rng, lang)),
                 line(C.amount(rng, lang, indic), "amount")] for i in range(rng.randint(2, 6))]
        B.append({"type": "table", "bordered": rng.random() < 0.5, "cols": ["serial", "text", "amount"],
                  "header": [line(h) for h in hdr], "rows": rows})
    B.append(block("signature", [line(C.person(rng, lang)), line(rng.choice(C.AR_TITLES if ar else C.EN_TITLES))], "end" if ar else "start"))
    return {"doc_type": DOC_TYPE, "lang": lang, "dir": "rtl" if ar else "ltr", "indic": indic, "blocks": B}
