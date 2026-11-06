"""Build line-crop datasets for recogniser training and the held-out gate.

Splits differ by SEED range and by FONT (fonts.py): train fonts / calib fonts / gate fonts are
disjoint, and seeds never overlap (train 1e6*0+i, calib 1e6*1+i, gate 1e6*2+i).

usage: python bench/train/make_rec_data.py OUT_DIR SPLIT N [--phase 1] [--workers 3]
writes OUT_DIR/SPLIT/{img/<id>.png, labels.jsonl}. Crops are stored resized to height 48.
Labels are NORMALISED text (normalise() below): tatweel and tashkeel are rendered on the image
but never part of the label; hamza forms, ة/ه and ى/ي are kept exactly.
"""
import argparse, json, math, os, pathlib, random, re, sys
import numpy as np
from PIL import Image

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
from synth.templates import TEMPLATES  # noqa: E402
from synth.render import render_line, font as get_font, has_arabic  # noqa: E402
import fonts as F  # noqa: E402
from synth.content import AR_STAMP_WORDS as C_STAMP_AR, EN_STAMP_WORDS as C_STAMP_EN  # noqa: E402

SEED_BASE = {"train": 0, "calib": 1_000_000, "gate": 2_000_000, "gate_vocab": 3_000_000,
             "dev": 4_000_000, "dev_vocab": 5_000_000,  # dev: calib fonts, fresh seeds (rules v2; replaced by devf)
             # rules v3 (2026-11-06)
             "devf": 6_000_000, "devf_vocab": 6_500_000, "calibB": 7_000_000,
             "gateB": 8_000_000, "gateB_num": 8_300_000, "gateB_vocab": 8_600_000,
             # phase-2 rows of the local rounds
             "calib2": 9_000_000, "gate2": 9_300_000, "val_vocab": 9_600_000}
FONT_POOL = {"gate_vocab": "gate", "dev": "calib", "dev_vocab": "calib", "devf": "devf", "devf_vocab": "devf",
             "calibB": ("calib", "calibB"), "gateB": "gate", "gateB_num": "gate", "gateB_vocab": "gate",
             "gate2": "gate", "calib2": "calib", "val_vocab": "train"}
VOCAB_SPLITS = ("gate_vocab", "dev_vocab", "devf_vocab", "gateB_vocab")
_b = sorted(SEED_BASE.values())  # rng seeds are base*7 + i*7919: bases must not collide modulo 7919
assert len({(b * 7) % 7919 for b in _b}) == len(_b), "seed bases collide"
# Phase 1 and scan-only for good: old gates stay comparable, and rules v3 sets reproduce their manifests.
# gate2/calib2: new kinds and phone photos, gate/calib fonts, scored apart by rec_gate.py (not a v3 set).
# val_vocab: checkpoint choice during training (train fonts; its word list is in no template or gate).
FROZEN = ("calib", "gate", "gate_vocab", "dev", "dev_vocab", "devf", "devf_vocab", "calibB", "gateB", "gateB_num", "gateB_vocab")
# OFL fonts in fonts.json that look hand-written, all in the train split: filled form values only.
# No gate font looks like this, so hand-like values have no held-out row yet.
HANDLIKE = {"PlaypenSansArabic", "ArefRuqaa", "Katibeh", "Marhey"}
MARKS = "□☑☒"
TASHKEEL = "ًٌٍَُِّْ"
H, MAX_RATIO = 48, 20


def normalise(s):
    s = "".join(c for c in s if c != "ـ" and c not in TASHKEEL and c != "ٰ")
    return " ".join(s.split())


DOTS = set("حجخرزثتدذبنيفقسشصضطظعغ")
TAGS = {  # --boost tags besides kinds (hard-example mining by glyph content)
    "indic": lambda t: any("٠" <= c <= "٩" for c in t),
    "dots": lambda t: sum(c in DOTS for c in t) >= 4,                         # ح/ج/خ ر/ز ث/ت د/ذ …
    "zeros": lambda t: re.search(r"[0٠][.,٫٬]?[0٠](?![0-9٠-٩])", t) is not None,  # trailing zeros
    "bidi": lambda t: has_arabic(t) and re.search(r"[A-Za-z0-9٠-٩]", t) is not None,  # mixed-direction lines
}


def decorate(text, rng):
    """Image-side variants that keep the same label: tatweel, sparse tashkeel."""
    if not has_arabic(text):
        return text
    w = text.split(" ")
    for i, t in enumerate(w):
        if len(t) > 3 and has_arabic(t) and rng.random() < 0.08:  # tatweel between joining letters
            j = rng.randint(1, len(t) - 2)
            if t[j - 1] not in "اأإآدذرزوؤةى" and has_arabic(t[j - 1]) and has_arabic(t[j]):
                w[i] = t[:j] + "ـ" * rng.randint(1, 3) + t[j:]
        elif len(t) > 2 and has_arabic(t) and rng.random() < 0.04:
            j = rng.randint(0, len(t) - 1)
            if has_arabic(t[j]):
                w[i] = t[: j + 1] + rng.choice(TASHKEEL) + t[j + 1:]
    return " ".join(w)


def items(doc):
    out = []
    for b in doc["blocks"]:
        if b["type"] == "table":
            for c in b["header"]:
                out.append((c["text"], "text", "table_header"))
            for r in b["rows"]:
                for c in r:
                    out.append((c["text"], c["kind"], "table_cell"))
        else:
            for ln in b["lines"]:
                out.append((ln["text"], ln["kind"], b["type"]))
    return [x for x in out if x[0].strip()]


def fit(text, fpath, rng):
    """Trim long lines at a word boundary so width/height <= MAX_RATIO."""
    f = get_font(fpath, 40)
    d = "rtl" if has_arabic(text) else "ltr"
    while True:
        bb = f.getbbox(text, direction=d)
        if (bb[2] - bb[0]) / max(1, (bb[3] - bb[1]) * 1.6) <= MAX_RATIO - 2 or " " not in text:
            return text
        text = text.rsplit(" ", 1)[0]


def deco_map(doc):
    return {ln["text"]: ln["deco"] for b in doc["blocks"] if b["type"] != "table" for ln in b["lines"] if "deco" in ln}


def deco_ok(text, deco):
    """The field is drawn in pieces, so check that their left-to-right order is the visual(text) the
    gate compares with. Otherwise the line is rendered plain (the label must match the ink)."""
    from synth.order import visual
    rtl = has_arabic(text)
    if deco["style"] == "checkbox":
        toks = [f"{visual(w)} {m}" if rtl else f"{m} {w}" for m, w in (deco["options"][::-1] if rtl else deco["options"])]
        return " ".join(toks) == visual(text)
    label, value = deco.get("label"), deco.get("value")
    parts = [visual(p) for p in ((value, label) if rtl else (label, value)) if p]
    return " ".join(parts) == visual(text)


def heldout_doc(rng, lang, val=False):
    """Lines of held-out real words and of random-letter pseudo-words: GATE-ONLY, or with val=True
    the model-selection list, which shares no word with the gate's."""
    from synth import content as C
    words = (C.HELDOUT_VAL_AR if lang == "ar" else C.HELDOUT_VAL_EN) if val else (C.HELDOUT_AR if lang == "ar" else C.HELDOUT_EN)
    its = []
    for _ in range(4):
        k = rng.randint(1, 6)
        its.append((" ".join(rng.choice(words) for _ in range(k)), "unseen_word", "paragraph"))
        its.append((" ".join(C.pseudo_word(rng, lang) for _ in range(rng.randint(1, 4))), "pseudo_word", "paragraph"))
    return its


AR_LET = "ابتثجحخدذرزسشصضطظعغفقكلمنهويأإآءئؤةى"
EN_LET = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ"
IND, WES = "٠١٢٣٤٥٦٧٨٩", "0123456789"


def random_number(rng, indic):
    """Digit groups with random separators and zero-heavy tails (train only)."""
    d = IND if indic else WES
    g = lambda k: "".join(rng.choice(d) if rng.random() > 0.3 else d[0] for _ in range(k))
    s = rng.choice(d[1:]) + g(rng.randint(0, 2))
    sep = rng.choice([",", ".", "٬", "٫", " ", ""] if indic else [",", ".", " ", "", "'"])
    for _ in range(rng.randint(0, 3)):
        s += sep + g(3)
    if rng.random() < 0.6:
        dec = rng.choice(["٫", ".", ","] if indic else [".", ","])
        s += dec + g(rng.choice([1, 2, 2, 3]))
    return rng.choice(["", "", "-", "(", "+"]) + s + rng.choice(["", "", "-", ")", "%"])


CONFUSE_AR = ["بتثنيئ", "جحخ", "دذ", "رز", "سش", "صض", "طظ", "عغ", "فق", "هة", "ىي", "اأإآ", "وؤ"]
CONFUSE_EN = ["ce", "il", "mn", "ao", "uv", "bh", "pq", "gq", "IJ", "OQ", "EF", "PR"]


def mutated_word(rng, lang):
    """A training word with one or two letters swapped for a look-alike (ب/ت/ث, ج/ح/خ, c/e): the
    word looks familiar, but only the glyphs say what it is, so a word prior gets it wrong."""
    from synth import content as C
    w = list(rng.choice(C.words(rng, lang, 1, 1).split()))
    groups = CONFUSE_AR if lang == "ar" else CONFUSE_EN
    hits = [i for i, c in enumerate(w) if any(c in g for g in groups)]
    for i in rng.sample(hits, min(len(hits), rng.randint(1, 2))):
        g = next(g for g in groups if w[i] in g)
        w[i] = rng.choice([c for c in g if c != w[i]])
    return "".join(w)


def random_doc(rng, lang):
    """TRAIN-ONLY lines of random letters, look-alike words and numbers (not the gate's pseudo_word
    generator: other alphabet, lengths and mixing), so reading cannot lean on a memorised vocabulary."""
    its = []
    for _ in range(4):
        toks = []
        for _ in range(rng.randint(1, 7)):
            r = rng.random()
            if r < 0.35:
                let = AR_LET if lang == "ar" else EN_LET
                toks.append("".join(rng.choice(let) for _ in range(rng.randint(1, 11))))
            elif r < 0.6:
                toks.append(mutated_word(rng, lang))
            elif r < 0.87:
                toks.append(random_number(rng, lang == "ar" and rng.random() < 0.6))
            else:
                let = EN_LET if lang == "ar" else AR_LET
                toks.append("".join(rng.choice(let) for _ in range(rng.randint(2, 8))))
            if rng.random() < 0.15:
                toks[-1] += rng.choice(":/.-،؛)")
        its.append((" ".join(toks), "random", "paragraph"))
    return its


def check_heldout_disjoint():
    from synth import content as C
    train_text = " ".join(" ".join(v) for k, v in vars(C).items() if k.isupper() and isinstance(v, list) and not k.startswith("HELDOUT"))
    train_words = set(train_text.split())
    val = C.HELDOUT_VAL_AR + C.HELDOUT_VAL_EN
    clash = [w for w in C.HELDOUT_AR + C.HELDOUT_EN + val if w in train_words]
    assert not clash, f"held-out words also in training lists: {clash}"
    clash = set(val) & set(C.HELDOUT_AR + C.HELDOUT_EN)
    assert not clash, f"model-selection words also in the gate's held-out lists: {clash}"


def job(args):
    split, start, n, phase, out, boost, rand, kinds, phone, occl = args
    pool = F.load(FONT_POOL.get(split, split))
    if split in ("gate2", "calib2"):
        phase = 2
    tmpl = sorted(k for k, m in TEMPLATES.items() if m.PHASE <= phase)
    # phase 1 data without the new options takes the old code path: same random numbers, same crops
    extended = split in ("gate2", "calib2") or (split == "train" and (phase >= 2 or phone > 0 or occl > 0))
    rows, i = [], start
    while len(rows) < n:
        rng = random.Random(SEED_BASE[split] * 7 + i * 7919 + 17)
        dt = tmpl[i % len(tmpl)]; lang = ("ar", "en")[(i // len(tmpl)) % 2]; i += 1
        decos, stamp_p = {}, occl
        if split == "val_vocab":
            dt, its = "val_heldout", heldout_doc(rng, lang, val=True)
        elif split in VOCAB_SPLITS:
            dt, its = "vocab_heldout", heldout_doc(rng, lang)
        elif split == "train" and rng.random() < rand:
            dt, its = "random", random_doc(rng, lang)
        else:
            doc = TEMPLATES[dt].build(rng, lang)
            its = items(doc)
            decos = deco_map(doc)
            stamp_p = max(occl, getattr(TEMPLATES[dt], "RENDER", {}).get("stamp", 0.0))
        if kinds:
            its = [x for x in its if x[1] in kinds]
            if not its:
                continue
        # numbers, dates and fields are what must never be silently wrong: oversample them
        wts = [3 if k in ("amount", "date", "field") else 2 if k in ("serial", "ref") else 1 for _, k, _ in its]
        wts = [w * boost.get(k, 1) * math.prod(boost.get(tag, 1) for tag, f in TAGS.items() if f(t))
               for w, (t, k, _) in zip(wts, its)]
        for text, kind, btype in rng.choices(its, wts, k=min(len(its), rng.randint(2, 5))):
            deco = decos.get(text)
            if deco and not deco_ok(text, deco):
                deco = None
            fonts = F.covering(pool, "".join(c for c in text if c not in MARKS) if deco else text, lang, rng)
            if not fonts:
                continue
            fo = rng.choice(fonts)
            if deco:  # the field keeps its text whole; no tatweel, since the pieces are measured
                shown = text
            else:
                text = fit(text, fo["path"], rng)
                shown = decorate(text, rng)
                if not F.covering([fo], shown, lang):
                    shown = text
            hard = rng.choice([0.3, 0.6, 1.0, 1.0])
            if extended:
                # a phase-1 document in gate2/calib2 is always a phone photo: its scan is in the frozen gate
                is_phone = (split != "train" and TEMPLATES[dt].PHASE == 1) or rng.random() < phone
                vfont = None
                if deco and deco.get("value"):
                    need = {ord(c) for c in deco["value"] if not c.isspace()}
                    alts = [f for f in pool if need <= f["cmap"]]
                    hand = [f for f in alts if f["family"] in HANDLIKE]
                    r = rng.random()
                    if hand and r < 0.4:
                        vfont = rng.choice(hand)["path"]
                    elif alts and r < 0.6:
                        vfont = rng.choice(alts)["path"]
                words = (C_STAMP_AR if lang == "ar" else C_STAMP_EN)
                arr, meta = render_line(shown, fo["path"], rng, lang, hard=hard, profile="phone" if is_phone else None, deco=deco, vfont=vfont,
                                        stamp={"p": stamp_p, "words": words, "sig": 0.35} if stamp_p > 0 else None)
                meta["profile"] = "phone" if is_phone else "scan"
                if deco:
                    meta["deco"] = deco["style"]
            else:
                arr, meta = render_line(shown, fo["path"], rng, lang, hard=hard)
            h, w = arr.shape[:2]
            nw = max(8, min(int(round(w * H / h)), H * MAX_RATIO))
            img = Image.fromarray(arr).resize((nw, H), Image.BILINEAR)
            sid = f"{split}-{len(rows) + start:07d}"
            img.save(f"{out}/img/{sid}.png", optimize=False, compress_level=3)
            label = normalise(text)
            rows.append({"id": sid, "w": nw, "text": label, "kind": kind, "block": btype, "doc_type": dt, "lang": lang,
                         "phase": TEMPLATES[dt].PHASE if dt in TEMPLATES else 1, "font": fo["file"], "style": fo["style"],
                         "indic": any("٠" <= c <= "٩" for c in label),
                         "arabic": has_arabic(label), **meta})
            if len(rows) >= n:
                break
    return rows


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out"); ap.add_argument("split", choices=list(SEED_BASE)); ap.add_argument("n", type=int)
    ap.add_argument("--phase", type=int, default=1); ap.add_argument("--workers", type=int, default=3)
    ap.add_argument("--start", type=int, default=0, help="first sample index (fresh seeds for an added batch)")
    ap.add_argument("--kinds", default="", help="keep only these kinds, e.g. amount,date,serial (numeric sets)")
    ap.add_argument("--random", type=float, default=0.0, help="train: share of documents made of random letters/numbers")
    ap.add_argument("--boost", default="", help="hard-example mining by slice, e.g. field=4,mixed=3,indic=2 (a kind, or a TAGS name)")
    ap.add_argument("--phone", type=float, default=None, help="share of phone-photo crops (train default 0; gate2/calib2 default 0.35 on phase-2 documents)")
    ap.add_argument("--occlude", type=float, default=0.0, help="train: share of crops with a lettered stamp or long signature over the text, on top of what scans already have")
    a = ap.parse_args()
    boost = {k: float(v) for k, v in (x.split("=") for x in a.boost.split(",") if x)}
    if a.split != "train" and (a.start or a.random or a.occlude):
        raise SystemExit("--start/--random/--occlude are for train data only")
    if a.split in FROZEN and (a.phase != 1 or a.phone is not None):
        raise SystemExit(f"{a.split} is frozen: phase 1, no phone profile. New kinds go to gate2/calib2")
    phone = a.phone if a.phone is not None else (0.35 if a.split in ("gate2", "calib2") else 0.0)
    check_heldout_disjoint()
    out = pathlib.Path(a.out) / a.split
    (out / "img").mkdir(parents=True, exist_ok=True)
    chunk = 500
    jobs = [(a.split, s, min(chunk, a.start + a.n - s), a.phase, str(out), boost, a.random, set(filter(None, a.kinds.split(","))), phone, a.occlude)
            for s in range(a.start, a.start + a.n, chunk)]
    from multiprocessing import Pool
    with Pool(a.workers) as p, open(out / "labels.jsonl", "a" if a.start else "w") as fo:
        for rows in p.imap(job, jobs):
            for r in rows:
                fo.write(json.dumps(r, ensure_ascii=False) + "\n")
            print(f"{a.split}: {rows[-1]['id']}", flush=True)


if __name__ == "__main__":
    main()
