"""Form (استمارة): invented body, title, labels with dotted / dashed / ruled / boxed / comb fields,
filled and empty values, checkboxes, office-use notes. Numeric values are also cut as value-only
crops (kinds serial, date, amount), so forms count in the gate's numeric rows."""
from .. import content as C
from . import line, block, field, checkboxes

DOC_TYPE, PHASE, LANGS = "form", 2, ("ar", "en")
RENDER = {"stamp": 0.12}
STYLES = ["dotted", "dotted", "dashed", "rule", "box"]


def build(rng, lang):
    ar = lang == "ar"
    indic = ar and rng.random() < 0.45
    pick = lambda a, e: a if ar else e
    style = rng.choice(STYLES)
    B = [block("header", [line(C.inv_body(rng, lang)), line(rng.choice(pick(C.AR_INV_UNITS, C.EN_INV_UNITS)))], "center"),
         block("title", [line(rng.choice(pick(C.AR_FORM_TITLES, C.EN_FORM_TITLES)))], "center")]
    if rng.random() < 0.6:
        ref = rng.choice(pick(C.AR_OFF_REF, C.EN_OFF_REF)) + ": " + C.ref_no(rng, lang, indic)
        B.append(block("field", [line(ref, "field")], "end"))

    def val(lst):  # a label's value: 15% left empty
        return None if rng.random() < 0.15 else lst()

    def num():
        return C.digits(rng, rng.randint(4, 12), indic and rng.random() < 0.85)

    def dt():
        return C.date(rng, lang, indic and rng.random() < 0.85)

    def money():
        return C.amount(rng, lang, indic and rng.random() < 0.85)

    def fld(label, v, kind="field"):
        s = rng.choice(STYLES) if rng.random() < 0.3 else style
        return field(label, v, s, kind)

    L = []
    for lbl in rng.sample(pick(C.AR_FORM_PERSON, C.EN_FORM_PERSON), rng.randint(1, 3)):
        L.append(fld(lbl, val(lambda: C.person(rng, lang))))
    for lbl in rng.sample(pick(C.AR_FORM_TEXT, C.EN_FORM_TEXT), rng.randint(1, 3)):
        L.append(fld(lbl, val(lambda: rng.choice(pick(C.AR_FORM_VALUES, C.EN_FORM_VALUES)))))
    for lbl in rng.sample(pick(C.AR_FORM_NUM, C.EN_FORM_NUM), rng.randint(1, 3)):
        v = val(num)
        L.append(field(lbl, v, "comb") if v and rng.random() < 0.35 else fld(lbl, v))
    for lbl in rng.sample(pick(C.AR_FORM_DATE, C.EN_FORM_DATE), rng.randint(1, 2)):
        L.append(fld(lbl, val(dt)))
    for lbl in rng.sample(pick(C.AR_FORM_MONEY, C.EN_FORM_MONEY), rng.randint(0, 2)):
        L.append(fld(lbl, val(money)))
    if rng.random() < 0.5:  # mixed Arabic and English: a Latin value under an Arabic label, or the reverse
        lbl = rng.choice(pick(C.AR_FORM_LATIN, C.EN_FORM_LATIN))
        v = rng.choice([f"{rng.choice('ABCDEFGH')}{C.digits(rng, 7)}", f"{rng.choice(C.EN_PEOPLE)} {rng.choice(C.EN_FAMILY)}",
                        f"{rng.choice(C.EN_INV_PLACES).split()[0].lower()}{C.digits(rng, 2)}@mail.example"])
        L.append(field(lbl, v if ar or "Arabic" not in lbl else rng.choice(C.AR_PEOPLE), rng.choice(STYLES)))
    B.append(block("field", L))
    # value-only crops: what a detector returns when label and field are separate boxes
    V = [field(None, num(), "comb", "serial") for _ in range(rng.randint(1, 2))]
    V += [fld(None, dt(), "date") for _ in range(rng.randint(0, 2))]
    V += [fld(None, money(), "amount") for _ in range(rng.randint(0, 2))]
    B.append(block("field", V))
    opts = pick(C.AR_FORM_OPTIONS, C.EN_FORM_OPTIONS)
    B.append(block("field", [checkboxes(rng.sample(opts, rng.randint(2, 4)), rng.randint(-1, 2)) for _ in range(rng.randint(1, 3))]))
    B.append(block("footer", [line(n) for n in rng.sample(pick(C.AR_FORM_NOTES, C.EN_FORM_NOTES), rng.randint(1, 3))]))
    return {"doc_type": DOC_TYPE, "lang": lang, "dir": "rtl" if ar else "ltr", "indic": indic, "blocks": B}
