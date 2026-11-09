"""O4 (council 2026-11-08): line crops from openly licensed REAL text-layer PDFs, self-labelled by
bench/data/pdf_labels.py (branch claude/qa-data: strict text-layer trust rules, bidi check, lexicon
filter). Labels come from the PDF text layer, never from any recogniser's output.

Split by DOCUMENT: about 20% of documents (sha256 of the doc id) go to `realdev` (evaluation only, never
trained on), the rest to `realtrain`. Output matches make_rec_data.py: SPLIT/img/<id>.png (h 48) and
SPLIT/labels.jsonl with id, w, text (logical order, tashkeel/tatweel removed), kind "real", lang,
doc_type, doc_id, licence, source.

usage: python bench/train/real_lines.py --lib BENCH_DATA_DIR --sources SOURCES.json --raw RAW_DIR
       --lexicon LEXICON.txt --out OUT_DIR [--pages 3] [--workers 3]
"""
import argparse, hashlib, json, pathlib, random, sys
from multiprocessing import Pool

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
H, MAX_RATIO = 48, 20


def split_of(doc_id, dev_share=0.2):
    return "realdev" if hashlib.sha256(doc_id.encode()).digest()[0] < 256 * dev_share else "realtrain"


def crops(page, normalise):
    """Line crops whose padded box holds no other line's ink (the label must match the image)."""
    img = page["image"].convert("RGB"); W, Hh = img.size
    lines = [l for l in page["lines"] if l.get("text") and not l.get("ignore")]
    boxes = [l["bbox"] for l in page["lines"]]
    out = []
    for ln in lines:
        x0, y0, x1, y1 = ln["bbox"]; h = y1 - y0
        if h < 6 or x1 - x0 < 4:
            continue
        p = max(2, round(0.12 * h))
        c = (max(0, x0 - p), max(0, y0 - p), min(W, x1 + p), min(Hh, y1 + p))
        clash = False
        for b in boxes:
            if b is ln["bbox"]:
                continue
            ix = max(0, min(c[2], b[2]) - max(c[0], b[0])); iy = max(0, min(c[3], b[3]) - max(c[1], b[1]))
            if ix * iy > 0.02 * (c[2] - c[0]) * (c[3] - c[1]):
                clash = True; break
        if clash:
            continue
        im = img.crop(c)
        nw = round(im.width * H / im.height)
        if nw > H * MAX_RATIO or nw < 8:
            continue
        text = normalise(ln["text"])
        if not text.strip():
            continue
        try:  # a broken text layer can carry lone surrogates: such a label is untrusted, drop the line
            text.encode("utf-8")
        except UnicodeEncodeError:
            continue
        out.append((im.resize((nw, H)), text, ln.get("lang") or ("ar" if any("؀" <= ch <= "ۿ" for ch in text) else "en")))
    return out


def job(args):
    src, pdf, a = args
    sys.path.insert(0, a["lib"])
    import pdf_labels as PL
    from make_rec_data import normalise
    lex = PL.load_lexicon(a["lexicon"])
    rng = random.Random(src["id"])
    try:
        pages, stats = PL.extract(pdf, a["pages"], rng, lex)
    except Exception as e:  # untrusted PDF: skip it, never crash the batch
        return src["id"], [], {"error": repr(e)[:200]}
    split = split_of(src["id"]); rows = []
    for p in pages:
        for k, (im, text, lang) in enumerate(crops(p, normalise)):
            rid = f"{split}-{src['id']}-p{p['page_index']}-{k:03d}"
            im.save(pathlib.Path(a["out"]) / split / "img" / f"{rid}.png", compress_level=3)
            rows.append({"id": rid, "w": im.width, "text": text, "kind": "real", "block": "line", "doc_type": src.get("doc_type", "real"),
                         "lang": lang, "phase": src.get("phase", 1), "font": "real", "style": "real", "indic": any("٠" <= ch <= "٩" for ch in text),
                         "arabic": any("؀" <= ch <= "ۿ" for ch in text), "occluded": False,
                         "doc_id": src["id"], "licence": src["licence"], "source": src["url"], "split": split})
    return src["id"], rows, stats


def main():
    ap = argparse.ArgumentParser()
    for k in ("lib", "sources", "raw", "lexicon", "out"):
        ap.add_argument(f"--{k}", required=True)
    ap.add_argument("--pages", type=int, default=3); ap.add_argument("--workers", type=int, default=3)
    a = ap.parse_args()
    out = pathlib.Path(a.out)
    for s in ("realtrain", "realdev"):
        (out / s / "img").mkdir(parents=True, exist_ok=True)
    srcs = json.load(open(a.sources, encoding="utf-8"))
    pdfdir = pathlib.Path(a.raw) / "pdf"
    todo = [(s, str(pdfdir / f"{s['id']}.pdf"), vars(a)) for s in srcs if (pdfdir / f"{s['id']}.pdf").exists()]
    files = {s: open(out / s / "labels.jsonl", "w", encoding="utf-8") for s in ("realtrain", "realdev")}
    n = {"docs": 0, "realtrain": 0, "realdev": 0}
    with Pool(a.workers) as pool:
        for sid, rows, stats in pool.imap_unordered(job, todo):
            n["docs"] += 1
            for r in rows:
                files[r["split"]].write(json.dumps(r, ensure_ascii=False) + "\n"); n[r["split"]] += 1
            print(sid, len(rows), json.dumps(stats)[:160], flush=True)
    for f in files.values():
        f.close()
    print("done", n)


if __name__ == "__main__":
    main()
