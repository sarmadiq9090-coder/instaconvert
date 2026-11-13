"""Shared text helpers: bidi levels, visual order, line layout with exact word boxes.

Labels are always stored in LOGICAL order (NFC), with `text_visual` (UBA display order,
base direction from the line) next to it, so a trainer can pick either convention.

Layout: a line is split into runs of equal bidi level, cut at spaces; runs are reordered with
UBA rule L2 and each run is shaped by raqm (Pillow) in its own direction. Because shaping never
joins across a level boundary (Arabic letters are all one level here), the result equals a full
UBA render, and we know the box of every word. Every laid-out line is cross-checked against
python-bidi's Rust `get_display`; a mismatch drops the line instead of risking a wrong label.
"""
import re, unicodedata
from functools import lru_cache
from bidi import get_display
from bidi import algorithm as _A
from PIL import ImageFont
from fontTools.ttLib import TTFont

ARABIC = re.compile(r"[؀-ۿݐ-ݿࢠ-ࣿ]")
LATIN = re.compile(r"[A-Za-z]")
AR_DIGITS = str.maketrans("0123456789", "٠١٢٣٤٥٦٧٨٩")
AR_PUNCT = str.maketrans({",": "،", ";": "؛", "?": "؟"})
MIRROR = str.maketrans("()[]{}<>«»", ")(][}{><»«")


def lang_of(s):
    a, l = len(ARABIC.findall(s)), len(LATIN.findall(s))
    if a and l:
        return "mixed"
    return "ar" if a else "en"


def nfc(s):
    return unicodedata.normalize("NFC", s)


def levels(text, base="R"):
    st = _A.get_empty_storage()
    st["base_level"] = _A.PARAGRAPH_LEVELS[base]; st["base_dir"] = base
    _A.get_embedding_levels(text, st, False, False)
    _A.explicit_embed_and_overrides(st, False)
    _A.resolve_weak_types(st, False)
    _A.resolve_neutral_types(st, False)
    _A.resolve_implicit_levels(st, False)
    return [c["level"] for c in st["chars"]]


def base_dir(text):
    m = re.search(r"[A-Za-z؀-ۿ]", text)
    return "R" if m and ARABIC.match(m.group(0)) else "L"


def visual(text, base=None):
    """Display order as the pixels show it (UBA L2 + L4 mirroring), e.g. for CTC training."""
    return _A.get_display(text, base_dir=base or base_dir(text))


def runs(text, base):
    """[(start, end, level)] runs of equal level, spaces as their own runs."""
    lv = levels(text, base)
    if len(lv) != len(text):          # bidi controls / BN chars were removed by X9: do not guess
        return None
    out, i = [], 0
    while i < len(text):
        j = i + 1
        if text[i] == " ":
            while j < len(text) and text[j] == " ":
                j += 1
        else:
            while j < len(text) and text[j] != " " and lv[j] == lv[i]:
                j += 1
        out.append((i, j, lv[i] if text[i] != " " else lv[i]))
        i = j
    # L1: trailing whitespace takes the paragraph level
    base_lv = 1 if base == "R" else 0
    while out and text[out[-1][0]] == " ":
        s, e, _ = out.pop(); out.append((s, e, base_lv)); break
    return out


def reorder(rs):
    """UBA L2 on a list of runs (start, end, level) -> visual order."""
    if not rs:
        return rs
    seq = list(rs)
    hi, lo = max(r[2] for r in seq), min(r[2] for r in seq)
    lo_odd = lo if lo % 2 else lo + 1
    for lvl in range(hi, lo_odd - 1, -1):
        i = 0
        while i < len(seq):
            if seq[i][2] >= lvl:
                j = i
                while j < len(seq) and seq[j][2] >= lvl:
                    j += 1
                seq[i:j] = seq[i:j][::-1]; i = j
            else:
                i += 1
    return seq


@lru_cache(maxsize=256)
def cmap(path):
    return set((TTFont(path, fontNumber=0, lazy=True).getBestCmap() or {}).keys())


def covers(path, text):
    cm = cmap(path)
    return all(ord(c) in cm or c in " ‌‍" or unicodedata.category(c) == "Mn" and ord(c) in cm for c in text)


@lru_cache(maxsize=512)
def font(path, size, bold=False):
    f = ImageFont.truetype(path, size, layout_engine=ImageFont.Layout.RAQM)
    try:
        axes = f.get_variation_axes()
        vals = []
        for ax in axes:
            name = ax.get("name", b"")
            name = name.decode() if isinstance(name, bytes) else str(name)
            if name.lower().startswith("weight"):
                vals.append(700 if bold else 400)
            else:
                vals.append(ax.get("default", ax["minimum"]))
        if axes:
            f.set_variation_by_axes(vals)
    except Exception:
        pass
    return f


def layout_line(text, fnt, base=None):
    """Lay out one logical line. Returns (pieces, width, ascent, descent, words) where pieces are
    (x, substring, direction) in visual order and words are [{"text","x0","x1"}] in LOGICAL order.
    Returns None when the layout cannot be trusted."""
    text = nfc(text)
    base = base or base_dir(text)
    rs = runs(text, base)
    if rs is None:
        return None
    rs = reorder(rs)
    x, pieces, spans = 0.0, [], {}
    for s, e, lv in rs:
        sub = text[s:e]
        d = "rtl" if lv % 2 else "ltr"
        w = fnt.getlength(sub, direction=d, language="ar" if d == "rtl" else None)
        if sub.strip():
            pieces.append((x, sub, d)); spans[s] = (x, x + w, e)
        x += w
    # words = maximal non-space logical spans (may contain several runs)
    words, i = [], 0
    for m in re.finditer(r"\S+", text):
        xs = [v for k, v in spans.items() if m.start() <= k < m.end()]
        if not xs:
            return None
        words.append({"text": m.group(0), "x0": min(v[0] for v in xs), "x1": max(v[1] for v in xs)})
    # cross-check our visual order with the Rust UBA implementation
    raw = "".join(sub[::-1] if d == "rtl" else sub for _, sub, d in pieces)
    if raw != get_display(text, base_dir=base).replace(" ", ""):   # Rust UBA (no mirroring)
        return None
    asc, desc = fnt.getmetrics()
    return pieces, x, asc, desc, words


def to_arabic_digits(s):
    return s.translate(AR_DIGITS)
