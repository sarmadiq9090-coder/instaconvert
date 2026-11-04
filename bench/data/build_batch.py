"""Build one training/gate batch: synthetic Phase-1 documents + self-labelled real text-layer PDFs.

usage:
  python -I bench/data/build_batch.py --out /home/user/ic-data/batch-001 \
      --fonts /home/user/ic-data/fonts --corpus /home/user/ic-data/corpus \
      --names /home/user/ic-data/raw/wikidata --sources bench/data/sources/real-pdfs.json \
      --raw /home/user/ic-data/raw --synthetic 1000 --real-pages 8 --workers 3

Output (see bench/data/README.md for the full format):
  OUT/manifest.jsonl          one record per DOCUMENT (source URL, licence, sha256, split, lang, doc_type, fonts)
  OUT/manifest-summary.json   counts per split/lang/doc_type, font split, disjointness checks
  OUT/pages/<split>/*.jpg     degraded page images
  OUT/labels/pages-<split>.jsonl   page labels: lines (+words), blocks, tables (cells), all boxes in page pixels
  OUT/lines/<split>/*.jpg     line crops
  OUT/labels/lines-<split>.jsonl   line labels (logical text, visual text, lang, doc_type, font, degradations)
  OUT/labels/rec-<split>.txt       PaddleOCR rec list: "<relpath>\\t<logical text>"
  OUT/labels/rec-<split>.visual.txt same with display-order text
"""
import argparse, hashlib, json, multiprocessing as mp, pathlib, random, re, sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import degrade as D
import textlib as T

PHASE1_TYPES = ["statement", "invoice", "letter", "memo"]
LANGS = ["ar", "en", "mixed"]
LANG_W = [0.42, 0.42, 0.16]           # Arabic and English equal, mixed as a bonus
MAX_LINES_PER_PAGE = 25


def page_lang(lines):
    lines = [l for l in lines if l.get("text") and re.search(r"[A-Za-z\u0600-\u06FF]", l["text"])]  # ignore digits-only lines
    ar = sum(1 for l in lines if l.get("text") and l["lang"] == "ar")
    en = sum(1 for l in lines if l.get("text") and l["lang"] == "en")
    mx = sum(1 for l in lines if l.get("text") and l["lang"] == "mixed")
    n = max(1, ar + en + mx)
    if mx / n >= 0.1 or (ar / n >= 0.15 and en / n >= 0.15):
        return "mixed"
    return "ar" if ar >= en else "en"


def tx_page(lab, H):
    """Apply homography H to every box of a page label (adds `quad`, replaces `bbox`)."""
    def t(o):
        if o.get("bbox"):
            o["quad"], o["bbox"] = D.transform_box(H, o["bbox"])
    for l in lab["lines"]:
        t(l)
        for w in l.get("words", []):
            t(w)
    for b in lab["blocks"]:
        t(b)
    for tb in lab["tables"]:
        t(tb)
        for c in tb["cells"]:
            t(c)
            if c.get("text_bbox"):
                c["text_quad"], c["text_bbox"] = D.transform_box(H, c["text_bbox"])
    return lab


def disk_ok(path, min_free_gb):
    import shutil
    return shutil.disk_usage(path).free / 1e9 >= min_free_gb


def intrudes(crop, other, tol=0.03):
    """True if more than `tol` of `other` box lies inside `crop`."""
    ix = min(crop[2], other[2]) - max(crop[0], other[0]); iy = min(crop[3], other[3]) - max(crop[1], other[1])
    if ix <= 0 or iy <= 0:
        return False
    area = max(1e-6, (other[2] - other[0]) * (other[3] - other[1]))
    return ix * iy / area > tol


def emit_page(out, split, page_id, img, lab, rng, meta):
    """Degrade, save page + line crops; return (page_record, line_records)."""
    img2, H, ops = D.degrade(img, rng, "mixed")
    lab = tx_page(lab, H)
    pdir = out / "pages" / split; pdir.mkdir(parents=True, exist_ok=True)
    ppath = pdir / f"{page_id}.jpg"
    img2.save(ppath, quality=85)
    plang = page_lang(lab["lines"])
    for l in lab["lines"]:
        if l.get("text") and not re.search(r"[A-Za-z؀-ۿ]", l["text"]):
            l["lang"] = plang if plang != "mixed" else "ar"     # digits-only lines take the page language
    rec = {"page_id": page_id, "image": str(ppath.relative_to(out)), "width": img2.width, "height": img2.height,
           "split": split, "lang": plang, "degrade": ops, **meta, **{k: v for k, v in lab.items() if k not in ("width", "height")}}
    ldir = out / "lines" / split; ldir.mkdir(parents=True, exist_ok=True)
    cand = [i for i, l in enumerate(lab["lines"]) if l.get("text") and not l.get("ignore")]
    rng.shuffle(cand)
    lines = []
    for i in sorted(cand[:MAX_LINES_PER_PAGE]):
        l = lab["lines"][i]
        x0, y0, x1, y1 = l["bbox"]
        h = y1 - y0
        if h < 8 or x1 - x0 < 4:
            continue
        if not re.search(r"[0-9A-Za-z\u0600-\u06FF\u0660-\u0669]", l["text"]):
            continue                                   # bullets, rules, lone punctuation
        box = None
        for px, py in ((rng.uniform(0.05, 0.25) * h, rng.uniform(0.02, 0.12) * h), (0.03 * h, 0.0)):
            b = (max(0, int(x0 - px)), max(0, int(y0 - py)), min(img2.width, int(x1 + px + 1)), min(img2.height, int(y1 + py + 1)))
            if not any(intrudes(b, o["bbox"]) for j, o in enumerate(lab["lines"]) if j != i and o.get("bbox")):
                box = b; break
        if box is None or box[2] - box[0] < 4 or box[3] - box[1] < 6:
            continue                                   # another line's ink would be in the crop: label could not match
        lid = f"{page_id}-l{i:03d}"
        lp = ldir / f"{lid}.jpg"
        crop = img2.crop(box)
        (crop.convert("L") if rng.random() < 0.5 else crop).save(lp, quality=90)
        lines.append({"id": lid, "image": str(lp.relative_to(out)), "text": l["text"], "text_visual": l["text_visual"],
                      "lang": l["lang"], "doc_type": meta["doc_type"], "doc_id": meta["doc_id"], "page_id": page_id,
                      "split": split, "font": l.get("font"), "size_px": l.get("size_px"), "block": l.get("block"),
                      "dpi": lab.get("dpi"), "degrade": ops, "source": meta["source"], "licence": meta["licence"],
                      "tashkeel": lab.get("tashkeel", "kept"), "crop_box": list(box)})
    return rec, lines


# ---------------- synthetic ----------------
_RES = {}


def synth_job(args):
    i, seed, doc_type, lang, split, dpi, a = args
    import synth_docs as S
    if split not in _RES:
        _RES[split] = S.Res(a["fonts"], a["corpus"], a["names"], split)
    out = pathlib.Path(a["out"])
    pages, meta = S.make(doc_type, lang, seed, _RES[split], dpi)
    doc_id = f"synth-{doc_type}-{lang}-{seed}"
    rng = random.Random(seed ^ 0x5EED)
    page_recs, line_recs, fonts = [], [], set()
    for pi, P in enumerate(pages):
        lab = P.export(); fonts |= P.fontinfo
        lab["dpi"] = dpi
        m = {"doc_id": doc_id, "doc_type": doc_type, "source": "synthetic", "licence": "generated (InstaConvert bench, MIT)",
             "ar_digits": meta["ar_digits"]}
        r, ls = emit_page(out, split, f"{doc_id}-p{pi}", P.img, lab, rng, m)
        page_recs.append(r); line_recs += ls
    corpus_lic = sorted(set(meta["corpus_licences"]))
    doc = {"doc_id": doc_id, "kind": "synthetic", "source_url": None, "licence": "generated",
           "content_licences": corpus_lic + ["CC0-1.0 (Wikidata names/cities)"] , "corpus_docs": meta["corpus_docs"],
           "sha256": hashlib.sha256(json.dumps([p["lines"] for p in page_recs], ensure_ascii=False).encode()).hexdigest(),
           "split": split, "lang": lang, "doc_type": doc_type, "phase": 1, "pages": len(page_recs),
           "fonts": sorted(fonts), "font_licences": "OFL-1.1/Apache-2.0 (fonts.json)", "ar_digits": meta["ar_digits"], "seed": seed}
    return doc, page_recs, line_recs


# ---------------- real PDFs ----------------
def font_family(name):
    n = re.sub(r"^[A-Z]{6}\+", "", name)
    n = re.split(r"[-,]", n)[0]
    n = re.sub(r"(MT|PS|PSMT|Std|Pro|LT|OT)$", "", n)
    n = re.sub(r"(Bold|Italic|Regular|Light|Medium|Semibold|Black|Heavy|Book|Roman|Oblique)+$", "", n)
    return n.lower().strip()


def doc_fonts(pdf_path):
    """Font families used anywhere in the PDF (all pages' /Font resources, via pypdf)."""
    from pypdf import PdfReader
    fams = set()
    try:
        r = PdfReader(pdf_path)
        for pg in r.pages:
            res = pg.get("/Resources")
            res = res.get_object() if res is not None else None
            fd = res.get("/Font") if res is not None else None
            if fd is None:
                continue
            for ref in fd.get_object().values():
                bf = ref.get_object().get("/BaseFont")
                if bf:
                    fams.add(font_family(str(bf).lstrip("/")))
    except Exception:
        return None
    return fams - {""}


def real_job(args):
    src, pdf_path, sha, n_pages, seed, lex_path, split, out, delete_raw = args
    import pdf_labels as PL
    global _LEX
    if "_LEX" not in globals():
        _LEX = PL.load_lexicon(lex_path)
    rng = random.Random(seed)
    try:
        pages, stats = PL.extract(pdf_path, n_pages, rng, _LEX, dpi_choices=(110, 150, 150, 200, 200, 250))
    except Exception as e:
        return src, sha, split, [], [], {"error": repr(e)}
    finally:
        if delete_raw:                       # disk is shared and small: URL + sha256 in the manifest re-fetch it
            pathlib.Path(pdf_path).unlink(missing_ok=True)
    prs, lrs = [], []
    for p in pages:
        img = p.pop("image")
        lab = {"lines": p["lines"], "blocks": p["blocks"], "tables": p["tables"], "dpi": p["dpi"],
               "tashkeel": p.get("tashkeel", "kept"), "complete": p.get("complete"), "fonts": p["fonts"],
               "source_page_index": p["page_index"]}
        m = {"doc_id": src["id"], "doc_type": src["doc_type"], "source": src["url"], "licence": src["licence"]}
        r, ls = emit_page(pathlib.Path(out), split, f"{src['id']}-p{p['page_index']}", img, lab, rng, m)
        prs.append(r); lrs += ls
    return src, sha, split, prs, lrs, stats


def main():
    ap = argparse.ArgumentParser()
    for k in ("out", "fonts", "corpus", "names", "sources", "raw"):
        ap.add_argument(f"--{k}", required=True)
    ap.add_argument("--synthetic", type=int, default=1000)
    ap.add_argument("--real-pages", type=int, default=8, help="max pages kept per real PDF")
    ap.add_argument("--seed", type=int, default=2026_11_04)
    ap.add_argument("--workers", type=int, default=3)
    ap.add_argument("--gate-every", type=int, default=10)
    ap.add_argument("--delete-raw", action="store_true", help="delete each source PDF after extraction")
    ap.add_argument("--min-free-gb", type=float, default=2.0, help="stop adding data when the shared disk has less free space")
    a = ap.parse_args()
    out = pathlib.Path(a.out); (out / "labels").mkdir(parents=True, exist_ok=True)
    import synth_docs as S
    rng = random.Random(a.seed)
    docs = []
    files = {}
    def fh(name):
        if name not in files:
            files[name] = open(out / "labels" / name, "a", encoding="utf-8")
        return files[name]

    def write(doc, pages, lines):
        docs.append(doc)
        for p in pages:
            fh(f"pages-{p['split']}.jsonl").write(json.dumps(p, ensure_ascii=False) + "\n")
        for l in lines:
            fh(f"lines-{l['split']}.jsonl").write(json.dumps(l, ensure_ascii=False) + "\n")
            fh(f"rec-{l['split']}.txt").write(f"{l['image']}\t{l['text']}\n")
            fh(f"rec-{l['split']}.visual.txt").write(f"{l['image']}\t{l['text_visual']}\n")

    # --- synthetic jobs
    jobs = []
    for i in range(a.synthetic):
        doc_type = PHASE1_TYPES[i % len(PHASE1_TYPES)]
        lang = rng.choices(LANGS, LANG_W)[0]
        seed = a.seed * 10000 + i
        split = S.split_of(f"synth:{seed}", a.gate_every)
        dpi = rng.choice([100, 150, 150, 200, 200, 250])
        jobs.append((i, seed, doc_type, lang, split, dpi, {"fonts": a.fonts, "corpus": a.corpus, "names": a.names, "out": a.out}))
    with mp.Pool(a.workers) as pool:
        for n, (doc, pages, lines) in enumerate(pool.imap_unordered(synth_job, jobs, chunksize=4)):
            write(doc, pages, lines)
            if n % 100 == 0:
                print("synthetic", n, file=sys.stderr, flush=True)
            if n % 20 == 0 and not disk_ok(out, a.min_free_gb):
                print("disk nearly full: stopping synthetic generation", file=sys.stderr, flush=True)
                pool.terminate(); break

    # --- real PDFs
    srcs = json.load(open(a.sources, encoding="utf-8"))
    fetched = json.loads((pathlib.Path(a.raw) / "pdf" / "fetched.json").read_text())
    avail = [s for s in srcs if s["id"] in fetched]
    with mp.Pool(a.workers) as pool:
        fam = dict(zip([s["id"] for s in avail],
                       pool.map(doc_fonts, [str(pathlib.Path(a.raw) / "pdf" / f"{s['id']}.pdf") for s in avail])))
    fam = {k: v for k, v in fam.items() if v is not None}
    # font-disjoint split for real docs: connected components over shared font families
    parent = {d: d for d in fam}
    def find(x):
        while parent[x] != x:
            parent[x] = parent[parent[x]]; x = parent[x]
        return x
    owner = {}
    for d, fs in fam.items():
        for f in fs:
            if f in owner:
                parent[find(d)] = find(owner[f])
            else:
                owner[f] = d
    comps = {}
    for d in fam:
        comps.setdefault(find(d), []).append(d)
    comp_list = sorted(comps.values(), key=lambda c: (len(c), sorted(c)))
    total = len(fam); gate_docs = set()
    for c in comp_list:                       # smallest components first, until ~1/gate_every of docs
        if len(gate_docs) + len(c) <= max(1, total // a.gate_every) and len(c) < total:
            gate_docs |= set(c)
    print("real docs", total, "font components", len(comp_list), "largest", len(comp_list[-1]) if comp_list else 0,
          "gate docs", len(gate_docs), file=sys.stderr, flush=True)
    rjobs = []
    for s in avail:
        if s["id"] not in fam:
            continue
        rjobs.append((s, str(pathlib.Path(a.raw) / "pdf" / f"{s['id']}.pdf"), fetched[s["id"]]["sha256"], s.get("max_pages", a.real_pages),
                      a.seed ^ int(hashlib.sha256(s["id"].encode()).hexdigest()[:8], 16), str(pathlib.Path(a.corpus) / "lexicon-ar.txt"),
                      "gate" if s["id"] in gate_docs else "train", a.out, a.delete_raw))
    real_stats = {}
    with mp.Pool(a.workers) as pool:
        for n, (src, sha, split, prs, lrs, stats) in enumerate(pool.imap_unordered(real_job, rjobs)):
            real_stats[src["id"]] = stats
            print("real", n, src["id"], stats.get("pages_kept", stats), file=sys.stderr, flush=True)
            if not disk_ok(out, a.min_free_gb):
                print("disk nearly full: stopping real-PDF extraction", file=sys.stderr, flush=True)
                pool.terminate(); break
            if not prs:
                continue
            langs = {pr["lang"] for pr in prs}
            doc = {"doc_id": src["id"], "kind": "real-pdf", "source_url": src["url"], "landing": src.get("item"),
                   "title": src["title"], "publisher": src["publisher"], "licence": src["licence"], "licence_url": src["licence_url"],
                   "sha256": sha, "split": split, "lang": src["lang"] if len(langs) == 1 else "mixed", "doc_type": src["doc_type"],
                   "phase": src["phase"], "pages": len(prs), "fonts": sorted(fam.get(src["id"], [])), "notes": src.get("notes", ""),
                   "extract_stats": stats}
            write(doc, prs, lrs)
    for f in files.values():
        f.close()
    with open(out / "manifest.jsonl", "w", encoding="utf-8") as f:
        for d in docs:
            f.write(json.dumps(d, ensure_ascii=False) + "\n")
    summary(out, docs, a, real_stats, len(comp_list))


def summary(out, docs, a, real_stats, n_comp):
    import fonts as F
    from collections import Counter
    pages = {s: [json.loads(l) for l in open(out / "labels" / f"pages-{s}.jsonl", encoding="utf-8")] for s in ("train", "gate")
             if (out / "labels" / f"pages-{s}.jsonl").exists()}
    lines = {s: [json.loads(l) for l in open(out / "labels" / f"lines-{s}.jsonl", encoding="utf-8")] for s in ("train", "gate")
             if (out / "labels" / f"lines-{s}.jsonl").exists()}
    split_docs = {s: {d["doc_id"] for d in docs if d["split"] == s} for s in ("train", "gate")}
    split_fonts = {s: set().union(*[set(d["fonts"]) for d in docs if d["split"] == s and d["kind"] == "synthetic"] or [set()]) for s in ("train", "gate")}
    real_fonts = {s: set().union(*[set(d["fonts"]) for d in docs if d["split"] == s and d["kind"] == "real-pdf"] or [set()]) for s in ("train", "gate")}
    corpus = {s: set().union(*[set(d.get("corpus_docs", [])) for d in docs if d["split"] == s] or [set()]) for s in ("train", "gate")}
    sha = {s: {d["sha256"] for d in docs if d["split"] == s} for s in ("train", "gate")}
    checks = {"doc_overlap": len(split_docs["train"] & split_docs["gate"]),
              "sha256_overlap": len(sha["train"] & sha["gate"]),
              "synthetic_font_overlap": sorted(split_fonts["train"] & split_fonts["gate"]),
              "real_font_family_overlap": sorted(real_fonts["train"] & real_fonts["gate"]),
              "corpus_doc_overlap": len(corpus["train"] & corpus["gate"])}
    s = {"batch": out.name, "seed": a.seed, "phase": 1, "documents": Counter(f"{d['split']}/{d['kind']}" for d in docs),
         "pages": {k: len(v) for k, v in pages.items()}, "lines": {k: len(v) for k, v in lines.items()},
         "pages_by_lang": {k: Counter(p["lang"] for p in v) for k, v in pages.items()},
         "pages_by_doc_type": {k: Counter(p["doc_type"] for p in v) for k, v in pages.items()},
         "lines_by_lang": {k: Counter(l["lang"] for l in v) for k, v in lines.items()},
         "lines_ar_digits": {k: sum(1 for l in v if re.search(r"[٠-٩]", l["text"])) for k, v in lines.items()},
         "tables": {k: sum(len(p["tables"]) for p in v) for k, v in pages.items()},
         "font_split": {sp: sorted({r["family"] for r in F.load(a.fonts, split=sp)}) for sp in ("train", "gate")},
         "real_font_components": n_comp, "disjointness": checks,
         "real_extract_stats": real_stats}
    (out / "manifest-summary.json").write_text(json.dumps(s, ensure_ascii=False, indent=1))
    print(json.dumps({k: s[k] for k in ("documents", "pages", "lines", "pages_by_lang", "pages_by_doc_type", "disjointness")}, ensure_ascii=False, indent=1))


if __name__ == "__main__":
    main()
