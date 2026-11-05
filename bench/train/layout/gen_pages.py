"""Method 2 data: full synthetic pages (letters, memos, invoices, statements; ar + en) with
ground truth for layout, reading order and table structure. Uses the SAME templates as the
recogniser data (synth/templates), so a new phase-2 template automatically yields pages too.

Per page:  <id>.png (A4, 150 dpi, light scan degradation) and an entry in pages.jsonl:
  {"id","doc_type","lang","dir","size","blocks":[{"id","type","align","bbox","order",
     "lines":[{"text","kind","bbox"}]}],
   "tables":[{"block","bbox","bordered","n_rows","n_cols",
     "cells":[{"r","c","vc","bbox","text","header"}]}],     c = logical column, vc = visual (left->right)
   "noise":[{"type":"stamp"|"signature","bbox"}], "truncated": bool}
Exports (standard formats for a layout or table-structure trainer):
  coco_layout.json        block boxes (header,title,field,paragraph,list,table,signature,footer,stamp)
  tables_pubtabnet.jsonl  table crops in PubTabNet format (structure tokens in VISUAL order,
                          left->right; the app maps visual -> logical columns by page direction)

usage: python bench/train/layout/gen_pages.py OUT_DIR SPLIT N [--phase 1]
SPLIT uses the same font split as the recogniser (train / calib / gate fonts, disjoint seeds).
"""
import argparse, io, json, pathlib, random, sys
import numpy as np
from PIL import Image, ImageDraw, ImageFilter

HERE = pathlib.Path(__file__).resolve().parent.parent
sys.path.insert(0, str(HERE))
from synth.templates import TEMPLATES  # noqa: E402
from synth.render import font, has_arabic, _stamp, _signature  # noqa: E402
import fonts as F  # noqa: E402

W, H, M = 1240, 1754, 90           # A4 @150 dpi, margin
SEED_BASE = {"train": 0, "calib": 1_000_000, "gate": 2_000_000}
CATS = ["header", "title", "field", "paragraph", "list", "table", "signature", "footer", "stamp"]


def pick_font(pool, text, lang, rng, prefer=None):
    if prefer and F.covering([prefer], text, lang):
        return prefer
    c = F.covering(pool, text, lang, rng)
    return rng.choice(c) if c else None


def text_box(d, xy, text, f, direction, fill):
    bb = d.textbbox(xy, text, font=f, direction=direction)
    d.text(xy, text, font=f, fill=fill, direction=direction)
    return [int(bb[0]), int(bb[1]), int(bb[2]), int(bb[3])]


def render_page(doc, pool, rng):
    rtl = doc["dir"] == "rtl"; lang = doc["lang"]
    img = Image.new("RGB", (W, H), (255, 255, 255)); d = ImageDraw.Draw(img)
    main = rng.choice([f for f in pool if (f["script"] == "ar") == rtl] or pool)
    body = rng.choice([22, 24, 25, 27, 29]); ink = (rng.randint(0, 40),) * 3
    y = M + rng.randint(0, 40); order = 0
    out = {"blocks": [], "tables": [], "noise": [], "truncated": False}
    blocks = list(doc["blocks"])
    twin = None
    if doc["doc_type"] in ("letter", "invoice", "statement") and blocks and blocks[0]["type"] == "header" and rng.random() < 0.5:
        # bilingual letterhead: the other language's block on the opposite side, same rows
        from synth import content as C
        other = [rng.choice(C.EN_ORGS) for _ in range(len(blocks[0]["lines"]))] if rtl else \
                [rng.choice(C.AR_ORGS_1 + C.AR_ORGS_2) for _ in range(len(blocks[0]["lines"]))]
        twin = {"type": "header", "align": "end", "lines": [{"text": t, "kind": "text"} for t in other], "twin": True}
        blocks[0] = dict(blocks[0], align="start")
    for bi, b in enumerate(blocks):
        if bi == 1 and twin is not None:  # the twin block shares the rows of block 0
            y_after = y; y = out["blocks"][0]["bbox"][1] if out["blocks"] else y
            size = body + 2; lh = int(size * 1.6); lines = []; bx0, bx1 = W, 0; y0 = y
            for ln in twin["lines"]:
                fo = pick_font(pool, ln["text"], "ar" if not rtl else "en", rng)
                if not fo:
                    continue
                f = font(fo["path"], size); dr = "rtl" if has_arabic(ln["text"]) else "ltr"
                bb = f.getbbox(ln["text"], direction=dr); tw = bb[2] - bb[0]
                x = M if rtl else W - M - tw
                tb = text_box(d, (x - bb[0], y), ln["text"], f, dr, ink)
                lines.append({"text": ln["text"], "kind": "text", "bbox": tb, "order": order}); order += 1
                bx0, bx1 = min(bx0, tb[0]), max(bx1, tb[2]); y += lh
            out["blocks"].append({"id": "twin", "type": "header", "align": "end", "bbox": [bx0, y0, bx1, y], "order": 0.5, "lines": lines})
            y = max(y, y_after) + 10
        if b["type"] == "table":
            fs = max(18, body - 4)
            hdr, rows = b["header"], b["rows"]; nc = len(hdr)
            grid = [hdr] + rows
            fonts_ = [[pick_font(pool, c["text"] or "0", lang, rng, main) for c in r] for r in grid]
            widths = [0] * nc
            for r, fr in zip(grid, fonts_):
                for j, (c, fo) in enumerate(zip(r, fr)):
                    if c["text"] and fo:
                        f = font(fo["path"], fs)
                        bb = f.getbbox(c["text"], direction="rtl" if has_arabic(c["text"]) else "ltr")
                        widths[j] = max(widths[j], bb[2] - bb[0])
            padc = rng.randint(10, 24); colw = [w + 2 * padc for w in widths]
            tot = sum(colw)
            if tot > W - 2 * M:  # shrink: proportionally narrower font is simpler than wrapping
                fs = int(fs * (W - 2 * M) / tot); colw = [int(c * (W - 2 * M) / tot) for c in colw]; tot = sum(colw)
                fs = max(12, fs)
            rh = int(fs * rng.uniform(1.6, 2.1))
            if y + rh * len(grid) > H - M:
                out["truncated"] = True; break
            x0 = (W - M - tot) if rtl else M
            vis = list(range(nc))[::-1] if rtl else list(range(nc))   # visual position -> logical col
            xs = [x0]
            for vc in range(nc):
                xs.append(xs[-1] + colw[vis[vc]])
            cells = []
            for ri, (r, fr) in enumerate(zip(grid, fonts_)):
                for vc in range(nc):
                    c = vis[vc]; cell = r[c]; fo = fr[c]
                    cb = [xs[vc], y + ri * rh, xs[vc + 1], y + (ri + 1) * rh]
                    tb = None
                    if cell["text"] and fo:
                        f = font(fo["path"], fs); dr = "rtl" if has_arabic(cell["text"]) else "ltr"
                        bb = f.getbbox(cell["text"], direction=dr); tw = bb[2] - bb[0]
                        num = cell["kind"] in ("amount", "serial", "date")
                        if num:  # numbers right-aligned in LTR tables, left-aligned in RTL ones
                            tx = cb[0] + padc if rtl else cb[2] - padc - tw
                        else:
                            tx = cb[2] - padc - tw if rtl else cb[0] + padc
                        ty = cb[1] + (rh - (bb[3] - bb[1])) // 2 - bb[1]
                        tb = text_box(d, (tx - bb[0], ty), cell["text"], f, dr, ink)
                    cells.append({"r": ri, "c": c, "vc": vc, "bbox": cb, "text_bbox": tb, "text": cell["text"],
                                  "kind": cell["kind"], "header": ri == 0, "order": None})
                for cl in sorted((x for x in cells if x["r"] == ri), key=lambda x: x["c"]):  # LOGICAL column order
                    if cl["text_bbox"]:
                        cl["order"] = order; order += 1
            tb_ = [xs[0], y, xs[-1], y + rh * len(grid)]
            if b.get("bordered"):
                for yy in range(len(grid) + 1):
                    d.line([xs[0], y + yy * rh, xs[-1], y + yy * rh], fill=(40, 40, 40), width=2)
                for xx in xs:
                    d.line([xx, y, xx, y + rh * len(grid)], fill=(40, 40, 40), width=2)
            elif rng.random() < 0.6:  # borderless, often with a rule under the header
                d.line([xs[0], y + rh, xs[-1], y + rh], fill=(60, 60, 60), width=2)
            out["tables"].append({"block": bi, "bbox": tb_, "bordered": bool(b.get("bordered")),
                                  "n_rows": len(grid), "n_cols": nc, "cells": cells})
            out["blocks"].append({"id": bi, "type": "table", "align": "center", "bbox": tb_, "order": bi, "lines": []})
            y += rh * len(grid) + rng.randint(20, 50)
            continue
        size = {"header": body + 2, "title": body + 6}.get(b["type"], body)
        lh = int(size * rng.uniform(1.45, 1.8))
        lines, bx0, by0, bx1 = [], W, y, 0
        if y + lh * len(b["lines"]) > H - M:
            out["truncated"] = True; break
        for ln in b["lines"]:
            fo = pick_font(pool, ln["text"], lang, rng, main)
            if not fo:
                continue
            f = font(fo["path"], size); dr = "rtl" if has_arabic(ln["text"]) else "ltr"
            bb = f.getbbox(ln["text"], direction=dr); tw = bb[2] - bb[0]
            if tw > W - 2 * M:
                continue
            al = b["align"]
            start_right = rtl
            if al == "center":
                x = (W - tw) // 2
            elif (al == "start") == start_right:
                x = W - M - tw
            else:
                x = M
            tb = text_box(d, (x - bb[0], y), ln["text"], f, dr, ink)
            lines.append({"text": ln["text"], "kind": ln["kind"], "bbox": tb, "order": order}); order += 1
            bx0, bx1 = min(bx0, tb[0]), max(bx1, tb[2])
            y += lh
        if lines:
            out["blocks"].append({"id": bi, "type": b["type"], "align": b["align"], "bbox": [bx0, by0, bx1, y - lh + size + 6],
                                  "order": bi, "lines": lines})
        y += rng.randint(14, 44)
    # stamps and signatures (noise, not part of reading order)
    ov = Image.new("RGBA", (W, H), (0, 0, 0, 0)); od = ImageDraw.Draw(ov)
    sig = [b for b in out["blocks"] if b["type"] == "signature"]
    if sig and rng.random() < 0.8:
        b = sig[0]["bbox"]; _signature(rng, od, (b[0] - 20, b[1] - 40, b[2] + 20, b[3]))
        out["noise"].append({"type": "signature", "bbox": [b[0] - 20, b[1] - 40, b[2] + 20, b[3]]})
    if rng.random() < 0.6:
        tgt = rng.choice(out["blocks"]) if out["blocks"] else None
        if tgt:
            cx = rng.randint(tgt["bbox"][0], max(tgt["bbox"][0] + 1, tgt["bbox"][2])); cy = tgt["bbox"][3]
            rad = rng.randint(60, 110); _stamp(rng, od, cx, cy, rad)
            out["noise"].append({"type": "stamp", "bbox": [cx - rad, cy - rad, cx + rad, cy + rad]})
    img = Image.alpha_composite(img.convert("RGBA"), ov).convert("RGB")
    # light page degradation (geometry untouched so boxes stay exact)
    a = np.asarray(img).astype(np.float32)
    if rng.random() < 0.5:
        a += np.random.default_rng(rng.randint(0, 2**31)).normal(0, rng.uniform(2, 9), a.shape[:2])[..., None]
    img = Image.fromarray(np.clip(a, 0, 255).astype(np.uint8))
    if rng.random() < 0.4:
        img = img.filter(ImageFilter.GaussianBlur(rng.uniform(0.3, 0.9)))
    if rng.random() < 0.5:
        bio = io.BytesIO(); img.save(bio, "JPEG", quality=rng.randint(45, 90)); bio.seek(0); img = Image.open(bio).convert("RGB")
    return img, out


def pubtabnet(t, img, pid):
    """Table crop + PubTabNet record (structure tokens in visual left->right order)."""
    x0, y0, x1, y1 = t["bbox"]; pad = 8
    crop = img.crop((x0 - pad, y0 - pad, x1 + pad, y1 + pad))
    toks, cells = ["<thead>"], []
    for r in range(t["n_rows"]):
        if r == 1:
            toks += ["</thead>", "<tbody>"]
        toks.append("<tr>")
        for c in sorted([c for c in t["cells"] if c["r"] == r], key=lambda c: c["vc"]):
            toks += ["<td>", "</td>"]
            tb = c["text_bbox"]
            cells.append({"tokens": list(c["text"]), **({"bbox": [tb[0] - x0 + pad, tb[1] - y0 + pad, tb[2] - x0 + pad, tb[3] - y0 + pad]} if tb else {})})
        toks.append("</tr>")
    toks.append("</tbody>" if t["n_rows"] > 1 else "</thead>")
    return crop, {"filename": f"{pid}_t{t['block']}.png", "html": {"structure": {"tokens": toks}, "cells": cells}}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("out"); ap.add_argument("split", choices=list(SEED_BASE)); ap.add_argument("n", type=int)
    ap.add_argument("--phase", type=int, default=1)
    a = ap.parse_args()
    out = pathlib.Path(a.out) / a.split; (out / "img").mkdir(parents=True, exist_ok=True); (out / "tables").mkdir(exist_ok=True)
    pool = F.load(a.split)
    tmpl = sorted(k for k, m in TEMPLATES.items() if m.PHASE <= a.phase)
    coco = {"images": [], "annotations": [], "categories": [{"id": i + 1, "name": c} for i, c in enumerate(CATS)]}
    with open(out / "pages.jsonl", "w", encoding="utf-8") as fp, open(out / "tables_pubtabnet.jsonl", "w", encoding="utf-8") as ft:
        for i in range(a.n):
            rng = random.Random(SEED_BASE[a.split] * 13 + i * 104729 + 5)
            dt = tmpl[i % len(tmpl)]; lang = ("ar", "en")[(i // len(tmpl)) % 2]
            doc = TEMPLATES[dt].build(rng, lang)
            img, ann = render_page(doc, pool, rng)
            pid = f"{a.split}-p{i:05d}"
            img.save(out / "img" / f"{pid}.jpg", quality=88)
            rec = {"id": pid, "doc_type": dt, "lang": lang, "dir": doc["dir"], "size": [W, H], **ann}
            fp.write(json.dumps(rec, ensure_ascii=False) + "\n")
            coco["images"].append({"id": i, "file_name": f"img/{pid}.jpg", "width": W, "height": H})
            for b in ann["blocks"] + [{"type": n["type"] if n["type"] == "stamp" else "signature", "bbox": n["bbox"]} for n in ann["noise"]]:
                x0, y0, x1, y1 = b["bbox"]
                coco["annotations"].append({"id": len(coco["annotations"]), "image_id": i, "category_id": CATS.index(b["type"]) + 1,
                                            "bbox": [x0, y0, x1 - x0, y1 - y0], "area": (x1 - x0) * (y1 - y0), "iscrowd": 0})
            for t in ann["tables"]:
                crop, r = pubtabnet(t, img, pid)
                crop.save(out / "tables" / r["filename"]); ft.write(json.dumps(r, ensure_ascii=False) + "\n")
            if i % 50 == 0:
                print(a.split, i, flush=True)
    json.dump(coco, open(out / "coco_layout.json", "w"))


if __name__ == "__main__":
    main()
