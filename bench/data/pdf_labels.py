"""Self-labelling from real TEXT-LAYER PDFs (openly licensed): page image + exact line/word boxes.

Library use (build_batch.py):  pages = extract(pdf_path, max_pages, rng, lexicon)
CLI preview:  python -I bench/data/pdf_labels.py FILE.pdf LEXICON.txt OUT_DIR [--pages N]

Text-layer trust rules (a page is DROPPED unless all hold; a line is dropped if it fails):
  * no invisible text (render mode 3 = an OCR layer over a scan: that is someone's OCR, not truth),
    no full-page images (scans), no Unicode map errors, no U+FFFD / private-use / control chars;
  * lam-alef ligatures: pdfium gives both letters of one glyph the SAME box; such pairs are put in
    logical order (lam first). This repairs the common InDesign/Word export bug ("األ" -> "الأ");
  * BIDI CHECK per line: the line's stream text is taken as logical order, run through the
    Unicode Bidi Algorithm (UBA levels + L2 reorder), and the resulting visual order must match
    the glyphs' x positions on the page (>= 98% of adjacent pairs, marks ignored). Visual-order
    text layers, reversed Latin runs and scrambled lines fail this;
  * Arabic words must be known: >= 85% of a page's Arabic tokens (>= 60% per line) appear in the
    lexicon (Wikinews CC BY 2.5 vocabulary + FrequencyWords list, used only as a filter);
  * page-level: >= 95% of lines pass, otherwise the whole page is dropped.
"""
import argparse, ctypes, json, pathlib, re, sys, unicodedata
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import pypdfium2 as pdfium
import pypdfium2.raw as R
import textlib as T

ALEFS = set("اأإآ")
BAD = re.compile(r"[\uFFFD\u0000-\u0008\u000B\u000C\u000E-\u001F]")
PUA = re.compile(r"[\uE000-\uF8FF]")
PRES = re.compile(r"[ﭐ-﷿ﹰ-﻿]")
AR_TOKEN = re.compile(r"[ء-ي]+")
SUSPECT = re.compile(r"[\u06CC\u06BE\u06A9\u06C1\u06D2]")
ORPHAN = re.compile(r"(^|[^\u0621-\u064A\u0671-\u06D3\u064B-\u0652\u0670])[\u064B-\u0652\u0670]")
BENIGN = {"rotated", "isolated_letter", "empty", "pua"}
SWAP_SIG = re.compile(r"ا[أإآ]|^[أإآ]ل|[^ل][أإآ]ل")
TASHKEEL = re.compile(r"[ً-ْٰـ]")


def load_lexicon(path):
    lex = set()
    for line in open(path, encoding="utf-8"):
        w = line.split()[0] if line.strip() else ""
        if w:
            lex.add(TASHKEEL.sub("", w))
    return lex


def known(tok, lex):
    t = TASHKEEL.sub("", tok)
    if t in lex or len(t) <= 2:
        return True
    for pre in ("وال", "بال", "كال", "فال", "لل", "ال", "و", "ب", "ل", "ف", "ك"):
        if t.startswith(pre) and t[len(pre):] in lex:
            return True
    return False


def font_name(tp, i):
    n = R.FPDFText_GetFontInfo(tp, i, None, 0, None)
    if n <= 0:
        return ""
    buf = ctypes.create_string_buffer(n)
    R.FPDFText_GetFontInfo(tp, i, buf, n, None)
    name = buf.value.decode("utf-8", "replace")
    return re.sub(r"^[A-Z]{6}\+", "", name)


def page_is_scan(page):
    W, H = page.get_size()
    for obj in page.get_objects(max_depth=2):
        if obj.type == R.FPDF_PAGEOBJ_IMAGE:
            l, b, r, t = obj.get_bounds()
            if (r - l) * (t - b) > 0.5 * W * H:
                return True
    return False


def chars_of(page, tp):
    out = []
    for i in range(tp.count_chars()):
        u = R.FPDFText_GetUnicode(tp, i)
        gen = R.FPDFText_IsGenerated(tp, i) == 1
        ch = chr(u) if u else ""
        if ch == "\x02":                     # producers' end-of-line soft hyphen; the glyph drawn is "-"
            ch = "-"
        if gen:
            out.append({"ch": ch, "gen": True}); continue
        obj = R.FPDFText_GetTextObject(tp, i)
        mode = R.FPDFTextObj_GetTextRenderMode(obj) if obj else 0
        l, b, r, t = tp.get_charbox(i, loose=True)
        tl, tb, tr, tt = tp.get_charbox(i)
        out.append({"ch": ch, "gen": False, "box": (l, b, r, t), "tight": (tl, tb, tr, tt), "mode": mode,
                    "maperr": R.FPDFText_HasUnicodeMapError(tp, i) == 1, "font": font_name(tp, i),
                    "size": R.FPDFText_GetFontSize(tp, i), "angle": R.FPDFText_GetCharAngle(tp, i)})
    return out


def is_mark(ch):
    return bool(ch) and unicodedata.category(ch) in ("Mn", "Me")


def split_lines(chars):
    lines, cur = [], []
    for c in chars:
        if c["gen"] and c["ch"] in "\r\n":
            if cur:
                lines.append(cur); cur = []
            continue
        if c["ch"] in "\r\n":
            continue
        cur.append(c)
    if cur:
        lines.append(cur)
    # also split where the baseline jumps (multi-column streams without generated breaks)
    out = []
    for ln in lines:
        seg = [ln[0]]
        for a in ln[1:]:
            prev = next((p for p in reversed(seg) if not p["gen"] and not is_mark(p["ch"])), None)
            if prev and not a["gen"] and not is_mark(a["ch"]) and abs((a["box"][1] + a["box"][3]) - (prev["box"][1] + prev["box"][3])) / 2 > \
                    0.6 * max(1e-3, prev["box"][3] - prev["box"][1]):
                out.append(seg); seg = []
            seg.append(a)
        out.append(seg)
    return [piece for seg in out for piece in split_gaps(seg)]


def split_gaps(seg):
    """Latin-only lines: split where a space spans > 3 font sizes (form columns joined by pdfium)."""
    if any(c["ch"] and T.ARABIC.match(c["ch"]) for c in seg):
        return [seg]
    out, cur, last = [], [], None
    for c in seg:
        if not c["gen"] and c["ch"].strip():
            em = max(1.0, last["box"][3] - last["box"][1]) if last is not None else 0
            if last is not None and c["box"][0] - last["box"][2] > 3 * em:
                while cur and cur[-1]["ch"].isspace():
                    cur.pop()
                out.append(cur); cur = []
            last = c
        cur.append(c)
    out.append(cur)
    return [o for o in out if o]


def repair_lamalef(ln):
    i = 0
    while i + 1 < len(ln):
        a, b = ln[i], ln[i + 1]
        if not a["gen"] and not b["gen"] and a["ch"] in ALEFS and b["ch"] == "ل" and \
                max(abs(x - y) for x, y in zip(a["tight"], b["tight"])) < 0.05:
            ln[i], ln[i + 1] = b, a; i += 2
        else:
            i += 1
    return ln


def check_line(ln, strip_marks=False, page_dir="L", swap_brackets=None):
    """Return (logical_text, reason_or_None). strip_marks: drop all tashkeel (the page's producer
    misplaces marks across lines, so marks cannot be trusted; base letters still can)."""
    if strip_marks:
        ln = [c for c in ln if not (c["ch"] and TASHKEEL.match(c["ch"]))]
    while ln and ln[0]["ch"].isspace():
        ln = ln[1:]
    while ln and ln[-1]["ch"].isspace():
        ln = ln[:-1]
    if not ln:
        return None, "empty"
    text = "".join(c["ch"] for c in ln)
    real = [c for c in ln if not c["gen"]]
    if any(c["mode"] == 3 for c in real):
        return text, "invisible"
    if any(c["maperr"] for c in real) or BAD.search(text):
        return text, "unicode"
    if PUA.search(text):
        return text, "pua"                     # symbol fonts (check boxes, bullets): no text label
    if PRES.search(text):
        return text, "presentation_forms"
    if SUSPECT.search(text):
        text = persian_to_arabic(text)        # glyph-equivalent mapping, see below
        if text is None:
            return "".join(c["ch"] for c in ln), "persian_codepoints"
    if any(abs(c["angle"]) > 0.02 and abs(c["angle"] - 6.2832) > 0.02 for c in real):
        return text, "rotated"
    if not strip_marks and ORPHAN.search(text):
        return text, "orphan_mark"
    if len(text.strip()) == 1 and T.ARABIC.match(text.strip()):
        return text, "isolated_letter"
    # bidi check: UBA visual order of logical indices must follow increasing x
    base = T.base_dir(text) if re.search(r"[A-Za-z\u0600-\u06FF]", text) else page_dir
    lv = T.levels(text, base)
    if len(lv) != len(text):
        return text, "bidi_controls"
    runs = [(i, i + 1, lv[i]) for i in range(len(text))]
    order = [s for s, _, _ in T.reorder(runs)]
    xs = [((ln[i]["tight"][0] + ln[i]["tight"][2]) / 2, ln[i]) for i in order
          if not ln[i]["gen"] and not ln[i]["ch"].isspace() and unicodedata.category(ln[i]["ch"]) not in ("Mn", "Me")]
    if len(xs) >= 2:
        ok = 0
        for (x1, c1), (x2, c2) in zip(xs, xs[1:]):
            tol = 0.3 * max(0.5, c1["tight"][2] - c1["tight"][0], c2["tight"][2] - c2["tight"][0])
            ok += x2 >= x1 - tol
        if ok / (len(xs) - 1) < 0.98:
            return text, "bidi_order"
    if spacing_errors(ln, lv):
        return text, "spacing"
    text = fix_mirrored(text, lv, swap_brackets)
    if text is None:
        return "".join(c["ch"] for c in ln), "brackets"
    return T.nfc(text), None


def spacing_errors(ln, lv, min_space=0.05, max_nospace=0.2):
    """Spaces in the stream must match the ink: between two visually adjacent glyphs (same bidi
    level) a stream space needs a gap >= min_space em, and no space allows <= max_nospace em.
    Measured on WB Arabic and IRS English pages: real word gaps >= 0.11 em (p1), in-word gaps
    <= 0.12 em (p99.5). Catches producers that emit a bracket/space in the wrong place."""
    idx = [i for i, c in enumerate(ln) if not c["gen"] and c["ch"].strip() and unicodedata.category(c["ch"]) not in ("Mn", "Me")]
    bad = 0
    for a, b in zip(idx, idx[1:]):
        if lv[a] != lv[b]:
            continue
        A, B = ln[a], ln[b]
        em = max(1e-3, A["box"][3] - A["box"][1])
        g = ((A["tight"][0] - B["tight"][2]) if lv[a] % 2 else (B["tight"][0] - A["tight"][2])) / em
        has = any(ln[k]["ch"].isspace() for k in range(a + 1, b))
        if (has and g < min_space) or (not has and g > max_nospace):
            bad += 1
    return bad


PAIRS = {"(": ")", "[": "]", "{": "}"}
CLOSE = {v: k for k, v in PAIRS.items()}


def balanced(t):
    st = []
    for ch in t:
        if ch in PAIRS:
            st.append(ch)
        elif ch in CLOSE:
            if not st or st.pop() != CLOSE[ch]:
                return False
    return not st


def persian_to_arabic(text):
    """Some producers map Arabic glyphs to Persian code points. Initial/medial forms of U+06CC,
    U+06BE, U+06A9 look exactly like ي ه ك, so map those; a final/isolated U+06CC is drawn
    dotless, i.e. ى. Anything else (final 06BE/06A9, 06C1, 06D2) is ambiguous: None (drop)."""
    out = []
    for i, ch in enumerate(text):
        joins = i + 1 < len(text) and ("\u0620" <= text[i + 1] <= "\u064A" or text[i + 1] in "\u06CC\u06BE\u06A9")
        if ch == "\u06CC":
            out.append("\u064A" if joins else "\u0649")
        elif ch == "\u06BE" and joins:
            out.append("\u0647")
        elif ch == "\u06A9" and joins:
            out.append("\u0643")
        elif ch in "\u06BE\u06A9\u06C1\u06D2":
            return None
        else:
            out.append(ch)
    return "".join(out)


def bracket_vote(text, lv):
    """+1 if swapping odd-level brackets balances an unbalanced line, -1 if the line is balanced
    as stored and has odd-level brackets, 0 otherwise."""
    if not any(ch in "()[]{}" and lv[i] % 2 for i, ch in enumerate(text)):
        return 0
    if balanced(text):
        return -1
    sw = "".join(ch.translate(T.MIRROR) if lv[i] % 2 and ch in "()[]{}" else ch for i, ch in enumerate(text))
    return 1 if balanced(sw) else 0


def fix_mirrored(text, lv, swap=None):
    """swap=True/False: page-level decision (from bracket_vote over the page); None: decide per line."""
    if swap is not None and any(ch in "()[]{}" and lv[i] % 2 for i, ch in enumerate(text)):
        return "".join(ch.translate(T.MIRROR) if lv[i] % 2 and ch in "()[]{}" else ch for i, ch in enumerate(text)) if swap else text
    return _fix_mirrored_line(text, lv)


def _fix_mirrored_line(text, lv):
    """Some producers store the GLYPH (mirrored bracket) instead of the logical char inside RTL
    runs: ")المتوسط = 66.32(". If swapping brackets at odd levels makes the line balanced while it
    was not, take that; if neither is balanced, return None (drop the line)."""
    if not any(ch in "()[]{}" and lv[i] % 2 for i, ch in enumerate(text)):
        return text                            # LTR-only brackets cannot be mirrored glyphs; may span lines
    if balanced(text):
        return text
    sw = "".join(ch.translate(T.MIRROR) if lv[i] % 2 and ch in "()[]{}" else ch for i, ch in enumerate(text))
    return sw if balanced(sw) else None


def extract(pdf_path, max_pages, rng, lexicon, dpi_choices=(110, 150, 200, 300), page_filter=None):
    doc = pdfium.PdfDocument(str(pdf_path))
    n = len(doc)
    idx = list(range(n))
    rng.shuffle(idx)
    if page_filter:
        idx = [i for i in idx if page_filter(i)]
    pages, stats = [], {"pages_seen": 0, "dropped": {}}
    for pi in idx:
        if len(pages) >= max_pages:
            break
        page = doc[pi]; stats["pages_seen"] += 1
        drop = lambda why: stats["dropped"].__setitem__(why, stats["dropped"].get(why, 0) + 1)
        if page_is_scan(page):
            drop("scan_page"); continue
        tp = page.get_textpage()
        chars = chars_of(page, tp)
        if sum(1 for c in chars if not c["gen"]) < 40:
            drop("little_text"); continue
        raw_lines = [repair_lamalef(ln) for ln in split_lines(chars)]
        strip = any(ORPHAN.search("".join(c["ch"] for c in ln)) for ln in raw_lines)
        n_ar = sum(1 for c in chars if c["ch"] and T.ARABIC.match(c["ch"]))
        n_la = sum(1 for c in chars if c["ch"] and T.LATIN.match(c["ch"]))
        page_dir = "R" if n_ar > n_la else "L"
        votes = 0
        for ln in raw_lines:
            t = "".join(c["ch"] for c in ln)
            if t.strip() and not BAD.search(t):
                b = T.base_dir(t) if re.search(r"[A-Za-z\u0600-\u06FF]", t) else page_dir
                lv = T.levels(t, b)
                if len(lv) == len(t):
                    votes += bracket_vote(t, lv)
        swap = True if votes > 0 else (False if votes < 0 else None)
        lines, fails, fonts = [], {}, set()
        ar_tok = ar_known = 0
        for ln in raw_lines:
            try:
                text, why = check_line(ln, strip, page_dir, swap)
            except Exception:                 # e.g. bidi library assertions on odd control chars
                text, why = "".join(c["ch"] for c in ln), "exception"
            if text is None:
                continue
            if why is None and T.ARABIC.search(text):
                toks = AR_TOKEN.findall(text)
                k = sum(known(t, lexicon) for t in toks)
                ar_tok += len(toks); ar_known += k
                if toks and k / len(toks) < 0.6:
                    why = "lexicon"
                elif any(not known(t, lexicon) and SWAP_SIG.search(t) for t in toks):
                    why = "ligature_suspect"
            if why:
                fails[why] = fails.get(why, 0) + 1
                lines.append({"ok": False, "why": why, "text": text, "chars": ln}); continue
            real = [c for c in ln if not c["gen"] and c["ch"].strip()]
            fonts |= {c["font"] for c in real if c["font"]}
            lines.append({"ok": True, "text": text, "chars": [c for c in ln]})
        nl = len(lines)
        good = sum(l["ok"] for l in lines)
        broken = sum(1 for l in lines if not l["ok"] and l["why"] not in BENIGN)
        n_bidi = sum(1 for l in lines if not l["ok"] and l["why"] == "bidi_order")
        if nl == 0 or good < 5 or broken / nl > 0.10 or n_bidi / nl > 0.05:
            drop("lines:" + ",".join(sorted(fails)) if fails else "no_lines"); continue
        if ar_tok and ar_known / ar_tok < 0.85:
            drop("lexicon_page"); continue
        # render
        dpi = rng.choice(dpi_choices)
        s = dpi / 72.0
        l0, b0, r0, t0 = page.get_cropbox()
        img = page.render(scale=s, crop=(0, 0, 0, 0)).to_pil().convert("RGB")
        Hpt = t0
        def px(box):
            l, b, r, t = box
            return [round((l - l0) * s, 1), round((Hpt - t) * s, 1), round((r - l0) * s, 1), round((Hpt - b) * s, 1)]
        out_lines = []
        for L in lines:
            cs = [c for c in L["chars"] if not c["gen"] and c["ch"].strip()]
            if not cs:
                continue
            bb = px((min(c["box"][0] for c in cs), min(c["box"][1] for c in cs), max(c["box"][2] for c in cs), max(c["box"][3] for c in cs)))
            words, cur = [], []
            for c in L["chars"] + [{"ch": " ", "gen": True}]:
                if c["ch"].isspace():
                    if cur:
                        words.append({"text": T.nfc("".join(x["ch"] for x in cur)),
                                      "bbox": px((min(x["box"][0] for x in cur), min(x["box"][1] for x in cur),
                                                  max(x["box"][2] for x in cur), max(x["box"][3] for x in cur)))})
                        cur = []
                elif not c["gen"]:
                    cur.append(c)
            if not L["ok"]:   # region with untrusted text: keep the box so trainers can mask it
                out_lines.append({"text": None, "bbox": bb, "words": [], "block": "text", "ignore": True, "why": L["why"]})
                continue
            text = re.sub(r"\s+", " ", L["text"]).strip()
            out_lines.append({"text": text, "text_visual": T.visual(text, page_dir if not re.search(r"[A-Za-z\u0600-\u06FF]", text) else None), "lang": T.lang_of(text), "bbox": bb, "words": words,
                              "font": cs[0]["font"], "size_px": round(cs[0]["size"] * s, 1), "block": "text", "ignore": False})
        pages.append({"page_index": pi, "image": img, "width": img.width, "height": img.height, "dpi": dpi,
                      "lines": out_lines, "blocks": [], "tashkeel": "stripped" if strip else "kept", "complete": all(not l["ignore"] for l in out_lines),
                      "tables": safe_tables(pdf_path, pi, [l for l in out_lines if not l["ignore"]], s, l0, Hpt),
                      "fonts": sorted(fonts)})
    stats["pages_kept"] = len(pages)
    return pages, stats


def safe_tables(*a):
    try:
        return tables_of(*a)
    except Exception:
        return []


def tables_of(pdf_path, pi, lines, s, l0, Hpt):
    """Ruled tables via pdfplumber (geometry only); cell text from the CHECKED lines whose
    centre lies in the cell. A table is kept only if every non-empty cell is covered."""
    try:
        import pdfplumber
    except Exception:
        return []
    out = []
    with pdfplumber.open(str(pdf_path), pages=[pi + 1]) as pdf:
        p = pdf.pages[0]
        top0 = p.bbox[1]
        for tb in p.find_tables({"vertical_strategy": "lines", "horizontal_strategy": "lines"}):
            cells = []
            rows = tb.rows
            if len(rows) < 2 or max(len(r.cells) for r in rows) < 2:
                continue
            for ri, row in enumerate(rows):
                for ci, cb in enumerate(row.cells):
                    if cb is None:
                        continue
                    x0, t, x1, b = cb
                    bb = [round((x0 - l0) * s, 1), round((t - top0) * s, 1), round((x1 - l0) * s, 1), round((b - top0) * s, 1)]
                    inside = [l for l in lines if bb[0] <= (l["bbox"][0] + l["bbox"][2]) / 2 <= bb[2]
                              and bb[1] <= (l["bbox"][1] + l["bbox"][3]) / 2 <= bb[3]]
                    inside.sort(key=lambda l: l["bbox"][1])
                    cells.append({"row": ri, "col": ci, "rowspan": 1, "colspan": 1, "header": ri == 0, "bbox": bb,
                                  "text": "\n".join(l["text"] for l in inside)})
            x0, t, x1, b = tb.bbox
            tbb = [(x0 - l0) * s, (t - top0) * s, (x1 - l0) * s, (b - top0) * s]
            tol = 2.0
            inside_tb = [l for l in lines if tbb[0] <= (l["bbox"][0] + l["bbox"][2]) / 2 <= tbb[2]
                         and tbb[1] <= (l["bbox"][1] + l["bbox"][3]) / 2 <= tbb[3]]
            if not all(any(c["bbox"][0] - tol <= l["bbox"][0] and l["bbox"][2] <= c["bbox"][2] + tol and
                           c["bbox"][1] - tol <= l["bbox"][1] and l["bbox"][3] <= c["bbox"][3] + tol for c in cells)
                       for l in inside_tb):
                continue          # a text line crosses cell borders: cell texts would be wrong
            out.append({"bbox": [round((x0 - l0) * s, 1), round((t - top0) * s, 1), round((x1 - l0) * s, 1), round((b - top0) * s, 1)],
                        "rows": len(rows), "cols": max(len(r.cells) for r in rows), "style": "grid", "rtl": None,
                        "header_rows": 1, "cells": cells, "source": "pdfplumber-lines", "col_order": "visual_ltr"})
    return out


if __name__ == "__main__":
    import random
    ap = argparse.ArgumentParser(); ap.add_argument("pdf"); ap.add_argument("lexicon"); ap.add_argument("out")
    ap.add_argument("--pages", type=int, default=3)
    a = ap.parse_args()
    out = pathlib.Path(a.out); out.mkdir(parents=True, exist_ok=True)
    pages, stats = extract(a.pdf, a.pages, random.Random(1), load_lexicon(a.lexicon))
    for p in pages:
        stem = f"{pathlib.Path(a.pdf).stem}-p{p['page_index']}"
        p["image"].save(out / f"{stem}.png")
        (out / f"{stem}.json").write_text(json.dumps({k: v for k, v in p.items() if k != "image"}, ensure_ascii=False, indent=0))
    print(json.dumps(stats))
