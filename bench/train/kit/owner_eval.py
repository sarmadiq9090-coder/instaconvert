"""InstaConvert local evaluation kit (owner decision 2026-11-13, step 1 only: EVALUATION, no training).

Runs on the owner's Windows PC. Reads one folder of digital PDFs, keeps pages whose text layer passes the
strict trust rules (pdf_labels.py: no OCR layers, bidi check, lexicon filter), crops each text line, reads it
with each model in models/, and compares with the PDF's own text layer.

PRIVACY, by construction:
  - nothing is written except ONE output JSON of aggregate numbers (counts, CER, digit error rates, digit
    confusion counts); no strings from the documents, no file names, no page images, no crops;
  - page renders and crops live in memory only; the temp dir (unused, kept for the rule) is deleted at the end;
  - stdout shows progress counts only; errors are reported by exception TYPE only.

usage (Windows):  run.cmd "C:\\path\\to\\pdf-folder" [out.json]
       (any OS):  python owner_eval.py PDF_DIR OUT.json [--threads 4] [--max-pages 0]
"""
import argparse, collections, difflib, json, os, pathlib, random, sys, tempfile, time

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
H, MAX_RATIO = 48, 33
TASHKEEL = "ًٌٍَُِّْ"
WEST, INDIC = "0123456789", "٠١٢٣٤٥٦٧٨٩"


def normalise(s):
    s = "".join(c for c in s if c != "ـ" and c not in TASHKEEL and c != "ٰ")
    return " ".join(s.split())


def has_arabic(s):
    return any("؀" <= c <= "ۿ" or "ݐ" <= c <= "ݿ" for c in s)


def visual(s):
    from bidi.algorithm import get_display
    return get_display(s, base_dir="R") if has_arabic(s) else s


def crops(page):
    """Line crops whose padded box holds no other line's ink (same rule as bench/train/real_lines.py)."""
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
        if any(b is not ln["bbox"] and max(0, min(c[2], b[2]) - max(c[0], b[0])) * max(0, min(c[3], b[3]) - max(c[1], b[1]))
               > 0.02 * (c[2] - c[0]) * (c[3] - c[1]) for b in boxes):
            continue
        im = img.crop(c); nw = round(im.width * H / im.height)
        if nw > H * MAX_RATIO or nw < 8:
            continue
        text = normalise(ln["text"])
        if text.strip():
            out.append((im.resize((nw, H)), text))
    return out


class Reader:
    def __init__(self, path, threads):
        import onnxruntime as ort
        so = ort.SessionOptions(); so.intra_op_num_threads = threads
        self.s = ort.InferenceSession(str(path), so, providers=["CPUExecutionProvider"])
        self.chars = ["<blank>"] + self.s.get_modelmeta().custom_metadata_map["character"].splitlines() + [" "]
        self.name = self.s.get_inputs()[0].name

    def read(self, ims):
        import numpy as np
        out = [None] * len(ims)
        order = sorted(range(len(ims)), key=lambda i: ims[i].width)
        for k in range(0, len(order), 32):
            idx = order[k:k + 32]
            arr = [np.asarray(ims[i])[:, :, ::-1] for i in idx]
            Wd = max(320, max(a.shape[1] for a in arr))
            x = np.zeros((len(arr), 3, 48, Wd), np.float32)
            for j, a in enumerate(arr):
                x[j, :, :, : a.shape[1]] = (a.astype(np.float32).transpose(2, 0, 1) / 255.0 - 0.5) / 0.5
            pr = self.s.run(None, {self.name: x})[0]
            for j, i in enumerate(idx):
                am = pr[j].argmax(-1); seq, prev = [], -1
                for c in am:
                    c = int(c)
                    if c != prev and c != 0:
                        seq.append(self.chars[c])
                    prev = c
                out[i] = normalise("".join(seq))
        return out


def lev(a, b):
    if len(a) < len(b):
        a, b = b, a
    prev = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        cur = [i]
        for j, y in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (x != y)))
        prev = cur
    return prev[-1]


def new_stats():
    return {"lines": 0, "exact": 0, "chars": 0, "char_errors": 0, "digits_western": 0, "digit_errors_western": 0,
            "digits_indic": 0, "digit_errors_indic": 0, "digits_all": 0, "digit_value_errors": 0, "digit_confusion": collections.Counter(),
            "digit_deleted": collections.Counter(), "digit_inserted": collections.Counter()}


def add(st, truth_vis, pred):
    st["lines"] += 1; st["exact"] += truth_vis == pred
    st["chars"] += len(truth_vis); st["char_errors"] += lev(pred, truth_vis)
    to_w = str.maketrans(INDIC, WEST)  # value-level: ١ and 1 are the same digit
    gv = "".join(c for c in truth_vis if c in WEST + INDIC).translate(to_w)
    if gv:
        st["digits_all"] += len(gv); st["digit_value_errors"] += lev("".join(c for c in pred if c in WEST + INDIC).translate(to_w), gv)
    for name, S in (("western", WEST), ("indic", INDIC)):
        g = "".join(c for c in truth_vis if c in S)
        if not g:
            continue
        p = "".join(c for c in pred if c in WEST + INDIC)
        st[f"digits_{name}"] += len(g); st[f"digit_errors_{name}"] += lev(p, g)
        for op, i1, i2, j1, j2 in difflib.SequenceMatcher(None, g, p, autojunk=False).get_opcodes():
            if op == "replace" and i2 - i1 == j2 - j1:
                for a, b in zip(g[i1:i2], p[j1:j2]):
                    st["digit_confusion"][f"{a}>{b}"] += 1
            elif op in ("replace", "delete"):
                for a in g[i1:i2]:
                    st["digit_deleted"][a] += 1
            if op in ("replace", "insert") and (i2 - i1 != j2 - j1):
                for b in p[j1:j2]:
                    st["digit_inserted"][b] += 1


def summarise(st):
    r = {k: (dict(v) if isinstance(v, collections.Counter) else v) for k, v in st.items()}
    r["exact_rate"] = round(st["exact"] / st["lines"], 4) if st["lines"] else None
    r["cer"] = round(st["char_errors"] / st["chars"], 5) if st["chars"] else None
    r["digit_value_error_rate"] = round(st["digit_value_errors"] / st["digits_all"], 5) if st["digits_all"] else None
    for n in ("western", "indic"):
        r[f"digit_error_rate_{n}"] = round(st[f"digit_errors_{n}"] / st[f"digits_{n}"], 5) if st[f"digits_{n}"] else None
    return r


def selftest():
    """--selftest: imports, the models' metadata and one tiny synthetic read; touches no document."""
    import numpy, onnxruntime, pypdfium2, PIL, bidi  # noqa: F401
    from PIL import Image
    for p in sorted((HERE / "models").glob("*.onnx")):
        r = Reader(p, 1); r.read([Image.new("RGB", (160, 48), "white")])
        print("ok", p.name, len(r.chars), "classes")
    print("selftest ok: numpy", numpy.__version__, "onnxruntime", onnxruntime.__version__, "pypdfium2", getattr(pypdfium2, "__version__", "?"))


def main():
    if sys.argv[1:] == ["--selftest"]:
        return selftest()
    ap = argparse.ArgumentParser(); ap.add_argument("pdf_dir"); ap.add_argument("out")
    ap.add_argument("--threads", type=int, default=4); ap.add_argument("--max-pages", type=int, default=0)
    a = ap.parse_args()
    out = pathlib.Path(a.out)
    if out.suffix.lower() != ".json":
        sys.exit("the output must be a .json file (aggregate numbers only)")
    import pdf_labels as PL
    lex = PL.load_lexicon(str(HERE / "data" / "lexicon-ar.txt"))
    models = {p.stem: Reader(p, a.threads) for p in sorted((HERE / "models").glob("*.onnx"))}
    stats = {m: collections.defaultdict(new_stats) for m in models}
    counts = collections.Counter(); t0 = time.time()
    pdfs = sorted(p for p in pathlib.Path(a.pdf_dir).rglob("*") if p.suffix.lower() == ".pdf")
    with tempfile.TemporaryDirectory(prefix="icx-eval-") as tmp:  # nothing is written to it; removed on exit
        for k, pdf in enumerate(pdfs, 1):
            counts["pdf_files"] += 1
            try:
                pages, st = PL.extract(str(pdf), a.max_pages or 10_000, random.Random(k), lex, dpi_choices=(200,))
            except Exception as e:
                counts[f"pdf_error_{type(e).__name__}"] += 1
                continue
            counts["pages_kept"] += len(pages)
            counts["pages_seen"] += st.get("pages_seen", 0) if isinstance(st, dict) else 0
            for page in pages:
                cs = crops(page)
                if not cs:
                    continue
                ims = [c[0] for c in cs]; truths = [visual(c[1]) for c in cs]
                fam = "numeric_heavy" if sum(any(ch in WEST + INDIC for ch in t) for t in truths) >= 0.5 * len(truths) else "text_heavy"
                counts["lines"] += len(cs)
                for m, rd in models.items():
                    for tv, pv in zip(truths, rd.read(ims)):
                        script = "ar" if has_arabic(tv) else "en"
                        for key in (script, f"{script}/{fam}"):
                            add(stats[m][key], tv, pv)
                del ims, truths, cs
            print(f"[{k}/{len(pdfs)}] pages kept {counts['pages_kept']}, lines {counts['lines']}, {time.time() - t0:.0f}s", flush=True)
    res = {"kit": "instaconvert-eval-kit/1", "models": {m: {k: summarise(v) for k, v in sorted(s.items())} for m, s in stats.items()},
           "counts": dict(counts), "seconds": round(time.time() - t0, 1),
           "seconds_per_100_pages": round(100 * (time.time() - t0) / max(1, counts["pages_seen"]), 1)}
    out.write_text(json.dumps(res, ensure_ascii=False, indent=1), encoding="utf-8")
    ar = {m: res["models"][m].get("ar", {}) for m in models}
    print("تم. الملف يحتوي أرقامًا إجمالية فقط:", out.name)
    for m, r in ar.items():
        print(f"  {m}: أسطر عربية {r.get('lines', 0)}، خطأ الحروف {r.get('cer')}، خطأ الأرقام الهندية {r.get('digit_error_rate_indic')}، الغربية {r.get('digit_error_rate_western')}")


if __name__ == "__main__":
    main()
