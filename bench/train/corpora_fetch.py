"""Arm C (ARM_C.md): fetch the approved vocabulary sources (manager ruling 2026-11-10 11:35 UTC) into
RAW/<source>/ and write RAW/fetched.json (url, retrieval date, sha256, licence). Untrusted downloads are
only stored here; corpora_build.py reads them as data. Wikidata: labels only (CC0), queried live;
the query text and the retrieval time are the pin.

usage: python -I bench/train/corpora_fetch.py RAW_DIR [--only wikidata,geonames,...]
"""
import argparse, datetime, hashlib, json, pathlib, time, urllib.parse, urllib.request

UA = {"User-Agent": "InstaConvert-corpus-builder/0.1 (open-source OCR training data; contact via the project repo)"}
FILES = {
    "tatoeba": ("https://downloads.tatoeba.org/exports/sentences_CC0.tar.bz2", "CC0-1.0"),
    "commonvoice": ("https://raw.githubusercontent.com/common-voice/common-voice/release-v1.130.0/server/data/ar/sentence-collector.txt", "CC0-1.0"),
}
CLDR = ["cldr-localenames-full", "cldr-dates-full", "cldr-numbers-full", "cldr-units-full"]
GEONAMES = ["IQ", "SA", "AE", "KW", "QA", "BH", "OM", "JO", "SY", "LB", "EG", "YE"]  # CC BY 4.0
# Wikidata classes (P31 = instance of), labels in ar AND en; names: given/family names with an ar label
WD = {
    "occupation": "Q28640", "disease": "Q12136", "medication": "Q12140", "chemical_element": "Q11344",
    "unit": "Q47574", "food": "Q2095", "academic_discipline": "Q11862829", "tool": "Q39546",
    "building_material": "Q206615", "currency": "Q8142", "university": "Q3918", "hospital": "Q16917",
    "city": "Q515", "male_given_name": "Q12308941", "female_given_name": "Q11879590", "family_name": "Q101352",
}


def get(url, dst):
    with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=600) as r:
        dst.write_bytes(r.read())
    return hashlib.sha256(dst.read_bytes()).hexdigest()


def wikidata(name, q, out):
    """A timed-out query returns HTTP 200 with a Java stack trace: parse the result, retry with smaller limits."""
    names = name.endswith("_name")
    for limit in ((3000, 1500, 800) if names else (20000, 8000, 3000)):
        sparql = (f'SELECT ?item ?ar ' + ('' if names else '?en ') + f'WHERE {{ ?item wdt:P31 wd:{q} . ?item rdfs:label ?ar FILTER(LANG(?ar)="ar") . '
                  + ('}' if names else '?item rdfs:label ?en FILTER(LANG(?en)="en") }') + f" LIMIT {limit}")
        url = "https://query.wikidata.org/sparql?" + urllib.parse.urlencode({"query": sparql, "format": "json"})
        try:
            sha = get(url, out)
            json.loads(out.read_text(encoding="utf-8"))
            return sparql, sha
        except (ValueError, OSError) as e:
            print(name, "limit", limit, "failed:", repr(e)[:80], flush=True); time.sleep(10)
    out.unlink(missing_ok=True)
    return None, None


def main():
    ap = argparse.ArgumentParser(); ap.add_argument("raw"); ap.add_argument("--only", default="")
    a = ap.parse_args()
    raw = pathlib.Path(a.raw); only = set(filter(None, a.only.split(",")))
    recp = raw / "fetched.json"
    rec = json.loads(recp.read_text()) if recp.exists() else {}
    now = lambda: datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
    want = lambda k: not only or k in only
    for k, (url, lic) in FILES.items():
        if want(k):
            d = raw / k; d.mkdir(parents=True, exist_ok=True); f = d / url.rsplit("/", 1)[1]
            rec[f"{k}/{f.name}"] = {"url": url, "licence": lic, "sha256": get(url, f), "retrieved": now()}
    if want("cldr"):
        d = raw / "cldr"; d.mkdir(parents=True, exist_ok=True)
        for p in CLDR:
            v = json.load(urllib.request.urlopen(urllib.request.Request(f"https://registry.npmjs.org/{p}/latest", headers=UA)))["version"]
            url = f"https://registry.npmjs.org/{p}/-/{p}-{v}.tgz"
            rec[f"cldr/{p}-{v}.tgz"] = {"url": url, "licence": "Unicode-3.0", "sha256": get(url, d / f"{p}-{v}.tgz"), "retrieved": now()}
    if want("geonames"):
        d = raw / "geonames"; d.mkdir(parents=True, exist_ok=True)
        for c in GEONAMES:
            url = f"https://download.geonames.org/export/dump/alternatenames/{c}.zip"
            rec[f"geonames/{c}.zip"] = {"url": url, "licence": "CC-BY-4.0 (GeoNames, geonames.org)", "sha256": get(url, d / f"{c}.zip"), "retrieved": now()}
    if want("wikidata"):
        d = raw / "wikidata"; d.mkdir(parents=True, exist_ok=True)
        for name, q in WD.items():
            sparql, sha = wikidata(name, q, d / f"{name}.json")
            if sha:
                rec[f"wikidata/{name}.json"] = {"url": "https://query.wikidata.org/sparql", "query": sparql, "licence": "CC0-1.0", "sha256": sha, "retrieved": now()}
            else:
                rec.pop(f"wikidata/{name}.json", None)
            recp.write_text(json.dumps(rec, ensure_ascii=False, indent=1))  # saved after every file
            time.sleep(2)  # be polite to the public endpoint
    recp.write_text(json.dumps(rec, ensure_ascii=False, indent=1))
    print(len(rec), "files recorded in", recp)


if __name__ == "__main__":
    main()
