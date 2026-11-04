"""Download the real-PDF sources listed in a sources JSON, verify they are PDFs, record sha256.

usage: python -I bench/data/fetch.py SOURCES.json RAW_DIR [--max-mb 600]

SOURCES.json: [{"id", "url", "licence", "licence_url", "publisher", "title", "lang", "doc_type",
                "phase", "date"}...]   (see sources/real-pdfs.json)
Writes RAW_DIR/pdf/<id>.pdf (one directory of untrusted downloads, nothing executed from it) and
RAW_DIR/pdf/fetched.json with sha256, size and retrieval date per id. Already-fetched files are
re-hashed, not re-downloaded. Anything that is not a PDF is deleted and reported.
"""
import argparse, datetime, hashlib, json, pathlib, sys, time, urllib.request

UA = {"User-Agent": "Mozilla/5.0 (InstaConvert-data-curator/0.1; open-source OCR training data)"}


def main():
    ap = argparse.ArgumentParser(); ap.add_argument("sources"); ap.add_argument("raw"); ap.add_argument("--max-mb", type=float, default=600)
    a = ap.parse_args()
    srcs = json.load(open(a.sources, encoding="utf-8"))
    out = pathlib.Path(a.raw) / "pdf"; out.mkdir(parents=True, exist_ok=True)
    rec_path = out / "fetched.json"
    rec = json.loads(rec_path.read_text()) if rec_path.exists() else {}
    total = sum(r["size"] for r in rec.values())
    for s in srcs:
        p = out / f"{s['id']}.pdf"
        if not p.exists():
            if total / 1e6 > a.max_mb:
                print("budget reached, stop", file=sys.stderr); break
            try:
                with urllib.request.urlopen(urllib.request.Request(s["url"], headers=UA), timeout=180) as r:
                    data = r.read()
            except Exception as e:
                print("FAIL", s["id"], e, file=sys.stderr); continue
            if not data.startswith(b"%PDF"):
                print("NOT PDF", s["id"], file=sys.stderr); continue
            p.write_bytes(data); time.sleep(0.5)
        data = p.read_bytes()
        h = hashlib.sha256(data).hexdigest()
        if s["id"] in rec and rec[s["id"]]["sha256"] != h:     # re-fetched file changed upstream
            print("CHANGED", s["id"], file=sys.stderr)
            total -= rec[s["id"]]["size"]; del rec[s["id"]]
        if s["id"] not in rec:
            rec[s["id"]] = {"sha256": h, "size": len(data),
                            "retrieved": datetime.date.today().isoformat(), "url": s["url"]}
            total += len(data)
        rec_path.write_text(json.dumps(rec, indent=1))
    print(len(rec), "files", round(total / 1e6, 1), "MB")


if __name__ == "__main__":
    main()
