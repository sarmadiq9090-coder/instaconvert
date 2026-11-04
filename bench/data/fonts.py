"""Fetch the OFL/Apache rendering fonts and assign each family to a split.

usage: python -I bench/data/fonts.py FONT_DIR            # download + write FONT_DIR/fonts.json
       python -I bench/data/fonts.py FONT_DIR --check    # verify sha256 of what is there

Fonts come only from the google/fonts repository (each family's METADATA.pb names its licence
and files). Only OFL and Apache-2.0 families are accepted (owner allowlist). Fonts are used to
RENDER training images; they are never shipped in the app.

Split rule (held-out gate): a family is either `train` or `gate`, never both. The gate families
below are chosen once and must not change between batches, otherwise the gate stops being
held out. Real-PDF fonts are handled separately in manifest.py (by document font names).
"""
import argparse, hashlib, json, pathlib, re, sys, urllib.request

RAW = "https://raw.githubusercontent.com/google/fonts/main"
UA = {"User-Agent": "InstaConvert-data-curator/0.1 (open-source OCR training data)"}

# family dir -> (scripts, split). scripts: "ar" (Arabic + usually Latin), "en" (Latin only).
FAMILIES = {
    # Arabic, train
    "amiri": ("ar", "train"), "notonaskharabic": ("ar", "train"), "notosansarabic": ("ar", "train"),
    "notokufiarabic": ("ar", "train"), "cairo": ("ar", "train"), "tajawal": ("ar", "train"),
    "ibmplexsansarabic": ("ar", "train"), "lateef": ("ar", "train"), "harmattan": ("ar", "train"),
    "vazirmatn": ("ar", "train"), "elmessiri": ("ar", "train"), "changa": ("ar", "train"),
    "alexandria": ("ar", "train"), "rubik": ("ar", "train"), "kufam": ("ar", "train"),
    "baloobhaijaan2": ("ar", "train"), "mada": ("ar", "train"), "zain": ("ar", "train"),
    # Arabic, held out for the gate
    "scheherazadenew": ("ar", "gate"), "readexpro": ("ar", "gate"), "almarai": ("ar", "gate"),
    "markazitext": ("ar", "gate"), "reemkufi": ("ar", "gate"),
    # Latin, train (incl. metric clones of Arial/Times/Courier/Calibri/Cambria)
    "arimo": ("en", "train"), "tinos": ("en", "train"), "cousine": ("en", "train"),
    "carlito": ("en", "train"), "caladea": ("en", "train"), "opensans": ("en", "train"),
    "lato": ("en", "train"), "roboto": ("en", "train"), "notosans": ("en", "train"),
    "notoserif": ("en", "train"), "sourceserif4": ("en", "train"), "librebaskerville": ("en", "train"),
    "merriweather": ("en", "train"), "ibmplexsans": ("en", "train"), "ibmplexserif": ("en", "train"),
    "ibmplexmono": ("en", "train"), "inter": ("en", "train"), "courierprime": ("en", "train"),
    "robotomono": ("en", "train"),
    # Latin, held out for the gate
    "ptserif": ("en", "gate"), "ptsans": ("en", "gate"), "worksans": ("en", "gate"),
    "crimsonpro": ("en", "gate"), "firasans": ("en", "gate"),
}
LICENCE_DIRS = {"ofl": ("OFL-1.1", "OFL.txt"), "apache": ("Apache-2.0", "LICENSE.txt")}
MAX_FILES = 4  # regular/bold (+ italic) is enough; variable fonts count as one


def get(url):
    with urllib.request.urlopen(urllib.request.Request(url, headers=UA), timeout=60) as r:
        return r.read()


def pick_files(meta):
    files = re.findall(r'filename: "([^"]+)"', meta)
    styles = re.findall(r'style: "([^"]+)"', meta)
    weights = [int(w) for w in re.findall(r"\bweight: (\d+)", meta)]
    rows = list(zip(files, styles, weights))
    keep = [f for f, s, w in rows if (s == "normal" and w in (400, 700)) or "[" in f]
    keep += [f for f, s, w in rows if s == "italic" and w == 400 and f not in keep]
    return (keep or files)[:MAX_FILES]


def cmap_info(path):
    from fontTools.ttLib import TTFont
    cm = TTFont(path, fontNumber=0, lazy=True).getBestCmap() or {}
    has = lambda lo, hi: all(c in cm for c in range(lo, hi + 1))
    return {"arabic": has(0x0621, 0x063A) and has(0x0641, 0x064A), "latin": has(0x41, 0x5A) and has(0x61, 0x7A),
            "digits": has(0x30, 0x39), "arabic_indic": has(0x0660, 0x0669),
            "eastern_arabic_indic": has(0x06F0, 0x06F9)}


def fetch(out):
    out.mkdir(parents=True, exist_ok=True)
    rows = []
    for fam, (script, split) in FAMILIES.items():
        meta = lic_dir = None
        for d in LICENCE_DIRS:
            try:
                meta = get(f"{RAW}/{d}/{fam}/METADATA.pb").decode(); lic_dir = d; break
            except Exception:
                continue
        if meta is None:
            print(f"skip {fam}: not found", file=sys.stderr); continue
        declared = re.search(r'^license: "([^"]+)"', meta, re.M).group(1)
        if declared not in ("OFL", "APACHE2"):
            print(f"skip {fam}: licence {declared}", file=sys.stderr); continue
        spdx, lic_name = LICENCE_DIRS[lic_dir]
        fdir = out / fam; fdir.mkdir(exist_ok=True)
        try:
            (fdir / lic_name).write_bytes(get(f"{RAW}/{lic_dir}/{fam}/{lic_name}"))
        except Exception:
            pass
        name = re.search(r'^name: "([^"]+)"', meta, re.M).group(1)
        for fn in pick_files(meta):
            url = f"{RAW}/{lic_dir}/{fam}/{urllib.parse.quote(fn)}"
            p = fdir / fn
            if not p.exists():
                p.write_bytes(get(url))
            info = cmap_info(p)
            if script == "ar" and not info["arabic"]:
                continue
            rows.append({"family": name, "dir": fam, "file": str(p.relative_to(out)), "url": url,
                         "licence": spdx, "sha256": hashlib.sha256(p.read_bytes()).hexdigest(),
                         "script": script, "split": split, **info})
        print(f"{fam}: {split} {spdx}", file=sys.stderr)
    (out / "fonts.json").write_text(json.dumps(rows, indent=1))
    return rows


def load(font_dir, split=None, script=None):
    """Fonts from fonts.json, optionally filtered. Paths are absolute."""
    font_dir = pathlib.Path(font_dir)
    rows = json.loads((font_dir / "fonts.json").read_text())
    for r in rows:
        r["path"] = str(font_dir / r["file"])
    return [r for r in rows if (split is None or r["split"] == split) and (script is None or r["script"] == script)]


def check(out):
    bad = 0
    for r in load(out):
        if hashlib.sha256(pathlib.Path(r["path"]).read_bytes()).hexdigest() != r["sha256"]:
            print("sha256 mismatch", r["file"]); bad += 1
    fams = {}
    for r in load(out):
        fams.setdefault(r["family"], set()).add(r["split"])
    for f, s in fams.items():
        if len(s) > 1:
            print("family in both splits", f); bad += 1
    print("ok" if not bad else f"{bad} problems"); return bad


if __name__ == "__main__":
    import urllib.parse  # noqa: F401  (used in fetch)
    ap = argparse.ArgumentParser(); ap.add_argument("out"); ap.add_argument("--check", action="store_true")
    a = ap.parse_args()
    sys.exit(check(pathlib.Path(a.out)) if a.check else (fetch(pathlib.Path(a.out)) and 0))
