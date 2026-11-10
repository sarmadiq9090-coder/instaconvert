"""Arm C: build the training vocabulary from the fetched, approved sources (corpora_fetch.py output).

Writes OUT/vocab.json: {category: [strings]} plus OUT/provenance.json (sources, licences, sha256, counts).
Rules (ARM_C.md, manager ruling 2026-11-10):
  - no digits of any script, no URLs or e-mail addresses, Arabic-script entries must be Arabic letters only
    (plus spaces and light punctuation), English entries ASCII letters only;
  - names: given and family names kept in SEPARATE lists (recombined at random by the generator);
  - every entry that contains a held-out word (content.HELDOUT_*) or a word of the devf_vocab / gateB_vocab
    label files is removed (gate disjointness), and the result is asserted.
Input files are untrusted data: they are only parsed (json, csv, zip), never executed.

usage: python -I bench/train/corpora_build.py RAW_DIR OUT_DIR --sets DATA_V3
"""
import argparse, collections, csv, hashlib, io, json, pathlib, re, sys, tarfile, unicodedata, zipfile

HERE = pathlib.Path(__file__).parent
sys.path.insert(0, str(HERE))
from synth import content as C  # noqa: E402

AR_OK = re.compile(r"^[ء-غف-يٱپچڤگی ،؛:.\-()/]+$")
EN_OK = re.compile(r"^[A-Za-z ,.:;'\-()/&]+$")
DIACRITICS = re.compile(r"[ً-ْٰـ]")


def clean(s, lang, max_words):
    s = unicodedata.normalize("NFC", s).strip()
    s = DIACRITICS.sub("", s) if lang == "ar" else s
    s = re.sub(r"\s*\([^)]*\)\s*$", "", s)  # Wikidata disambiguation suffix, e.g. "جوندي (طعام)"
    s = re.sub(r"\s+", " ", s).strip(" !?؟.,،:;\"'«»")
    if not s or len(s.split()) > max_words or any(ch.isdigit() for ch in s):
        return None
    return s if (AR_OK if lang == "ar" else EN_OK).match(s) else None


def banned_words(sets_dir):
    b = set(C.HELDOUT_AR) | set(C.HELDOUT_EN) | {w.lower() for w in C.HELDOUT_EN}
    for s in ("devf_vocab", "gateB_vocab"):
        p = pathlib.Path(sets_dir) / s / "labels.jsonl"
        if p.exists():
            for line in open(p, encoding="utf-8"):
                for w in json.loads(line)["text"].split():
                    b.add(w); b.add(w.lower())
    return b


def ok_vs(s, banned):
    return not any(w in banned or w.lower() in banned for w in re.split(r"[ /\-()]+", s) if w)


def main():
    ap = argparse.ArgumentParser(); ap.add_argument("raw"); ap.add_argument("out"); ap.add_argument("--sets", required=True)
    a = ap.parse_args()
    raw, out = pathlib.Path(a.raw), pathlib.Path(a.out); out.mkdir(parents=True, exist_ok=True)
    fetched = json.loads((raw / "fetched.json").read_text())
    V = collections.defaultdict(set)
    # everyday sentences
    for line in open(raw / "commonvoice" / "sentence-collector.txt", encoding="utf-8"):
        s = clean(line, "ar", 12)
        if s and len(s.split()) >= 2:
            V["ar_sentence"].add(s)
    with tarfile.open(raw / "tatoeba" / "sentences_CC0.tar.bz2") as t:
        f = t.extractfile("sentences_CC0.csv")
        for row in csv.reader(io.TextIOWrapper(f, encoding="utf-8"), delimiter="\t", quoting=csv.QUOTE_NONE):
            if len(row) >= 3 and row[1] == "eng":
                s = clean(row[2], "en", 12)
                if s and len(s.split()) >= 2:
                    V["en_sentence"].add(s)
    # Wikidata labels (ar/en pairs per category; names in separate lists)
    for f in sorted((raw / "wikidata").glob("*.json")):
        cat = f.stem
        for b in json.loads(f.read_text(encoding="utf-8"))["results"]["bindings"]:
            ar = clean(b["ar"]["value"], "ar", 5) if "ar" in b else None
            en = clean(b["en"]["value"], "en", 5) if "en" in b else None
            if cat.endswith("given_name") or cat == "family_name":
                if ar and len(ar.split()) <= 2:
                    V[f"ar_{cat}"].add(ar)
                if en and len(en.split()) <= 2:
                    V[f"en_{cat}"].add(en)
            elif ar and en:
                V[f"ar_{cat}"].add(ar); V[f"en_{cat}"].add(en)
    # GeoNames Arabic place names
    for z in sorted((raw / "geonames").glob("*.zip")):
        with zipfile.ZipFile(z) as zf:
            for line in io.TextIOWrapper(zf.open(f"{z.stem}.txt"), encoding="utf-8"):
                p = line.rstrip("\n").split("\t")
                if len(p) > 3 and p[2] == "ar":
                    s = clean(p[3], "ar", 4)
                    if s:
                        V["ar_place"].add(s)
    # CLDR: territories, currencies, units (display names), ar and en
    for tgz in sorted((raw / "cldr").glob("*.tgz")):
        with tarfile.open(tgz) as t:
            for m in t.getmembers():
                for lang in ("ar", "en"):
                    if f"/main/{lang}/" not in m.name or not m.name.endswith((
                            "territories.json", "currencies.json", "units.json")):
                        continue
                    d = json.load(t.extractfile(m))["main"][lang]
                    if m.name.endswith("territories.json"):
                        vals = d["localeDisplayNames"]["territories"].values()
                        cat = "territory"
                    elif m.name.endswith("currencies.json"):
                        vals = [v.get("displayName", "") for v in d["numbers"]["currencies"].values()]
                        cat = "currency_name"
                    else:
                        vals = [v.get("displayName", "") for v in d["units"]["long"].values() if isinstance(v, dict)]
                        cat = "unit_name"
                    for v in vals:
                        s = clean(v, lang, 4)
                        if s:
                            V[f"{lang}_{cat}"].add(s)
    banned = banned_words(a.sets)
    final = {k: sorted(s for s in v if ok_vs(s, banned)) for k, v in sorted(V.items())}
    for k, v in final.items():  # gate disjointness, asserted
        assert all(ok_vs(s, banned) for s in v), k
    (out / "vocab.json").write_text(json.dumps(final, ensure_ascii=False, indent=0))
    prov = {"sources": fetched, "counts": {k: len(v) for k, v in final.items()},
            "removed_for_disjointness": {k: len(V[k]) - len(final[k]) for k in final},
            "vocab_sha256": hashlib.sha256((out / "vocab.json").read_bytes()).hexdigest()}
    (out / "provenance.json").write_text(json.dumps(prov, ensure_ascii=False, indent=1))
    print(json.dumps(prov["counts"], ensure_ascii=False)); print("removed", json.dumps(prov["removed_for_disjointness"]))


if __name__ == "__main__":
    main()
