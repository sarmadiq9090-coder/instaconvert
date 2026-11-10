"""Owner documents -> line crops (owner decision 2026-11-10, brain 20261110T162244Z, relayed by the manager).
Prepared only; it is run after the owner confirms and names the private Kaggle dataset.

PRIVACY (strict, by construction):
  - this script never prints or writes document text, names, amounts or file names to stdout, logs or the
    summary; it reports COUNTS ONLY. Document ids are sha256(file bytes)[:12]; the source file name is
    never stored. Exceptions are reported by type only (messages can contain paths or text).
  - full-page renders stay in memory and are never saved; only line crops (h 48) and their text are written,
    into OUT/ownertrain and OUT/ownerdev (which go only to a PRIVATE Kaggle dataset).
TRUTH: text-layer PDFs only, through bench/data/pdf_labels.py (strict trust rules: no OCR layers, bidi check,
  lexicon filter, page-level 95% rule) and real_lines.crops (crop must hold only its own line's ink).
  Scans and photos have no truth: they are only COUNTED here (pseudo-labels later, under PSEUDO-LABELS.md).
SPLIT: by document. ownerdev = the truth-bearing documents with the most lines, taken in that order until
  ownerdev holds about 30% of all documents (at least one); it is never trained on. The rest is ownertrain.

usage: python -I bench/train/owner_lines.py --lib BENCH_DATA_DIR --in DOCS_DIR --lexicon LEXICON.txt --out OUT_DIR
       [--dev-share 0.3] [--workers 3]
"""
import argparse, hashlib, json, pathlib, random, sys
from multiprocessing import Pool

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
PDF = (".pdf",)
IMG = (".png", ".jpg", ".jpeg", ".tif", ".tiff", ".bmp", ".webp", ".heic")


def doc_id(path):
    return hashlib.sha256(pathlib.Path(path).read_bytes()).hexdigest()[:12]


def job(args):
    path, a = args
    sys.path.insert(0, a["lib"])
    import pdf_labels as PL
    from make_rec_data import normalise
    from real_lines import crops
    did = doc_id(path)
    try:
        lex = PL.load_lexicon(a["lexicon"])
        pages, stats = PL.extract(path, 10_000, random.Random(did), lex)
    except Exception as e:  # untrusted file: count it, never crash, never echo its message
        return did, [], {"error": type(e).__name__}
    out = []
    for p in pages:
        for k, (im, text, lang) in enumerate(crops(p, normalise)):
            out.append((f"{did}-p{p['page_index']}-{k:03d}", im, text, lang))
    return did, out, {"pages_kept": stats.get("pages_kept", 0) if isinstance(stats, dict) else 0}


def main():
    ap = argparse.ArgumentParser()
    for k in ("lib", "in", "lexicon", "out"):
        ap.add_argument(f"--{k}", required=True)
    ap.add_argument("--dev-share", type=float, default=0.3); ap.add_argument("--workers", type=int, default=3)
    a = ap.parse_args()
    files = sorted(p for p in pathlib.Path(getattr(a, "in")).rglob("*") if p.is_file())
    pdfs = [p for p in files if p.suffix.lower() in PDF]
    imgs = [p for p in files if p.suffix.lower() in IMG]
    args = vars(a)
    results = {}
    with Pool(a.workers) as pool:
        for did, rows, st in pool.imap_unordered(job, [(str(p), args) for p in pdfs]):
            results[did] = (rows, st)
    n_docs = len(pdfs) + len(imgs)
    truth = sorted(((d, len(r)) for d, (r, _) in results.items() if r), key=lambda x: (-x[1], x[0]))
    want = max(1, round(a.dev_share * n_docs)) if truth else 0
    dev = {d for d, _ in truth[:want]}
    out = pathlib.Path(a.out)
    counts = {"documents": n_docs, "pdf": len(pdfs), "images_no_truth": len(imgs),
              "pdf_without_truth": sum(1 for r, _ in results.values() if not r),
              "pdf_errors": sum(1 for _, st in results.values() if "error" in st),
              "ownerdev_docs": len(dev), "ownertrain_docs": len(truth) - len(dev),
              "ownerdev_lines": 0, "ownertrain_lines": 0, "lines_ar": 0, "lines_en": 0}
    for s in ("ownertrain", "ownerdev"):
        (out / s / "img").mkdir(parents=True, exist_ok=True)
    files_out = {s: open(out / s / "labels.jsonl", "w", encoding="utf-8") for s in ("ownertrain", "ownerdev")}
    for did, (rows, _) in sorted(results.items()):
        s = "ownerdev" if did in dev else "ownertrain"
        for rid, im, text, lang in rows:
            im.save(out / s / "img" / f"{rid}.png", compress_level=3)
            files_out[s].write(json.dumps({"id": rid, "w": im.width, "text": text, "kind": "owner", "lang": lang,
                                           "doc_type": "owner", "doc_id": did, "split": s}, ensure_ascii=False) + "\n")
            counts[f"{s}_lines"] += 1; counts[f"lines_{'ar' if lang == 'ar' else 'en'}"] += 1
    for f in files_out.values():
        f.close()
    (out / "counts.json").write_text(json.dumps(counts))
    print(json.dumps(counts))  # counts only


if __name__ == "__main__":
    main()
