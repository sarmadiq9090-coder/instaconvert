"""Openly licensed running text for rendering (Arabic + English), one JSONL per language.

usage: python -I bench/data/corpus.py RAW_DIR OUT_DIR

Sources (see bench/data/SOURCES.md for licences):
  wikinews  ar/en Wikinews dumps. ONLY pages whose latest revision predates the licence switch
            (ar: 2024-08-21, en: 2024-12-16), so every byte is CC BY 2.5. Attribution: "Wikinews
            contributors", page title + URL kept per record.
  tatoeba   CC BY 2.0 FR sentences (ara, eng). Attribution: Tatoeba contributors, sentence id kept.

Each record: {"doc": "<source>:<id>", "lang", "text", "title", "url", "licence", "source"}.
`doc` is the unit the manifest splits on (an article, or a block of 200 Tatoeba ids), so the gate
never sees text from a training document.
"""
import bz2, json, pathlib, re, sys, unicodedata, xml.etree.ElementTree as ET

CUTOFF = {"ar": "2024-08-21", "en": "2024-12-16"}
AR = re.compile(r"[؀-ۿ]")


def clean_wikitext(t):
    t = re.sub(r"<!--.*?-->", " ", t, flags=re.S)
    t = re.sub(r"<ref[^>]*/>|<ref.*?</ref>", " ", t, flags=re.S)
    for _ in range(3):
        t = re.sub(r"\{\{[^{}]*\}\}", " ", t)
    t = re.sub(r"\{\|.*?\|\}", " ", t, flags=re.S)                      # tables
    t = re.sub(r"\[\[(?:[^\]|]*:)[^\]]*\]\]", " ", t)                   # File:/Category: links
    t = re.sub(r"\[\[[^\]|]*\|([^\]]*)\]\]", r"\1", t)
    t = re.sub(r"\[\[([^\]]*)\]\]", r"\1", t)
    t = re.sub(r"\[https?://\S+ ([^\]]*)\]", r"\1", t)
    t = re.sub(r"https?://\S+", " ", t)
    t = re.sub(r"<[^>]+>", " ", t)
    t = re.sub(r"'{2,}", "", t)
    paras = []
    for line in t.split("\n"):
        line = line.strip()
        if not line or line[0] in "=*#:;|!{}" or line.startswith("__"):
            continue
        line = re.sub(r"\s+", " ", line)
        if len(line) >= 30:
            paras.append(line)
    return paras


def norm(s):
    s = unicodedata.normalize("NFC", s)
    return "".join(c for c in s if unicodedata.category(c) not in ("Cc", "Cf") or c in "‌")


def wikinews(path, lang, out):
    ns = None; n = 0
    for _, el in ET.iterparse(bz2.open(path), events=("end",)):
        tag = el.tag.split("}")[-1]
        if ns is None and "}" in el.tag:
            ns = el.tag.split("}")[0] + "}"
        if tag != "page":
            continue
        if el.findtext(f"{ns}ns") != "0" or el.find(f"{ns}redirect") is not None:
            el.clear(); continue
        rev = el.find(f"{ns}revision")
        ts = rev.findtext(f"{ns}timestamp") or ""
        if ts[:10] >= CUTOFF[lang]:
            el.clear(); continue
        pid, title = el.findtext(f"{ns}id"), el.findtext(f"{ns}title")
        paras = [norm(p) for p in clean_wikitext(rev.findtext(f"{ns}text") or "")]
        if lang == "ar":
            paras = [p for p in paras if len(AR.findall(p)) > 0.5 * len(p.replace(" ", ""))]
        if paras:
            out.write(json.dumps({"doc": f"wikinews-{lang}:{pid}", "lang": lang, "source": f"wikinews-{lang}",
                                  "title": title, "url": f"https://{lang}.wikinews.org/wiki?curid={pid}",
                                  "licence": "CC-BY-2.5", "revision": ts, "text": "\n".join(paras)},
                                 ensure_ascii=False) + "\n"); n += 1
        el.clear()
    return n


def tatoeba(path, lang, out, block=200):
    groups = {}
    for line in bz2.open(path, "rt", encoding="utf-8"):
        sid, _, txt = line.rstrip("\n").split("\t", 2)
        groups.setdefault(int(sid) // block, []).append(norm(txt))
    for g, sents in groups.items():
        out.write(json.dumps({"doc": f"tatoeba-{lang}:{g}", "lang": lang, "source": f"tatoeba-{lang}",
                              "title": f"ids {g*block}-{g*block+block-1}", "url": "https://tatoeba.org/",
                              "licence": "CC-BY-2.0-FR", "text": "\n".join(sents)}, ensure_ascii=False) + "\n")
    return len(groups)


def main(raw, out):
    raw, out = pathlib.Path(raw), pathlib.Path(out); out.mkdir(parents=True, exist_ok=True)
    for lang, code in (("ar", "ara"), ("en", "eng")):
        with open(out / f"corpus-{lang}.jsonl", "w", encoding="utf-8") as f:
            n1 = wikinews(raw / "wikinews" / f"{lang}wikinews-latest-pages-articles.xml.bz2", lang, f)
            tp = raw / "tatoeba" / f"{code}_sentences.tsv.bz2"
            n2 = tatoeba(tp, lang, f) if tp.exists() else 0   # optional; not used by synth_docs
        print(lang, "wikinews docs", n1, "tatoeba blocks", n2)
    lexicon(raw, out)


def lexicon(raw, out, min_count=2):
    """Arabic word list used ONLY as a filter for text-layer checks (pdf_labels.py)."""
    from collections import Counter
    cnt = Counter()
    for line in open(out / "corpus-ar.jsonl", encoding="utf-8"):
        cnt.update(re.findall(r"[\u0621-\u064A]+", json.loads(line)["text"]))
    words = {w for w, c in cnt.items() if c >= min_count}
    fw = raw / "freqwords" / "ar_50k.txt"
    if fw.exists():
        words |= {l.split()[0] for l in open(fw, encoding="utf-8") if l.strip()}
    (out / "lexicon-ar.txt").write_text("\n".join(sorted(words)), encoding="utf-8")
    print("lexicon", len(words))


if __name__ == "__main__":
    if len(sys.argv) > 3 and sys.argv[3] == "--lexicon-only":
        lexicon(pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]))
    else:
        main(*sys.argv[1:3])
