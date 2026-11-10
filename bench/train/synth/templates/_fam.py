"""Shared helpers for the arm C document families (PHASE 3; ARM_C.md). Not a template itself."""
from .. import content as C
from .. import arm_c as A
from . import line, block


def ctx(rng, lang):
    ar = lang == "ar"
    return ar, ar and rng.random() < 0.35


def kind_of(text, ar):
    return "mixed" if ar and any(c.isascii() and c.isalpha() for c in text) else "text"


def org(rng, lang, cat):
    return A.term(rng, lang, cat, C.AR_ORGS_2 if lang == "ar" else C.EN_ORGS)


def header(rng, lang, title, cat="university"):
    return [block("header", [line(org(rng, lang, cat)), line(C.ref_no(rng, lang, rng.random() < 0.3 and lang == "ar"), "ref")],
                  rng.choice(["start", "center"])),
            block("title", [line(title)], "center")]


def fields(rng, lang, pairs, align=None):
    return block("field", [line(f"{k}: {v}", "field") for k, v in pairs], align or rng.choice(["start", "end"]))


def table(rng, hdr, rows, cols):
    return {"type": "table", "bordered": rng.random() < 0.6, "cols": cols, "header": [line(h) for h in hdr], "rows": rows}


def cell(text, kind):
    return line(text, kind)


def footer(rng, lang):
    ar = lang == "ar"
    b = [line(("المجموع: " if ar else "Total: ") + C.amount(rng, lang, ar and rng.random() < 0.35), "field")] if rng.random() < 0.4 else []
    b.append(line((("التوقيع: " if ar else "Signature: ") + A.person(rng, lang))))
    return block("signature", b, "end")


def doc(dt, lang, blocks):
    return {"doc_type": dt, "lang": lang, "dir": "rtl" if lang == "ar" else "ltr", "blocks": blocks}
