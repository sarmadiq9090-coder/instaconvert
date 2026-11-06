"""Font manifest and the train / calib / gate split BY FONT.

Gate fonts are never used for training data or for calibration (thresholds); calib fonts are
used only to choose thresholds. All fonts are OFL-1.1 from github.com/google/fonts (ofl/<dir>),
fetched by fetch_fonts.sh into $IC_FONTS (default /home/user/ic-models/fonts, never committed).

usage: python bench/train/fonts.py            # writes bench/train/fonts.json (sha256 + coverage)
"""
import hashlib, json, os, pathlib, sys

FONT_DIR = pathlib.Path(os.environ.get("IC_FONTS", "/home/user/ic-models/fonts"))
HERE = pathlib.Path(__file__).parent

# family -> (script, style). script: ar = Arabic font (most also carry Latin), en = Latin-only.
FAMILIES = {
    # Arabic
    "Amiri": ("ar", "naskh"), "ScheherazadeNew": ("ar", "naskh"), "NotoNaskhArabic": ("ar", "naskh"),
    "MarkaziText": ("ar", "naskh"), "Lateef": ("ar", "naskh"), "Harmattan": ("ar", "naskh"), "Mirza": ("ar", "naskh"),
    "IBMPlexSansArabic": ("ar", "sans"), "NotoSansArabic": ("ar", "sans"), "Cairo": ("ar", "sans"),
    "Tajawal": ("ar", "sans"), "Almarai": ("ar", "sans"), "ReadexPro": ("ar", "sans"), "Mada": ("ar", "sans"),
    "Alexandria": ("ar", "sans"), "Vazirmatn": ("ar", "sans"), "Rubik": ("ar", "sans"), "Zain": ("ar", "sans"),
    "Beiruti": ("ar", "sans"), "Changa": ("ar", "sans"), "ElMessiri": ("ar", "sans"),
    "NotoKufiArabic": ("ar", "kufi"), "ReemKufi": ("ar", "kufi"), "Kufam": ("ar", "kufi"),
    "ArefRuqaa": ("ar", "ruqaa"),
    "Lalezar": ("ar", "display"), "Rakkas": ("ar", "display"), "Katibeh": ("ar", "display"),
    "Marhey": ("ar", "display"), "BalooBhaijaan2": ("ar", "display"), "PlaypenSansArabic": ("ar", "display"),
    # Latin
    "Tinos": ("en", "serif"), "NotoSerif": ("en", "serif"), "SourceSerif4": ("en", "serif"), "PTSerif": ("en", "serif"),
    "Merriweather": ("en", "serif"), "EBGaramond": ("en", "serif"), "LibreBaskerville": ("en", "serif"),
    "CrimsonPro": ("en", "serif"), "Lora": ("en", "serif"), "Caladea": ("en", "serif"),
    "Arimo": ("en", "sans"), "Carlito": ("en", "sans"), "Roboto": ("en", "sans"), "OpenSans": ("en", "sans"),
    "Lato": ("en", "sans"), "NotoSans": ("en", "sans"), "IBMPlexSans": ("en", "sans"), "Inter": ("en", "sans"),
    "SourceSans3": ("en", "sans"), "Montserrat": ("en", "sans"), "WorkSans": ("en", "sans"), "FiraSans": ("en", "sans"),
    "PTSans": ("en", "sans"), "LibreFranklin": ("en", "sans"),
    "RobotoCondensed": ("en", "condensed"), "IBMPlexSansCondensed": ("en", "condensed"),
    "BarlowCondensed": ("en", "condensed"), "ArchivoNarrow": ("en", "condensed"), "Oswald": ("en", "condensed"),
    "Cousine": ("en", "mono"), "RobotoMono": ("en", "mono"), "SourceCodePro": ("en", "mono"),
    "IBMPlexMono": ("en", "mono"), "CourierPrime": ("en", "mono"), "SpaceMono": ("en", "mono"),
    # rules v3 (2026-11-06): fonts in no other split
    "Ruwudu": ("ar", "naskh"), "Lemonada": ("ar", "display"), "Selawik": ("en", "sans"), "Gelasio": ("en", "serif"),
    "Estedad": ("ar", "sans"), "Sahel": ("ar", "sans"), "AtkinsonHyperlegible": ("en", "sans"), "PublicSans": ("en", "sans"),
}
# Held out. One per major style per language; never in training data or templates.
GATE = {"ScheherazadeNew", "MarkaziText", "IBMPlexSansArabic", "Almarai", "NotoKufiArabic",
        "Tinos", "LibreBaskerville", "Carlito", "IBMPlexSansCondensed", "SourceCodePro"}
CALIB = {"Lateef", "ReadexPro", "Harmattan", "Caladea", "PTSans", "CourierPrime"}
DEVF = {"Ruwudu", "Lemonada", "Selawik", "Gelasio"}                          # devf only (recipes, alpha)
CALIBB = {"Estedad", "Sahel", "AtkinsonHyperlegible", "PublicSans"}          # calibB only (with CALIB)
# fonts not taken from github.com/google/fonts: pinned source (commit or release) and licence file
SOURCES = {
    "Selawik": "https://github.com/microsoft/Selawik/releases/download/1.01/Selawik_Release.zip (selawk.ttf, selawkb.ttf; OFL-1.1, LICENSE.txt)",
    "Estedad": "https://github.com/aminabedi68/Estedad/tree/0dbe689787b8c2ea302373cb601d0f352f9f98e5/fonts/ttf (OFL-1.1, OFL.txt)",
    "Sahel": "https://github.com/rastikerdar/sahel-font/tree/81ea305068b028ce311807c574fef50f3d4e2c54/dist (OFL-1.1, LICENSE)",
}
EXCLUDE = {"Gulzar", "Amiri-400:italic"}  # Nastaliq (Urdu) is out of scope for Phase 1

AR_LETTERS = [chr(c) for c in range(0x621, 0x64B) if c not in (0x63B, 0x63C, 0x63D, 0x63E, 0x63F)]
INDIC = list("٠١٢٣٤٥٦٧٨٩٫٬")
LATIN = [chr(c) for c in range(0x21, 0x7F)]


def split_of(family):
    return ("gate" if family in GATE else "calib" if family in CALIB else "devf" if family in DEVF
            else "calibB" if family in CALIBB else "train")


def build():
    from fontTools.ttLib import TTFont
    out = []
    for p in sorted(FONT_DIR.glob("*.ttf")):
        fam = p.stem.rsplit("-", 1)[0]
        if fam not in FAMILIES or fam in EXCLUDE:
            continue
        cmap = TTFont(p, lazy=True).getBestCmap()
        cov = lambda chars: sum(ord(c) in cmap for c in chars) / len(chars)
        script, style = FAMILIES[fam]
        out.append({"file": p.name, "family": fam, "weight": p.stem.rsplit("-", 1)[1], "script": script, "style": style,
                    "split": split_of(fam), "licence": "OFL-1.1",
                    "source": SOURCES.get(fam, f"https://github.com/google/fonts/tree/main/ofl/{fam.lower()}"),
                    "sha256": hashlib.sha256(p.read_bytes()).hexdigest(),
                    "arabic": round(cov(AR_LETTERS), 3) == 1.0, "indic": cov(INDIC) == 1.0, "latin": cov(LATIN) == 1.0,
})
    return out


def load(split=None):
    """Fonts from fonts.json with their codepoint sets (for per-text coverage checks)."""
    from fontTools.ttLib import TTFont
    fonts = json.loads((HERE / "fonts.json").read_text())
    if split:
        want = {split} if isinstance(split, str) else set(split)
        fonts = [f for f in fonts if f["split"] in want]
    for f in fonts:
        f["path"] = str(FONT_DIR / f["file"])
        f["cmap"] = set(TTFont(f["path"], lazy=True).getBestCmap())
    return fonts


def covering(fonts, text, lang, rng=None):
    need = {ord(c) for c in text if not c.isspace()}
    pool = [f for f in fonts if need <= f["cmap"]]
    if lang == "ar":  # Arabic lines: Arabic fonts only (Latin-only fonts cannot render them anyway)
        pool = [f for f in pool if f["script"] == "ar"]
    else:  # English lines: mostly Latin fonts, sometimes the Latin glyphs of an Arabic font
        lat = [f for f in pool if f["script"] == "en"]
        pool = lat if (lat and (rng is None or rng.random() < 0.85)) else pool
    return pool


if __name__ == "__main__":
    fonts = build()
    (HERE / "fonts.json").write_text(json.dumps(fonts, indent=1, ensure_ascii=False) + "\n")
    from collections import Counter
    print(Counter((f["split"], f["script"]) for f in fonts))
    for f in fonts:
        if f["script"] == "ar" and not (f["arabic"] and f["indic"]):
            print("partial coverage:", f["file"], f["arabic"], f["indic"], f["latin"], file=sys.stderr)
