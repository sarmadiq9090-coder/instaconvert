"""Real-scan DEV set (evaluation only), licence ruling 2026-11-10 14:50 UTC (manager).

Sources (pinned, see REALSCAN_CANDIDATES.md and the provenance written next to the set):
  - CORD v2 test split (naver-clova-ix/cord-v2 @ 7f0115a4, CC BY 4.0; "CORD, Clova AI (NAVER), CC BY 4.0,
    https://huggingface.co/datasets/naver-clova-ix/cord-v2; Park et al. 2019"): real receipt photos with HUMAN
    line truth (words grouped by row_id, boxes). Lines are taken as they are.
  - NOD Yarmouk subset, yarmouk_01_col (Zenodo 10.5281/zenodo.5068735 v1.0.0, CC BY 4.0; "Hegghammer, Thomas. 2021.
    Noisy OCR Dataset (NOD). Zenodo. https://doi.org/10.5281/zenodo.5068735"; Abu Doush et al. 2018): printed and
    scanned Arabic pages with PAGE-level truth. Evaluation only (the page text is Arabic Wikipedia, CC BY-SA).
    Lines: detected with the RapidOCR 3.10.0 detector (PP-OCRv6 det small, Apache-2.0), read with Tesseract 5 +
    tessdata_best ara/eng 4.1.0 (Apache-2.0) ONLY to locate the line in the page truth; the label is the verbatim
    span of the page truth. Accepted only if the span's first and last words equal Tesseract's, the token match
    ratio is >= 0.75 and the best span is unique (runner-up < best - 0.1). Marked "auto-aligned, not human-verified".
The aligner (Tesseract) is not one of our readers, so acceptance does not depend on what our models read.

usage: python -I bench/train/realscan_dev.py RAW_DIR OUT_DIR [--workers 2]
"""
import argparse, difflib, hashlib, io, json, os, pathlib, re, subprocess, sys, tempfile, unicodedata
from multiprocessing import Pool

H, MAX_RATIO = 48, 33  # 33 = the app's MAX_W 1600 px at h 48 (wide scanned body lines)
TESSDATA = "/home/user/ic-models/tessdata"


def norm(s):
    return re.sub(r"\s+", " ", unicodedata.normalize("NFC", s)).strip()


def to_line(im):
    nw = round(im.width * H / im.height)
    return None if nw > H * MAX_RATIO or nw < 8 else im.resize((nw, H))


def cord_rows(raw):
    import pyarrow.parquet as pq
    from PIL import Image
    t = pq.read_table(next((raw / "cord").glob("test-*.parquet"))).to_pylist()
    out = []
    for k, r in enumerate(t):
        img = Image.open(io.BytesIO(r["image"]["bytes"])).convert("RGB")
        rows = {}
        for vl in json.loads(r["ground_truth"])["valid_line"]:
            for w in vl["words"]:
                rows.setdefault(w["row_id"], []).append(w)
        for j, (rid, ws) in enumerate(sorted(rows.items())):
            ws = sorted(ws, key=lambda w: w["quad"]["x1"])
            text = norm(" ".join(w["text"] for w in ws))
            xs = [w["quad"][f"x{i}"] for w in ws for i in (1, 2, 3, 4)]; ys = [w["quad"][f"y{i}"] for w in ws for i in (1, 2, 3, 4)]
            x0, x1, y0, y1 = min(xs), max(xs), min(ys), max(ys); p = max(2, round(0.12 * (y1 - y0)))
            if not text or y1 - y0 < 6:
                continue
            im = to_line(img.crop((max(0, x0 - p), max(0, y0 - p), min(img.width, x1 + p), min(img.height, y1 + p))))
            if im is not None:
                out.append((f"cord-{k:03d}-{j:03d}", im, text, "en", "cord_receipt", f"cord-test-{k:03d}",
                            "CC-BY-4.0", "https://huggingface.co/datasets/naver-clova-ix/cord-v2", "human"))
    return out


def tess(im):
    with tempfile.NamedTemporaryFile(suffix=".png") as f:
        im.save(f.name)
        try:  # one thread per call (the pool runs several); a stuck call rejects the line, never the run
            r = subprocess.run(["tesseract", f.name, "-", "-l", "ara+eng", "--psm", "7", "--tessdata-dir", TESSDATA],
                               capture_output=True, text=True, timeout=120, env={**os.environ, "OMP_THREAD_LIMIT": "1"})
        except subprocess.TimeoutExpired:
            return ""
    return norm(r.stdout)


def bare(w):
    return re.sub(r"[^\w]", "", w)


def align(read, truth_toks):
    """Verbatim truth span for a Tesseract line read, or None (rules in the module docstring)."""
    rt = read.split()
    if len(rt) < 2:
        return None
    cands = []
    for n in (len(rt) - 1, len(rt), len(rt) + 1):
        if n < 2:
            continue
        for i in range(0, max(0, len(truth_toks) - n) + 1):
            span = truth_toks[i:i + n]
            cands.append((difflib.SequenceMatcher(None, " ".join(rt), " ".join(span)).ratio(), i, n))
    if not cands:
        return None
    cands.sort(reverse=True)
    best, bi, bn = cands[0]
    runner = max((c for c in cands[1:] if c[1] + c[2] <= bi or c[1] >= bi + bn), default=(0, 0, 0))[0]
    span = truth_toks[bi:bi + bn]
    if best < 0.75 or runner >= best - 0.1 or bare(span[0]) != bare(rt[0]) or bare(span[-1]) != bare(rt[-1]):
        return None
    return " ".join(span)


def yarmouk_page(args):
    tif, gt = args
    from PIL import Image
    import numpy as np
    from rapidocr import RapidOCR
    eng = RapidOCR()
    img = Image.open(tif).convert("RGB")
    truth = norm(open(gt, encoding="utf-8", errors="replace").read()).split()
    det = eng(np.array(img), use_det=True, use_cls=False, use_rec=False)
    out, seen = [], 0
    for j, q in enumerate(det.boxes if det.boxes is not None else []):
        x0, y0 = q[:, 0].min(), q[:, 1].min(); x1, y1 = q[:, 0].max(), q[:, 1].max()
        p = max(2, round(0.12 * (y1 - y0)))
        crop = img.crop((max(0, int(x0 - p)), max(0, int(y0 - p)), min(img.width, int(x1 + p)), min(img.height, int(y1 + p))))
        if y1 - y0 < 12 or y1 - y0 > 200 or (x1 - x0) < 2 * (y1 - y0):  # not a text line (icon, figure, single glyph)
            continue
        seen += 1
        lab = align(tess(crop), truth)
        im = to_line(crop) if lab else None
        if im is not None:
            pid = pathlib.Path(tif).stem
            out.append((f"yarmouk-{pid}-{j:03d}", im, lab, "ar", "yarmouk_book", f"yarmouk-{pid}", "CC-BY-4.0",
                        "https://doi.org/10.5281/zenodo.5068735", "auto-aligned, not human-verified"))
    return out, seen


def main():
    ap = argparse.ArgumentParser(); ap.add_argument("raw"); ap.add_argument("out"); ap.add_argument("--workers", type=int, default=2)
    a = ap.parse_args()
    raw, out = pathlib.Path(a.raw), pathlib.Path(a.out) / "realscan"
    (out / "img").mkdir(parents=True, exist_ok=True)
    rows = cord_rows(raw)
    pages = [(str(t), str(raw / "yarmouk/x/ground_truth/yarmouk_gt" / (t.stem.split("_")[0] + ".txt")))
             for t in sorted((raw / "yarmouk/x/yarmouk/01_col").glob("*.tiff"))]
    seen = 0
    with Pool(a.workers) as pool:
        for got, n in pool.imap_unordered(yarmouk_page, [p for p in pages if pathlib.Path(p[1]).exists()]):
            rows += got; seen += n
    with open(out / "labels.jsonl", "w", encoding="utf-8") as f:
        for rid, im, text, lang, dt, doc, lic, src, truth in rows:
            im.save(out / "img" / f"{rid}.png", compress_level=3)
            f.write(json.dumps({"id": rid, "w": im.width, "text": text, "kind": "real_scan", "lang": lang, "doc_type": dt,
                                "doc_id": doc, "licence": lic, "source": src, "truth": truth, "split": "realscan"},
                               ensure_ascii=False) + "\n")
    n_ar = sum(r[3] == "ar" for r in rows)
    print(json.dumps({"lines": len(rows), "cord_en": len(rows) - n_ar, "yarmouk_ar": n_ar,
                      "yarmouk_detected": seen, "yarmouk_coverage": round(n_ar / max(1, seen), 4)}))


if __name__ == "__main__":
    main()
